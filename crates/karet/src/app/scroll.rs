//! Horizontal scrolling, and the absolute scrolling a scrollbar drives.
//!
//! The wheel and the keyboard move by a *delta*; a scrollbar hands over a *position*.
//! Those are not the same operation. Several views throw a delta's magnitude away
//! (the commit browser, the sidebar lists and the language-servers inventory move a
//! selection by one, a document turns one page), and stepping the editor there would
//! re-wrap the document once per row. So [`App::scroll_surface_to`] is its own path
//! rather than a wrapper over [`App::scroll_lines`].
//!
//! It divides the views in two. Most own an offset the renderer honours, and setting
//! it is the whole job. The rest derive their offset from a cursor *during* the
//! render — the file tree, the search and spelling lists, the outline, the commit
//! browser, the GitHub dashboard, the language-servers inventory — and for those an
//! offset written on its own is undone before it is ever seen. Scrolling them means
//! moving the cursor into the window the pointer asked for, which is also what their
//! wheel already does.

use crossterm::event::MouseButton;
use crossterm::event::MouseEvent;
use crossterm::event::MouseEventKind;
use karet_widgets::scroll::TrackHit;

use crate::app::App;
use crate::app::hit::ScrollDrag;
use crate::app::hit::ScrollSurface;
use crate::tab::TabKind;

/// A cursor pulled into the window `[position, position + viewport)`, left alone when
/// it is already inside it.
pub(in crate::app) fn cursor_in_window(
    cursor: usize,
    position: usize,
    viewport: usize,
    len: usize,
) -> usize {
    if viewport == 0 || len == 0 {
        return cursor;
    }
    let bottom = position.saturating_add(viewport - 1).min(len - 1);
    cursor.clamp(position.min(bottom), bottom)
}

impl App {
    /// Scroll the active non-wrapping view horizontally by `delta` columns.
    pub(super) fn scroll_columns(&mut self, delta: i32) {
        let word_wrap = self.tabs.get(self.active).is_some_and(|tab| {
            tab.word_wrap(
                self.settings
                    .editor
                    .for_language(tab.config_file_type())
                    .word_wrap(),
            )
        });
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        match &mut tab.kind {
            TabKind::Code { buffer, .. } if !word_wrap => {
                tab.editor.scroll_columns(buffer, delta);
            },
            TabKind::CommitGraph { column, .. } => adjust(column, delta),
            TabKind::Commit { view, .. } | TabKind::Compare { view, .. } => {
                adjust(&mut view.column, delta);
            },
            kind => {
                if let Some(pager) = kind.pager_mut() {
                    adjust(&mut pager.column, delta);
                }
            },
        }
    }

    /// Route a mouse event that landed on a scrollbar track.
    ///
    /// Returns `true` when the pointer was on a track, so the event is consumed even
    /// where the gesture does nothing — the column belongs to the bar, and a press
    /// there must never fall through to the view beside it.
    pub(super) fn scrollbar_mouse(&mut self, mouse: MouseEvent) -> bool {
        let Some(hit) = self.last_frame.scroll.at(mouse.column, mouse.row) else {
            return false;
        };
        let extent = hit.track.extent();
        match mouse.kind {
            // One unit per notch, against the three the content area moves. A track
            // cell stands for many lines on a long file, and a proportional drag
            // cannot address the lines in between, so the bar is where the fine
            // control lives. Going through the absolute setter is what makes this a
            // single unit even on the views whose wheel handlers throw the magnitude
            // away — the commit browser, the sidebar lists, a document's pages.
            MouseEventKind::ScrollDown | MouseEventKind::ScrollRight => {
                self.scroll_surface_to(hit.surface, extent.step(1), extent.viewport);
            },
            MouseEventKind::ScrollUp | MouseEventKind::ScrollLeft => {
                self.scroll_surface_to(hit.surface, extent.step(-1), extent.viewport);
            },
            MouseEventKind::Down(MouseButton::Left) => {
                match hit.track.hit(mouse.column, mouse.row) {
                    Some(TrackHit::Thumb) => {
                        self.scroll_drag = Some(ScrollDrag {
                            surface: hit.surface,
                            track: hit.track,
                            origin_cell: hit.track.along(mouse.column, mouse.row),
                            origin_position: extent.position,
                        });
                    },
                    Some(TrackHit::Before) => {
                        self.scroll_surface_to(hit.surface, extent.page_back(), extent.viewport);
                    },
                    Some(TrackHit::After) => {
                        self.scroll_surface_to(hit.surface, extent.page_forward(), extent.viewport);
                    },
                    None => {},
                }
            },
            _ => {},
        }
        true
    }

    /// Apply a thumb drag: the position it was grabbed at, moved by how far the
    /// pointer has travelled along the track since.
    pub(super) fn scroll_drag_to(&mut self, drag: ScrollDrag, column: u16, row: u16) {
        let cells = i32::from(drag.track.along(column, row)) - i32::from(drag.origin_cell);
        let extent = drag.track.extent();
        let position = extent.position_after_drag(drag.track.length(), drag.origin_position, cells);
        self.scroll_surface_to(drag.surface, position, extent.viewport);
    }

    /// Put `surface`'s first visible unit at `position`, in that surface's own unit.
    ///
    /// `viewport` comes from the track that was grabbed, so a surface measured in
    /// something other than terminal rows — the GitHub dashboard counts items several
    /// rows tall, the language-servers inventory counts servers — keeps its own scale
    /// without this having to re-derive it.
    pub(super) fn scroll_surface_to(
        &mut self,
        surface: ScrollSurface,
        position: usize,
        viewport: usize,
    ) {
        match surface {
            ScrollSurface::TabRows => self.scroll_tab_rows_to(position, viewport),
            ScrollSurface::TabColumns => self.scroll_tab_columns_to(position),
            ScrollSurface::EditorPreview => self.set_markdown_preview_scroll(position),
            ScrollSurface::EditorPreviewColumns => self.scroll_table_columns_to(position),
            ScrollSurface::GithubPage => self.scroll_github_page_to(position, viewport),
            ScrollSurface::GithubPullRequestCommits => {
                if let Some(view) = self.github.active_page_mut() {
                    view.scroll_commits_to(position);
                }
            },
            // The tree's offset is pinned to its cursor by the render, so the cursor
            // travels with the window.
            ScrollSurface::Explorer => self.explorer.scroll_to(position, viewport),
            ScrollSurface::Outline => {
                let len = self.outline.sel.len();
                self.outline.scroll = position;
                let cursor = cursor_in_window(self.outline.sel.cursor(), position, viewport, len);
                self.outline.sel.move_to(cursor);
            },
            // Search and spelling keep no offset at all: their list is rebuilt from a
            // fresh `ListState` every frame, so the window *is* a function of the
            // cursor. Selecting the row that would sit at the bottom of the wanted
            // window is what makes ratatui's minimal scroll land the top of it on
            // `position`.
            ScrollSurface::SearchResults => {
                let len = self.search.rows.len();
                let cursor = window_bottom(position, viewport, len);
                self.search.selection.move_to(cursor);
            },
            ScrollSurface::SpellingResults => {
                let len = self.spelling.rows.len();
                let cursor = window_bottom(position, viewport, len);
                self.spelling.selection.move_to(cursor);
            },
            ScrollSurface::TodoResults => {
                let len = self.todos.rows.len();
                let cursor = window_bottom(position, viewport, len);
                self.todos.selection.move_to(cursor);
            },
            ScrollSurface::ProblemResults => {
                let len = self.problems.rows.len();
                let cursor = window_bottom(position, viewport, len);
                self.problems.selection.move_to(cursor);
            },
            ScrollSurface::HierarchyResults => {
                if let Some(tree) = self.hierarchy.tree.as_mut() {
                    let cursor = window_bottom(position, viewport, tree.row_count());
                    tree.select(cursor);
                }
            },
            ScrollSurface::DebugResults => {
                let len = self.debugger.panel.rows.len();
                let cursor = window_bottom(position, viewport, len);
                self.debugger.panel.selection.move_to(cursor);
            },
            ScrollSurface::CommitFileRail => self.commit_rail_scroll_to(position),
            // Routed as a delta so the commit log keeps its lazy-loading trigger.
            ScrollSurface::ScmChanges => {
                self.scm_scroll_changes(delta_to(self.scm_ui.offset, position));
            },
            ScrollSurface::ScmCommits => {
                self.scm_scroll_commits(delta_to(self.scm_ui.commits_offset, position));
            },
            ScrollSurface::ScmCommitInput => self.scroll_commit_input_to(position),
            ScrollSurface::CommitConsole => self.commit_console_scroll_to(position),
            ScrollSurface::CommitConsoleColumns => self.commit_console_scroll_columns_to(position),
            ScrollSurface::Completion => {
                if let Some(ui) = self.completion.popup.as_mut() {
                    ui.list.scroll_to(position, viewport);
                }
            },
        }
    }

    /// Land the GitHub page on an absolute offset.
    ///
    /// Separate from [`scroll_tab_rows_to`](Self::scroll_tab_rows_to) because the
    /// GitHub surface is not a tab: routing its scrollbar through the focused tab
    /// would drag whatever document sits behind it.
    fn scroll_github_page_to(&mut self, position: usize, viewport: usize) {
        if let Some(view) = self.github.active_page_mut() {
            view.scroll_to(position, viewport);
        }
    }

    /// The absolute counterpart to [`scroll_lines`](Self::scroll_lines): the same
    /// per-tab-kind split, but landing on a position instead of stepping by a delta.
    ///
    /// `viewport` is in whatever unit the grabbed track's extent counts, and only the
    /// language-servers inventory reads it — every other tab kind here owns an offset
    /// the render honours, so landing on a position is the whole job for them.
    fn scroll_tab_rows_to(&mut self, position: usize, viewport: usize) {
        // Borrowed before the tab, from a different field, so the manager arm can
        // read the inventory it filters while holding its view mutably.
        let language_servers = &self.lsp_runtime.servers;
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        match &mut tab.kind {
            // Buffer lines, the unit `visible_lines()` reports the extent in.
            TabKind::Code { .. } => tab.editor.scroll_to_line(clamp_u32(position)),
            TabKind::MarkdownPreview { scroll, .. } => *scroll = clamp_u16(position),
            TabKind::Commit { view, .. } | TabKind::Compare { view, .. } => {
                view.scroll = clamp_u16(position);
            },
            TabKind::Hex { scroll, .. } => *scroll = position,
            // The render re-derives this offset from the selection every frame, so a
            // position written on its own is undone before it is ever seen: the cursor
            // has to travel into the window the pointer asked for. The cards are
            // variable height, so the extent counts *servers* — which is what makes
            // this the one arm `viewport` is carried for.
            TabKind::LanguageServers(view) => {
                let len = view.visible_indices(language_servers).len();
                let bottom = position.saturating_add(viewport.max(1) - 1);
                // Deliberately not `cursor_in_window`: that lands an outside cursor on
                // the *nearer* edge, and for a list of variable-height cards the bottom
                // edge is a promise this cannot keep. `viewport` was measured at the
                // old offset, so it does not say how many cards fit at the new one, and
                // asking the pin for an unmeasured fit is answered by nudging the offset
                // past the position asked for — permanently, on the first card, whenever
                // the cards above it are taller. The window's *top* is always honoured,
                // because the pin keeps `offset == selected` whatever the heights.
                if view.selected < position || view.selected > bottom {
                    view.selected = position.min(len.saturating_sub(1));
                }
                view.offset = position;
            },
            // The graph view pans freely: dragging its scrollbar moves the viewport and
            // leaves the selection where the user put it.
            TabKind::CommitGraph { .. } => self.graph_scroll_to(position),
            #[cfg(feature = "pdf")]
            TabKind::Document {
                page, page_count, ..
            } => *page = position.min(page_count.saturating_sub(1)),
            kind => {
                if let Some(pager) = kind.pager_mut() {
                    pager.scroll = clamp_u16(position);
                }
            },
        }
    }

    /// Pan the commit view's changed-file rail by `delta` rows.
    ///
    /// The rail owns an offset the renderer honours rather than deriving one from a
    /// cursor, so the wheel writes it directly. The upper bound belongs to the paint
    /// — only it knows how many rows the current folds leave and how tall the rail
    /// came out — so this only has to keep the offset non-negative.
    pub(super) fn commit_rail_scroll(&mut self, delta: i32) {
        let Some(view) = self.active_commit_view() else {
            return;
        };
        adjust(&mut view.rail_scroll, delta);
    }

    /// Land the changed-file rail on an absolute offset, for its scrollbar.
    fn commit_rail_scroll_to(&mut self, position: usize) {
        if let Some(view) = self.active_commit_view() {
            view.rail_scroll = clamp_u16(position);
        }
    }

    /// The absolute counterpart to [`scroll_columns`](Self::scroll_columns).
    fn scroll_tab_columns_to(&mut self, position: usize) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        match &mut tab.kind {
            TabKind::Code { .. } => tab.editor.scroll_to_column(clamp_u32(position)),
            TabKind::CommitGraph { column, .. } => *column = clamp_u16(position),
            TabKind::Commit { view, .. } | TabKind::Compare { view, .. } => {
                view.column = clamp_u16(position);
            },
            kind => {
                if let Some(pager) = kind.pager_mut() {
                    pager.column = clamp_u16(position);
                }
            },
        }
    }

    /// Scroll the active code tab's in-editor Markdown or TSV preview and align the
    /// source editor to what the preview then shows first.
    pub(super) fn scroll_markdown_preview(&mut self, delta: i32) {
        let current = self.tabs.get(self.active).map_or(0, |tab| {
            match (&tab.table_preview, &tab.markdown_preview) {
                (Some(table), _) => table.view.row(),
                (None, Some(preview)) => usize::from(preview.scroll),
                (None, None) => 0,
            }
        });
        let next = (current as i64 + i64::from(delta)).max(0) as usize;
        self.set_markdown_preview_scroll(next);
    }

    /// Put the in-editor Markdown preview's first visible wrapped line, or the table
    /// preview's first visible row, at `position`.
    ///
    /// The source pane follows, exactly as it does for the wheel: the two are kept in
    /// sync through the preview's source anchors, so a dragged preview bar must not
    /// leave the code beside it behind. A table row's offset is its source line's: the
    /// pinned header covers the line scrolled to, so the rows below it sit level with
    /// their own lines beside them. Sharing the pane, the table scrolls past its end as
    /// its source does; filling it, the table stops at its last page.
    pub(super) fn set_markdown_preview_scroll(&mut self, position: usize) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let TabKind::Code { buffer, .. } = &tab.kind else {
            return;
        };
        if let Some(table) = tab.table_preview.as_mut() {
            let rows = table.data.row_count();
            let row = position.min(if table.full_pane {
                rows.saturating_sub(table.view.visible_rows())
            } else {
                rows
            });
            table.view.scroll_to_row(row);
            tab.editor.scroll_to_line(clamp_u32(row));
            return;
        }
        let Some(preview) = tab.markdown_preview.as_mut() else {
            return;
        };
        let max = preview.wrapped.lines.len().saturating_sub(1);
        preview.scroll = u16::try_from(position.min(max)).unwrap_or(u16::MAX);
        let source = preview
            .wrapped
            .source_line_for_wrapped(usize::from(preview.scroll));
        let last = buffer.line_count().saturating_sub(1);
        tab.editor
            .scroll_to_line(u32::try_from(source.min(last)).unwrap_or(u32::MAX));
    }

    /// Pan the active tab's table preview by `delta` terminal columns. Returns `false`,
    /// doing nothing, when it has none.
    pub(super) fn scroll_table_columns(&mut self, delta: i32) -> bool {
        let Some(table) = self
            .tabs
            .get(self.active)
            .and_then(|tab| tab.table_preview.as_ref())
        else {
            return false;
        };
        let step = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
        let column = if delta < 0 {
            table.view.column().saturating_sub(step)
        } else {
            table.view.column().saturating_add(step)
        };
        self.scroll_table_columns_to(column);
        true
    }

    /// Put the table preview's leftmost terminal column at `position`; the next paint
    /// clamps it to the table.
    fn scroll_table_columns_to(&mut self, position: usize) {
        if let Some(table) = self
            .tabs
            .get_mut(self.active)
            .and_then(|tab| tab.table_preview.as_mut())
        {
            table.view.scroll_to_column(position);
        }
    }
}

/// Scroll `offset` the minimum distance that brings row `cursor` inside a viewport of
/// `height` rows. The three commit lists and the change list all need exactly this.
#[must_use]
pub(crate) fn keep_visible(cursor: usize, offset: usize, height: usize) -> usize {
    if cursor < offset {
        cursor
    } else if height > 0 && cursor >= offset + height {
        cursor + 1 - height
    } else {
        offset
    }
}

/// The row that must be selected for a minimal-scroll list to settle its window's
/// top on `position` — the bottom row of that window.
fn window_bottom(position: usize, viewport: usize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    position
        .saturating_add(viewport.saturating_sub(1))
        .min(len - 1)
}

/// The signed step from `from` to `to`, for the arms that route through an existing
/// delta-taking scroll so its side effects (lazy loading) still run.
fn delta_to(from: usize, to: usize) -> i32 {
    let from = i64::try_from(from).unwrap_or(i64::MAX);
    let to = i64::try_from(to).unwrap_or(i64::MAX);
    i32::try_from(to - from).unwrap_or(if to > from { i32::MAX } else { i32::MIN })
}

/// A position narrowed to the `u16` several views store their offset in.
pub(in crate::app) fn clamp_u16(position: usize) -> u16 {
    u16::try_from(position).unwrap_or(u16::MAX)
}

/// A position narrowed to the `u32` the editor stores its offsets in.
fn clamp_u32(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}

/// Step a `u16` offset by `delta`, clamped to the range the field can hold.
///
/// The upper bound is the type's, not the content's: the views that share this
/// leave the real cap to their paint, which is the only place that knows how tall
/// the content came out.
pub(in crate::app) fn adjust(offset: &mut u16, delta: i32) {
    let next = (i64::from(*offset) + i64::from(delta)).clamp(0, i64::from(u16::MAX));
    *offset = next as u16;
}

#[cfg(test)]
mod tests {
    use super::keep_visible;

    /// The clamp only moves the viewport when the cursor is actually outside it, and
    /// then by the minimum distance.
    #[test]
    fn keep_visible_scrolls_the_minimum_distance() {
        // Already inside: unchanged.
        assert_eq!(keep_visible(5, 3, 10), 3);
        // Above the viewport: the cursor becomes the top row.
        assert_eq!(keep_visible(1, 4, 10), 1);
        // Below the viewport: the cursor becomes the bottom row.
        assert_eq!(keep_visible(20, 4, 10), 11);
        // A zero-height viewport can't scroll anywhere.
        assert_eq!(keep_visible(20, 4, 0), 4);
    }
}
