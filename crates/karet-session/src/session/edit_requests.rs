//! The language-server requests an edit or a save makes: the ranges Start
//! Linked Editing links, the edits a typed character triggers, and the edits
//! a server makes before a save writes the file.
//!
//! Split from [`super::lsp_requests`] and [`super::documents`] to keep both
//! under the workspace's per-file code line ceiling.

use std::time::Duration;

use super::columns::edits_to_buffer_columns;
use super::columns::utf16_caret;
use super::columns::utf16_range_to_buffer;
use super::*;
use crate::api::SaveCause;
use crate::lsp::EditingAnswer;
use crate::lsp::EditingAsk;
use crate::lsp::EditingReply;
use crate::lsp::FormattingScope;

/// What `textDocument/willSaveWaitUntil` tells a server about a save from
/// `cause`. An unrecognised cause is a manual save, as [`SaveCause::Unknown`]
/// is read everywhere else.
pub(super) fn save_reason(cause: SaveCause) -> karet_lsp::SaveReason {
    match cause {
        SaveCause::FocusChange => karet_lsp::SaveReason::FocusOut,
        SaveCause::AutoDelay => karet_lsp::SaveReason::AfterDelay,
        SaveCause::Manual | SaveCause::ManualWithoutFormatting | SaveCause::Unknown => {
            karet_lsp::SaveReason::Manual
        },
    }
}

impl Session {
    /// Request the server's will-save edits and LSP formatting (or start the
    /// external Pkl formatter, or apply the built-in TOML one) before the disk
    /// write; only the will-save edits when the document does not format on
    /// save. `true` means the save is waiting on an async reply.
    pub(super) fn begin_format_on_save(
        &mut self,
        id: RequestId,
        doc_id: DocumentId,
        cause: SaveCause,
    ) -> bool {
        let Some(doc) = self.store.docs.get(&doc_id) else {
            return false;
        };
        let editor = self
            .config
            .settings()
            .editor
            .for_language(Some(doc.file_type));
        let format = editor.format_on_save();
        let (version, selector, path) = (
            doc.buffer.version(),
            doc.language_selector,
            doc.path.clone(),
        );
        let scope = if format {
            FormattingScope::Save
        } else {
            FormattingScope::SaveUnformatted
        };
        let mut ask = self.formatting_ask(doc, scope);
        ask.will_save = Some(save_reason(cause));
        if self
            .lsp
            .formatting(selector, id, doc_id, version, &path, ask)
            || (format && self.begin_external_format(id, doc_id, &FormattingScope::Save, None))
        {
            let issued_ms = self.elapsed_ms();
            self.pending_format_saves.insert(
                id,
                PendingFormatSave {
                    doc: doc_id,
                    issued_ms,
                },
            );
            // The user asked for this buffer to be on disk and it is not going
            // to be for a while: the write waits on a formatter that has up to
            // `editor.formatOnSaveTimeout` to answer. Until then the swap is the
            // only other copy there is, and the backup interval alone would not
            // have written one — a buffer edited in the last thirty seconds, or
            // edited since its last swap, has none. Write it now, so what the
            // force-quit path promises the user is recoverable actually is.
            self.back_up_document(doc_id);
            return true;
        }
        if format && let Some(edits) = self.builtin_format_edits(doc_id) {
            let _ = self.apply_format_edits(doc_id, edits, true);
        }
        false
    }

    /// Forward a
    /// [`LspCommand::LinkedEditingRanges`](crate::api::LspCommand::LinkedEditingRanges),
    /// or answer it with none when no server serves the document.
    pub(super) fn linked_editing_ranges(&mut self, id: RequestId, doc_id: DocumentId, at: LineCol) {
        let Some(doc) = Self::doc_or_report(&self.store, &self.events, id, doc_id) else {
            return;
        };
        let version = doc.buffer.version();
        let ask = EditingAsk::Linked {
            position: utf16_caret(doc, at),
        };
        let request = (id, doc_id, version);
        if !self
            .lsp
            .editing(doc.language_selector, request, &doc.path, ask)
        {
            let answer = Event::LinkedEditingRanges {
                doc: doc_id,
                version,
                ranges: None,
            };
            self.emit(Some(id), answer);
        }
    }

    /// Forward a [`LspCommand::FormatOnType`](crate::api::LspCommand::FormatOnType),
    /// indented as the document is, or
    /// answer it with no edits when no server serves the document.
    pub(super) fn format_on_type(
        &mut self,
        id: RequestId,
        doc_id: DocumentId,
        at: LineCol,
        ch: char,
    ) {
        let Some(doc) = Self::doc_or_report(&self.store, &self.events, id, doc_id) else {
            return;
        };
        let version = doc.buffer.version();
        let ask = EditingAsk::OnType {
            position: utf16_caret(doc, at),
            ch,
            indentation: self
                .formatting_ask(doc, FormattingScope::Document)
                .indentation,
        };
        let request = (id, doc_id, version);
        if !self
            .lsp
            .editing(doc.language_selector, request, &doc.path, ask)
        {
            let answer = Event::OnTypeFormatting {
                doc: doc_id,
                version,
                edits: Vec::new(),
                triggers: None,
            };
            self.emit(Some(id), answer);
        }
    }

    /// Turn a server's [`EditingAnswer`] into its event, in buffer columns,
    /// or carry on the save it belongs to. A document that has changed since
    /// the request gets no ranges and no edits: they describe text that is no
    /// longer there.
    pub(super) fn adopt_editing(&mut self, answer: EditingAnswer) {
        let EditingAnswer {
            request,
            doc,
            version,
            reply,
        } = answer;
        let current = self
            .store
            .docs
            .get(&doc)
            .filter(|document| document.buffer.version() == version);
        let event = match reply {
            EditingReply::Linked(ranges) => Event::LinkedEditingRanges {
                doc,
                version,
                ranges: current.and_then(|document| {
                    ranges.map(|found| {
                        found
                            .into_iter()
                            .map(|range| utf16_range_to_buffer(&document.buffer, range))
                            .collect()
                    })
                }),
            },
            EditingReply::OnType { edits, triggers } => Event::OnTypeFormatting {
                doc,
                version,
                edits: current.map_or_else(Vec::new, |document| {
                    edits_to_buffer_columns(&document.buffer, edits, Columns::Utf16)
                }),
                triggers,
            },
            EditingReply::WillSave { edits, then_format } => {
                self.adopt_will_save(request, (doc, version), edits, then_format);
                return;
            },
        };
        self.emit(Some(request), event);
    }

    /// Settle an [`EditingAnswer`] the generation fence turned away: a save
    /// still completes, without the edits, and every other request is still
    /// answered, with nothing, because the client waits on it.
    pub(super) fn settle_retired_editing(&mut self, mut answer: EditingAnswer) {
        answer.reply = match answer.reply {
            EditingReply::Linked(_) => EditingReply::Linked(None),
            EditingReply::OnType { .. } => EditingReply::OnType {
                edits: Vec::new(),
                triggers: None,
            },
            EditingReply::WillSave { .. } => {
                let _ = self.finish_format_on_save(
                    answer.request,
                    answer.doc,
                    answer.version,
                    Vec::new(),
                );
                return;
            },
        };
        self.adopt_editing(answer);
    }

    /// Apply a parked save's will-save edits, then format it, when it
    /// formats, or write it. A save that has since been written, cancelled or
    /// closed is not waiting any more and is left alone; one whose document
    /// changed meanwhile is written without the edits, as a stale formatting
    /// answer is.
    fn adopt_will_save(
        &mut self,
        request: RequestId,
        (doc_id, version): (DocumentId, u64),
        edits: Vec<TextEdit>,
        then_format: bool,
    ) {
        if !self.pending_format_saves.contains_key(&request) {
            return;
        }
        let Some(document) = self
            .store
            .docs
            .get(&doc_id)
            .filter(|document| document.buffer.version() == version)
        else {
            let _ = self.finish_format_on_save(request, doc_id, version, Vec::new());
            return;
        };
        let edits = edits_to_buffer_columns(&document.buffer, edits, Columns::Utf16);
        if !edits.is_empty() {
            let _ = self.apply_format_edits(doc_id, edits, true);
        }
        let Some(document) = self.store.docs.get(&doc_id) else {
            return;
        };
        let version = document.buffer.version();
        if !then_format {
            let _ = self.finish_format_on_save(request, doc_id, version, Vec::new());
            return;
        }
        // The same request, still parked under the same deadline, asks again
        // against the text the edits produced -- with only the time that
        // deadline has left, so the server task is not held for a second
        // full `formatOnSaveTimeout` past the point the save goes to disk.
        let mut ask = self.formatting_ask(document, FormattingScope::Save);
        let left = self.save_time_left(request);
        ask.save_timeout = left;
        let (selector, path) = (document.language_selector, document.path.clone());
        if self
            .lsp
            .formatting(selector, request, doc_id, version, &path, ask)
            || self.begin_external_format(request, doc_id, &FormattingScope::Save, Some(left))
        {
            return;
        }
        let edits = self.builtin_format_edits(doc_id).unwrap_or_default();
        let _ = self.finish_format_on_save(request, doc_id, version, edits);
    }

    /// How much of `editor.formatOnSaveTimeout` the save parked as `request`
    /// has left.
    fn save_time_left(&self, request: RequestId) -> Duration {
        let spent = self
            .pending_format_saves
            .get(&request)
            .map_or(0, |save| self.elapsed_ms().saturating_sub(save.issued_ms));
        let allowed = self.config.settings().editor.format_on_save_timeout;
        Duration::from_millis(allowed.saturating_sub(spent))
    }

    /// Format `doc_id` with the program its language is formatted by outside
    /// karet: `pkl format`, for a Pkl document. `true` when it was started, and
    /// its answer then arrives as a language server's does. A selection is
    /// never formatted: the program only rewrites whole documents.
    ///
    /// `timeout` is what a save already waiting has left; without it the
    /// program gets the whole `editor.formatOnSaveTimeout`.
    pub(super) fn begin_external_format(
        &self,
        request: RequestId,
        doc_id: DocumentId,
        scope: &FormattingScope,
        timeout: Option<Duration>,
    ) -> bool {
        if !matches!(scope, FormattingScope::Save | FormattingScope::Document) {
            return false;
        }
        let Some(doc) = self
            .store
            .docs
            .get(&doc_id)
            .filter(|doc| doc.language_selector == Some("pkl"))
        else {
            return false;
        };
        let end = doc.buffer.byte_to_line_col(BytePos(doc.buffer.len_bytes()));
        let job = crate::pkl_format::PklJob {
            request,
            doc: doc_id,
            version: doc.buffer.version(),
            scope: scope.clone(),
            text: doc.buffer.text(),
            end: utf16_caret(doc, end),
            dir: doc.path.parent().map(Path::to_path_buf),
            timeout: timeout.unwrap_or_else(|| {
                Duration::from_millis(self.config.settings().editor.format_on_save_timeout)
            }),
        };
        self.pkl_formatter
            .start(job, self.events.clone(), self.lsp.formatting_reply())
    }

    /// Adopt a formatting answer that belongs to a save: its edits in buffer
    /// columns, or where no language server formatted the file the external or
    /// built-in formatter's -- unless the save does not format at all. A
    /// document that changed meanwhile is written unformatted.
    pub(super) fn adopt_save_format(
        &mut self,
        request: RequestId,
        (doc, version): (DocumentId, u64),
        (formatted, edits): (bool, Vec<TextEdit>),
        scope: &FormattingScope,
    ) {
        let current = self
            .store
            .docs
            .get(&doc)
            .filter(|document| document.buffer.version() == version);
        let edits = match current {
            None => Vec::new(),
            Some(document) if formatted => {
                edits_to_buffer_columns(&document.buffer, edits, Columns::Utf16)
            },
            // No language server formatted this file -- it never offered the
            // method, was not reachable, or failed the request. That is
            // exactly the case the session's own formatters exist for. The
            // external one keeps the save parked, on the time it has left.
            Some(_) if *scope == FormattingScope::Save => {
                let left = Some(self.save_time_left(request));
                if self.pending_format_saves.contains_key(&request)
                    && self.begin_external_format(request, doc, scope, left)
                {
                    return;
                }
                // The built-in one produces buffer coordinates already.
                self.builtin_format_edits(doc).unwrap_or_default()
            },
            Some(_) => Vec::new(),
        };
        let _ = self.finish_format_on_save(request, doc, version, edits);
    }
}
