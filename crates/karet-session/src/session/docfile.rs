//! Reading a document off disk and writing it back: format classification,
//! resolving the settings a document is edited and serialized by, and the save
//! normalization.

use super::*;

/// How many leading bytes to sample when classifying a document's on-disk format.
#[cfg(feature = "cbor")]
const CLASSIFY_HEAD: usize = 8192;

/// Load `path` into an editable buffer, decoding a known binary format (CBOR) to
/// text, and report the [`DocFormat`] to re-encode with on save.
///
/// The buffer records the on-disk fingerprint of the *original* bytes so the
/// file-watcher can still recognize the editor's own writes.
pub(super) fn load_document(path: &Path) -> Result<(TextBuffer, DocFormat), DocumentLoadError> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(DocumentLoadError::Missing);
        },
        Err(error) => return Err(LoadError::from(error).into()),
    };
    // Format detection ignores the size guard: once the session is asked to open a
    // document it must decode it correctly regardless of size (the guard is an
    // app-level *routing* choice), so a large CBOR still decodes rather than being
    // mistaken for plain text.
    #[cfg(feature = "cbor")]
    {
        let head = &bytes[..bytes.len().min(CLASSIFY_HEAD)];
        if classify_ignoring_size(path, head) == FileKind::Cbor {
            let text =
                karet_cbor::decode_to_text(&bytes).map_err(|_| DocumentLoadError::Undecodable)?;
            let mut buffer = TextBuffer::from_text(&text);
            buffer.record_disk_state(path, &bytes);
            return Ok((buffer, DocFormat::Cbor));
        }
    }
    let mut buffer = TextBuffer::from_bytes(&bytes)?;
    buffer.record_disk_state(path, &bytes);
    Ok((buffer, DocFormat::Text))
}

/// The settings a document at `path` is edited and saved by: the format's own
/// indentation, karet's settings, EditorConfig, and `indentation` -- the file's
/// own, or the one chosen for it -- each over the one before. A message comes
/// with them when a layer could not be read.
pub(super) fn resolve_document_settings(
    path: &Path,
    file_type: Option<karet_filetype::FileType>,
    config: &crate::config::LoadedConfig,
    indentation: Option<Indentation>,
) -> (DocumentSettings, Option<String>) {
    let settings = &config.settings;
    let defaults = crate::editorconfig::defaults(file_type, settings);
    let defaults = match format_indentation(file_type) {
        Some(norm) if !configures_indentation(file_type, config) => defaults.with_indentation(norm),
        _ => defaults,
    };
    let (resolved, editorconfig_error) =
        match crate::editorconfig::resolve_over(path, defaults, settings) {
            Ok(resolved) => (resolved, None),
            Err(error) => (defaults, Some(format!("EditorConfig: {error}"))),
        };
    let resolved = match indentation {
        Some(indentation) => resolved.with_indentation(indentation),
        None => resolved,
    };
    let language_error = (settings.spellcheck.enabled && resolved.spelling_language.is_none())
        .then(|| {
            format!(
                "spell-checking is enabled for {}, but no supported language resolved; use en_US or en_GB",
                path.display()
            )
        });
    let error = match (editorconfig_error, language_error) {
        (Some(editorconfig), Some(language)) => Some(format!("{editorconfig}; {language}")),
        (Some(error), None) | (None, Some(error)) => Some(error),
        (None, None) => None,
    };
    (resolved, error)
}

impl Session {
    /// Re-resolve per-path behavior after an application or EditorConfig change.
    pub(super) fn refresh_document_settings(&mut self, docs: &[DocumentId]) {
        for &doc_id in docs {
            self.resolve_settings_again(None, doc_id);
        }
    }

    /// Serve [`DocumentCommand::SetIndentation`]: indent `doc_id` as `chosen`
    /// says, or as its current text does when that is `None`.
    pub(super) fn set_indentation(
        &mut self,
        id: RequestId,
        doc_id: DocumentId,
        chosen: Option<Indentation>,
    ) {
        let Some(doc) = self.store.docs.get_mut(&doc_id) else {
            self.emit(Some(id), unknown_document(doc_id));
            return;
        };
        doc.indentation = chosen.or_else(|| Indentation::detect(&doc.buffer.text()));
        self.resolve_settings_again(Some(id), doc_id);
    }

    /// Resolve one document's settings afresh and report them where they
    /// moved, or in any case as the answer to `request`.
    fn resolve_settings_again(&mut self, request: Option<RequestId>, doc_id: DocumentId) {
        let Some(doc) = self.store.docs.get_mut(&doc_id) else {
            return;
        };
        let (resolved, error) = resolve_document_settings(
            &doc.path,
            Some(doc.file_type),
            &self.config.loaded_config,
            doc.indentation,
        );
        let changed = doc.settings != resolved;
        if changed {
            doc.settings = resolved;
            apply_serialization_settings(&mut doc.buffer, resolved);
        }
        if let Some(message) = error {
            self.emit(
                None,
                Event::Notification {
                    severity: Severity::Warning,
                    kind: NotificationKind::Io,
                    message,
                },
            );
        }
        if changed || request.is_some() {
            self.emit(
                request,
                Event::DocumentSettingsChanged {
                    doc: doc_id,
                    settings: resolved,
                },
            );
        }
        if changed {
            self.publish(doc_id, None);
            self.schedule_spell(doc_id);
        }
    }
}

/// The indentation a format is written with where nothing says otherwise: two
/// spaces for TOML, as taplo formats it. Every other format takes the
/// `editor.tabSize` default.
fn format_indentation(file_type: Option<karet_filetype::FileType>) -> Option<Indentation> {
    (file_type?.config_selector() == Some("toml")).then_some(Indentation::Spaces(2))
}

/// Whether a settings file says how `file_type` is indented, for every language
/// or for its own. A value that is not the default was set by someone, even
/// where the report did not record which layer set it.
fn configures_indentation(
    file_type: Option<karet_filetype::FileType>,
    config: &crate::config::LoadedConfig,
) -> bool {
    let editor = &config.settings.editor;
    let default = crate::config::schema::Editor::default();
    let for_language = file_type
        .and_then(|file_type| file_type.config_selector())
        .and_then(|selector| editor.language_overrides.get(selector))
        .is_some_and(|patch| patch.tab_size.is_some() || patch.insert_spaces.is_some());
    for_language
        || ["editor.tabSize", "editor.insertSpaces"]
            .iter()
            .any(|key| config.explicit.contains_key(*key))
        || (editor.tab_size, editor.insert_spaces) != (default.tab_size, default.insert_spaces)
}

pub(super) fn apply_serialization_settings(buffer: &mut TextBuffer, settings: DocumentSettings) {
    match settings.line_ending {
        Some(DocumentLineEnding::Lf) => buffer.set_eol(TextEol::Lf),
        Some(DocumentLineEnding::Crlf) => buffer.set_eol(TextEol::Crlf),
        None => {},
    }
    match settings.encoding {
        Some(DocumentEncoding::Utf8) => buffer.set_encoding(Encoding::Utf8),
        Some(DocumentEncoding::Utf8Bom) => buffer.set_encoding(Encoding::Utf8Bom),
        None => {},
    }
}

pub(super) fn normalize_text_for_save(text: &str, settings: DocumentSettings) -> String {
    let mut normalized = String::with_capacity(text.len().saturating_add(1));
    for segment in text.split_inclusive('\n') {
        if let Some(line) = segment.strip_suffix('\n') {
            if settings.trim_trailing_whitespace {
                normalized.push_str(line.trim_end_matches([' ', '\t']));
            } else {
                normalized.push_str(line);
            }
            normalized.push('\n');
        } else {
            // The specification trims whitespace preceding a newline. Whitespace
            // at EOF has no following newline and is therefore preserved.
            normalized.push_str(segment);
        }
    }
    if settings.insert_final_newline && !normalized.is_empty() && !normalized.ends_with('\n') {
        normalized.push('\n');
    }
    normalized
}

/// Why [`save_document`] did not write a document.
#[derive(Debug, thiserror::Error)]
pub(super) enum SaveError {
    /// Writing the bytes failed, or the file changed on disk
    /// ([`TextError::Conflict`]).
    #[error(transparent)]
    Text(#[from] TextError),
    /// The edited diagnostic notation does not encode back to CBOR (it keeps
    /// the parse position, so the message names the line and column); the file
    /// is left untouched.
    #[cfg(feature = "cbor")]
    #[error(transparent)]
    Encode(karet_cbor::CborError),
}

/// Save `doc` to disk, re-encoding a decoded binary format (CBOR) from its edit
/// text. A CBOR encode error (e.g. malformed diagnostic notation after editing)
/// leaves the file untouched and surfaces as [`SaveError::Encode`]. Returns
/// [`TextError::Conflict`] distinctly (rather than a generic IO error) so the
/// caller can prompt the user instead of just reporting a failure.
pub(super) fn save_document(doc: &mut Document) -> Result<(), SaveError> {
    let result = match (doc.format, doc.must_create) {
        (DocFormat::Text, false) => doc.buffer.save(&doc.path).map(|_| ()),
        (DocFormat::Text, true) => doc.buffer.save_new(&doc.path).map(|_| ()),
        #[cfg(feature = "cbor")]
        (DocFormat::Cbor, must_create) => {
            let text = doc.buffer.text();
            let bytes = karet_cbor::encode_from_text(&text).map_err(SaveError::Encode)?;
            if must_create {
                doc.buffer.save_new_bytes(&doc.path, &bytes).map(|_| ())
            } else {
                doc.buffer.save_bytes(&doc.path, &bytes).map(|_| ())
            }
        },
    }
    .map_err(SaveError::Text);
    if result.is_ok() {
        doc.must_create = false;
    }
    result
}
