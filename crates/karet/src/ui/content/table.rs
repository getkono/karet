//! Painting a TSV code tab's view-local table preview.

use karet_editor::TableData;
use karet_editor::TableView;

use super::super::*;
use crate::tab::TablePreviewState;

/// Draw the table into `area`, parsing `text` again only when the version of `buffer`
/// has moved.
///
/// Its first row is taken from `source_line`, the source editor's first visible line, in
/// either layout: the scroll commands move the source with the table, so the source is
/// where it was left when a full-pane table returns to the split. Beside its source the
/// table scrolls past its end as the source does, and the area is not inset, as prose
/// is, so that a row sits level with its line. A full-pane table has no source to stay
/// level with, and stops at its last page.
pub(super) fn draw(
    f: &mut Frame,
    theme: &Theme,
    area: Rect,
    (buffer, text, source_line): (&TextBuffer, &TextSnapshot, usize),
    preview: &mut TablePreviewState,
    hits: &mut ScrollHits,
) {
    if area.is_empty() {
        return;
    }
    let version = buffer.version();
    if preview.parsed != Some(version) {
        preview.data = TableData::from_tsv(text.as_str());
        preview.parsed = Some(version);
    }
    let axes = ScrollAxes {
        vertical: true,
        horizontal: true,
    };
    let (area, tracks) = reserve_tracks(area, axes);
    let (data, view) = (&preview.data, &mut preview.view);
    view.scroll_to_row(if preview.full_pane {
        let page = usize::from(area.height.saturating_sub(1));
        source_line.min(data.row_count().saturating_sub(page))
    } else {
        source_line
    });
    f.render_stateful_widget(TableView::new(data, theme), area, view);
    hits.record_both(
        tracks.paint(
            f.buffer_mut(),
            ScrollbarStyles::from_theme(theme),
            ScrollExtent::new(data.row_count(), view.row(), view.visible_rows()),
            ScrollExtent::new(data.width(), view.column(), area.width.into()),
        ),
        ScrollSurface::EditorPreview,
        ScrollSurface::EditorPreviewColumns,
    );
}
