//! Painting a code tab's view-local SVG preview (its model is `crate::app::svg_preview`).

use super::super::*;
use crate::tab::SvgPaint;
use crate::tab::SvgPreviewState;

/// Whether an SVG tab holds its document's text yet.
pub(super) enum Source<'a> {
    /// It does: this is worth drawing.
    Loaded,
    /// It has been loading since this moment.
    Loading(Option<Pending>),
    /// It never will, for this reason.
    Failed(&'a str),
}

impl<'a> Source<'a> {
    /// A tab without its text: failed with `error`, or else loading `since` a moment.
    pub(super) fn waiting(error: Option<&'a str>, since: Option<Pending>) -> Self {
        error.map_or(Self::Loading(since), Self::Failed)
    }
}

/// Draw the preview, if one is open, into `area`, and record the room it has for the draw that follows.
///
/// The last good picture stays up while a newer one is drawn, and while the source is
/// not valid SVG, which is most of the time spent typing it; the error then takes the
/// pane's last row, in the margin below the picture.
pub(super) fn draw(
    f: &mut Frame,
    theme: &Theme,
    area: Rect,
    source: Source<'_>,
    preview: Option<&mut SvgPreviewState>,
) {
    let inner = markdown_preview_rect(area);
    let Some(preview) = preview.filter(|_| !inner.is_empty()) else {
        return;
    };
    let mut failure = preview.error.as_deref();
    let mut loading = preview.job.as_ref().map(|job| job.since);
    match source {
        Source::Loaded => preview.wanted = Some((inner.width, inner.height)),
        Source::Loading(since) => loading = since,
        Source::Failed(error) => failure = Some(error),
    }
    let error_style = theme.style(ThemeRole::DiagnosticError);
    if let Some(raster) = &preview.shown {
        let rect = crate::app::svg_preview::centered(raster.cells, inner);
        match &raster.paint {
            SvgPaint::Pixels(picture) => picture.render_halfblocks_rows(
                raster.cells.0,
                raster.cells.1,
                0,
                rect,
                f.buffer_mut(),
            ),
            SvgPaint::Placeholder { id, .. } => crate::preview_images::kitty::paint(
                f.buffer_mut(),
                rect,
                *id,
                1,
                0,
                theme.role(ThemeRole::Background).to_ratatui(),
            ),
        }
        if let Some(error) = failure {
            let row = Rect::new(inner.x, area.bottom() - 1, inner.width, 1);
            f.render_widget(Paragraph::new(error).style(error_style), row);
        }
    } else if let Some(error) = failure {
        f.render_widget(
            Paragraph::new(format!("Cannot preview this SVG\n{error}"))
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true })
                .style(error_style),
            inner,
        );
    } else if loading.is_some_and(Pending::visible) {
        f.render_widget(
            Paragraph::new("Rendering SVG…")
                .alignment(Alignment::Center)
                .style(theme.style(ThemeRole::Muted)),
            inner,
        );
    }
}
