//! What the pointer and the toggle key do with inlay hints: a tooltip while
//! the pointer rests on a hint, Ctrl+click on a label part to go where it
//! leads, resolving on demand what the server deferred for either, and
//! turning the hints off and on.
//!
//! Hit-testing reads back what the editor painted: each label part is its own
//! [`karet_core::VirtualText`], so the cells under the pointer name the part,
//! not just the hint.

use karet_core::LineCol;
use karet_core::Markup;
use karet_session::api::DocumentId;
use karet_session::api::LspCommand;
use karet_session::api::RequestId;
use karet_widgets::PaneId;

use super::super::App;
use super::super::KeyModifiers;
use super::super::MouseEvent;
use super::super::MouseEventKind;
use super::super::Rect;
use crate::app::hit::rect_contains;

/// Where the last frame painted one label part of one of the focused pane's
/// hints: the part `part` of hint `hint` in `doc`'s held set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InlayHintHit {
    /// The cells it was painted in.
    pub(crate) rect: Rect,
    /// The document whose hint it is.
    pub(crate) doc: DocumentId,
    /// Its index in the document's held hints.
    pub(crate) hint: usize,
    /// Its index in the hint's label parts (0 for a hint without parts).
    pub(crate) part: usize,
}

/// The tooltip shown for the hint under the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlayTooltip {
    /// What it says.
    pub(crate) markup: Markup,
    /// The cells of the part it describes, which it is drawn against.
    pub(crate) anchor: Rect,
}

/// A resolve in flight: which hint, and what to do with the answer.
#[derive(Clone, Debug)]
pub(crate) struct PendingResolve {
    /// The request to match the answer against.
    pub(crate) id: RequestId,
    /// The document whose hint it is.
    pub(crate) doc: DocumentId,
    /// The hint's payload when asked, which is how the answer finds it again:
    /// indices move whenever a new set is adopted.
    pub(crate) payload: String,
    /// The part a Ctrl+click asked to follow, if the answer should be followed.
    pub(crate) follow: Option<usize>,
}

/// A Ctrl+click on a hint from a set the buffer has moved past, waiting for
/// the fresh set: the hint is named by what survives a re-answer, since its
/// index and payload do not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeferredFollow {
    /// The document whose hint it is.
    pub(crate) doc: DocumentId,
    /// The hint's anchor, in the current buffer's coordinates: carried across
    /// every edit since the click.
    pub(crate) position: LineCol,
    /// The hint's whole label.
    pub(crate) label: String,
    /// The part clicked.
    pub(crate) part: usize,
}

/// The pointer's and the toggle key's state for inlay hints.
#[derive(Debug, Default)]
pub(crate) struct InlayUi {
    /// Whether the toggle key has flipped the configured visibility.
    pub(crate) flipped: bool,
    /// Whether the key being handled toggled them, so a momentary flip
    /// survives the key that made it.
    pub(crate) toggled_this_key: bool,
    /// The focused pane's painted label parts, from the last frame.
    pub(crate) hits: Vec<InlayHintHit>,
    /// Every other visible pane's painted label parts, from the last frame,
    /// with the pane each is in: a Ctrl+click there focuses the pane, then
    /// follows the part.
    pub(crate) background_hits: Vec<(PaneId, InlayHintHit)>,
    /// The part the pointer rests on, if any.
    pub(crate) hovered: Option<InlayHintHit>,
    /// Whether Ctrl or Super was held at the last mouse event, which makes a
    /// hovered part that leads somewhere show that it does.
    pub(crate) ctrl_held: bool,
    /// A Ctrl+click waiting for a fresh hint set, if any.
    pub(crate) deferred: Option<DeferredFollow>,
    /// The tooltip on screen, if any.
    pub(crate) tooltip: Option<InlayTooltip>,
    /// The hover's resolve in flight, if any. A hover over another hint
    /// replaces it: only the hint under the pointer needs its tooltip.
    pub(crate) resolving: Option<PendingResolve>,
    /// The Ctrl+click's resolve in flight, if any. Moving the pointer leaves
    /// it alone, so the click is still followed when its answer arrives;
    /// only a newer Ctrl+click replaces it.
    pub(crate) following: Option<PendingResolve>,
}

impl App {
    /// Whether inlay hints are drawn right now: the setting's own state,
    /// flipped while the toggle key has flipped it.
    pub(crate) fn inlay_hints_visible(&self) -> bool {
        self.settings.editor.inlay_hints.enabled.shown() != self.inlay_ui.flipped
    }

    /// Toggle Inlay Hints: flip whether they are drawn. Under an
    /// `…UnlessPressed` setting the flip lasts until the next key; otherwise
    /// it lasts the session, or until the setting changes.
    pub(crate) fn toggle_inlay_hints(&mut self) {
        self.inlay_ui.flipped = !self.inlay_ui.flipped;
        self.inlay_ui.toggled_this_key = true;
        self.apply_inlay_visibility();
    }

    /// Note that a key is about to be handled.
    pub(crate) fn begin_inlay_key(&mut self) {
        self.inlay_ui.toggled_this_key = false;
        // Typing means the pointer is no longer the subject.
        self.inlay_ui.tooltip = None;
        self.inlay_ui.hovered = None;
        // A click still waiting for fresh hints is dropped too: following it
        // after the pause would yank the caret away from whatever is being
        // typed.
        self.inlay_ui.deferred = None;
    }

    /// Note that a key has been handled: a momentary flip that this key did
    /// not make ends here.
    pub(crate) fn end_inlay_key(&mut self) {
        if self.inlay_ui.flipped
            && !self.inlay_ui.toggled_this_key
            && self.settings.editor.inlay_hints.enabled.momentary()
        {
            self.inlay_ui.flipped = false;
            self.apply_inlay_visibility();
        }
    }

    /// Drop what is shown when hints have just been hidden. Showing needs
    /// nothing: the next frame asks for what it paints.
    pub(crate) fn apply_inlay_visibility(&mut self) {
        if !self.inlay_hints_visible() {
            self.forget_all_inlay_hints();
            self.inlay_ui.tooltip = None;
            self.inlay_ui.hovered = None;
            self.inlay_ui.resolving = None;
            self.inlay_ui.following = None;
            self.inlay_ui.deferred = None;
        }
    }

    /// Forget every pane's painted parts, when nothing paints them.
    pub(crate) fn clear_inlay_hits(&mut self) {
        self.inlay_ui.hits.clear();
        self.inlay_ui.background_hits.clear();
    }

    /// The focused pane's painted part under `point`, if any.
    fn inlay_hit_at(&self, point: (u16, u16)) -> Option<InlayHintHit> {
        self.inlay_ui
            .hits
            .iter()
            .copied()
            .find(|hit| rect_contains(hit.rect, point))
    }

    /// The painted part under `point` in any pane, with the pane when it is
    /// not the focused one.
    fn inlay_hit_in_any_pane(&self, point: (u16, u16)) -> Option<(Option<PaneId>, InlayHintHit)> {
        self.inlay_hit_at(point).map(|hit| (None, hit)).or_else(|| {
            self.inlay_ui
                .background_hits
                .iter()
                .find(|(_, hit)| rect_contains(hit.rect, point))
                .map(|(pane, hit)| (Some(*pane), *hit))
        })
    }

    /// Re-evaluate the tooltip for every mouse event: shown while the pointer
    /// rests on a hint that has one, asked for when the server deferred it,
    /// and gone as soon as the pointer moves off, presses, or scrolls.
    ///
    /// The resolve also asks for a location the hovered part lacks, so the
    /// Ctrl-held underline can appear once it is known. A set the buffer has
    /// moved past is never resolved from: the answer would be for other text.
    pub(crate) fn update_inlay_hover(&mut self, mouse: &MouseEvent) {
        self.inlay_ui.ctrl_held = mouse
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER);
        // Any press is the user's latest word: a click still waiting for fresh
        // hints is dropped, and a Ctrl+click on a hint makes its own.
        if matches!(mouse.kind, MouseEventKind::Down(_)) {
            self.inlay_ui.deferred = None;
        }
        let hit = matches!(mouse.kind, MouseEventKind::Moved)
            .then(|| self.inlay_hit_at((mouse.column, mouse.row)))
            .flatten();
        if hit == self.inlay_ui.hovered {
            return;
        }
        self.inlay_ui.hovered = hit;
        self.inlay_ui.tooltip = hit.and_then(|hit| self.tooltip_for(hit));
        let Some(hit) = hit else {
            return;
        };
        let lacks_location = self
            .docs
            .inlay_hints
            .get(&hit.doc)
            .and_then(|hints| hints.get(hit.hint))
            .is_some_and(|hint| hint.location_for(hit.part).is_none());
        if (self.inlay_ui.tooltip.is_none() || lacks_location) && !self.inlay_hints_stale(hit.doc) {
            self.resolve_inlay_hint(hit.doc, hit.hint, None);
        }
    }

    /// The hovered part, when Ctrl or Super is held and a click on it would
    /// lead somewhere: what the underline and the pointer shape promise.
    ///
    /// Only while the last frame still paints that part in the cells it was
    /// hovered in: a set adopted since may hold another hint at the same
    /// index, elsewhere, and the promise is about the cells under the
    /// pointer, not the index.
    pub(crate) fn inlay_link_hovered(&self) -> Option<InlayHintHit> {
        let hit = self
            .inlay_ui
            .hovered
            .filter(|hit| self.inlay_ui.ctrl_held && self.inlay_ui.hits.contains(hit))?;
        self.docs
            .inlay_hints
            .get(&hit.doc)?
            .get(hit.hint)?
            .location_for(hit.part)
            .map(|_| hit)
    }

    /// The tooltip `hit` shows from what is held, if it says anything.
    fn tooltip_for(&self, hit: InlayHintHit) -> Option<InlayTooltip> {
        let hint = self.docs.inlay_hints.get(&hit.doc)?.get(hit.hint)?;
        let markup = hint.tooltip_for(hit.part)?;
        (!markup.value.trim().is_empty()).then(|| InlayTooltip {
            markup: markup.clone(),
            anchor: hit.rect,
        })
    }

    /// Ctrl+click on a label part that leads somewhere goes there, in any
    /// split: one in a split without focus focuses it first, as a click on its
    /// text would. Returns `true` when the press was the hint's: it led
    /// somewhere, or is being resolved -- or waiting for a fresh set to
    /// resolve -- to find out where. A plain click, or a part that can lead
    /// nowhere, is left to the editor, which puts the caret where the hint is.
    pub(crate) fn handle_inlay_hint_mouse(&mut self, mouse: &MouseEvent) -> bool {
        if !matches!(
            mouse.kind,
            MouseEventKind::Down(crossterm::event::MouseButton::Left)
        ) || !mouse
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
        {
            return false;
        }
        let Some((pane, hit)) = self.inlay_hit_in_any_pane((mouse.column, mouse.row)) else {
            return false;
        };
        let Some(hint) = self
            .docs
            .inlay_hints
            .get(&hit.doc)
            .and_then(|hints| hints.get(hit.hint))
        else {
            return false;
        };
        // A location already held is the server's own answer, so it is
        // followed whatever the set's age; only asking for one waits.
        let location = hint.location_for(hit.part).cloned();
        if location.is_none() && hint.payload.is_none() {
            return false;
        }
        let deferred = DeferredFollow {
            doc: hit.doc,
            position: hint.position,
            label: hint.label.clone(),
            part: hit.part,
        };
        if let Some(pane) = pane {
            self.focus_pane_switch(pane);
            self.keyboard.focus_editor();
        }
        if let Some(location) = location {
            self.jump_to_location(&location.path, location.range.start);
        } else if self.inlay_hints_stale(hit.doc) {
            // Resolving now would spend the payload on text the server no
            // longer has, and come back with no location. The fresh set,
            // asked for once the edits pause, is followed instead.
            self.inlay_ui.deferred = Some(deferred);
        } else {
            self.resolve_inlay_hint(hit.doc, hit.hint, Some(hit.part));
        }
        true
    }

    /// Follow the Ctrl+click waiting on `doc`'s hints, now that a fresh set has
    /// been adopted: the hint at the same place with the same label, directly
    /// when the set already says where its part leads, else by resolving it.
    /// When no hint matches, the click is dropped silently, as a Ctrl+click on
    /// a part that leads nowhere is.
    pub(crate) fn follow_deferred_inlay_click(&mut self, doc: DocumentId) {
        let Some(deferred) = self.inlay_ui.deferred.take_if(|d| d.doc == doc) else {
            return;
        };
        let Some((index, hint)) = self.docs.inlay_hints.get(&doc).and_then(|hints| {
            hints.iter().enumerate().find(|(_, hint)| {
                hint.position == deferred.position && hint.label == deferred.label
            })
        }) else {
            return;
        };
        if let Some(location) = hint.location_for(deferred.part).cloned() {
            self.jump_to_location(&location.path, location.range.start);
        } else {
            self.resolve_inlay_hint(doc, index, Some(deferred.part));
        }
    }

    /// Ask for what the server deferred for hint `index` of `doc`'s held set,
    /// unless that is already being asked; `follow` says to go where
    /// `follow`'s part leads once the answer is in.
    fn resolve_inlay_hint(&mut self, doc: DocumentId, index: usize, follow: Option<usize>) {
        let Some(hint) = self
            .docs
            .inlay_hints
            .get(&doc)
            .and_then(|hints| hints.get(index))
        else {
            return;
        };
        let Some(payload) = hint.payload.clone() else {
            return; // nothing deferred: what is held is all there is
        };
        let same = |pending: &PendingResolve| pending.doc == doc && pending.payload == payload;
        if let Some(pending) = self.inlay_ui.following.as_mut().filter(|p| same(p)) {
            // Already asked to follow; a newer Ctrl+click names the part.
            pending.follow = follow.or(pending.follow);
            return;
        }
        if self.inlay_ui.resolving.as_ref().is_some_and(same) {
            // Already asked by the hover; a Ctrl+click while it is in flight
            // takes that answer over, so moving on cannot drop it.
            if follow.is_some() {
                self.inlay_ui.following = self
                    .inlay_ui
                    .resolving
                    .take()
                    .map(|pending| PendingResolve { follow, ..pending });
            }
            return;
        }
        let command = LspCommand::ResolveInlayHint {
            doc,
            hint: hint.clone(),
        };
        let pending = self.send(command).map(|id| PendingResolve {
            id,
            doc,
            payload,
            follow,
        });
        if follow.is_some() {
            self.inlay_ui.following = pending;
        } else {
            self.inlay_ui.resolving = pending;
        }
    }

    /// Adopt a resolved hint into the held set, then do what it was asked for:
    /// show the tooltip if the pointer still rests on it, or follow the part
    /// a Ctrl+click asked for.
    pub(crate) fn on_inlay_hint_resolved(
        &mut self,
        id: Option<RequestId>,
        doc: DocumentId,
        resolved: karet_core::InlayHint,
    ) {
        let Some(pending) = self
            .inlay_ui
            .following
            .take_if(|p| Some(p.id) == id)
            .or_else(|| self.inlay_ui.resolving.take_if(|p| Some(p.id) == id))
        else {
            return; // superseded: a newer hover or Ctrl+click asked about another hint
        };
        // Found by payload, not index: a new set may have been adopted since.
        let held = self.docs.inlay_hints.get_mut(&doc).and_then(|hints| {
            hints
                .iter_mut()
                .enumerate()
                .find(|(_, hint)| hint.payload.as_deref() == Some(pending.payload.as_str()))
        });
        let Some((index, hint)) = held else {
            return; // the hint is gone: edited away, or hints were hidden
        };
        hint.adopt_resolved(resolved);
        if let Some(part) = pending.follow {
            if let Some(location) = hint.location_for(part).cloned() {
                self.jump_to_location(&location.path, location.range.start);
            }
            return;
        }
        if let Some(hovered) = self.inlay_ui.hovered
            && hovered.doc == doc
            && hovered.hint == index
        {
            self.inlay_ui.tooltip = self.tooltip_for(hovered);
        }
    }
}
