//! Viewport state for tabs with custom render models.

use karet_editor::TableData;
use karet_editor::TableViewState;
use karet_markdown::WrappedDocument;

/// How a diff tab is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    /// One column: removals then additions.
    Unified,
    /// Two columns: old on the left, new on the right.
    SideBySide,
}

/// What a wrapped markdown preview was built at: `(document version, wrap width, image
/// generation, icon style)`. The generation moves when an image's reserved size does,
/// and the icon style leads every image chip, so a change in any re-wraps the preview.
pub(crate) type PreviewKey = (u64, u16, u64, karet_filetype::IconStyle);

/// View-local state for a rendered Markdown preview beside a code editor.
#[derive(Default)]
pub(crate) struct MarkdownPreviewState {
    /// The parsed and wrapped render model.
    pub(crate) wrapped: WrappedDocument,
    /// The key [`Self::wrapped`] was built at.
    pub(crate) rendered: Option<PreviewKey>,
    /// The first visible wrapped line.
    pub(crate) scroll: u16,
    /// Whether the preview fills the whole pane, hiding the source editor, rather
    /// than sharing the pane with it.
    pub(crate) full_pane: bool,
}

/// View-local state for a TSV file's table preview beside a code editor.
#[derive(Default)]
pub(crate) struct TablePreviewState {
    /// The parsed table.
    pub(crate) data: TableData,
    /// The document version [`Self::data`] was parsed from.
    pub(crate) parsed: Option<u64>,
    /// Where the table is scrolled to. Its row follows the source editor's first
    /// visible line (see `App::set_markdown_preview_scroll`).
    pub(crate) view: TableViewState,
    /// Whether the preview fills the whole pane, hiding the source editor, rather
    /// than sharing the pane with it.
    pub(crate) full_pane: bool,
}

/// View-local state for a rendered SVG preview beside a code editor (see
/// `crate::app::svg_preview`).
#[cfg(feature = "svg")]
#[derive(Default)]
pub(crate) struct SvgPreviewState {
    /// Whether the preview fills the whole pane, hiding the source editor, rather
    /// than sharing the pane with it.
    pub(crate) full_pane: bool,
    /// The `(columns, rows)` the last frame had for the picture, until a draw for
    /// them has been considered.
    pub(crate) wanted: Option<(u16, u16)>,
    /// What [`Self::shown`] or [`Self::error`] was drawn from, whichever is newer.
    pub(crate) drawn: Option<SvgKey>,
    /// The draw under way, if any.
    pub(crate) job: Option<SvgJob>,
    /// The last picture that drew.
    pub(crate) shown: Option<SvgRaster>,
    /// Why the last draw failed, if it did.
    pub(crate) error: Option<String>,
}

/// Everything a drawn SVG picture depends on: a change in any draws it again.
#[cfg(feature = "svg")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SvgKey {
    /// The document version.
    pub(crate) version: u64,
    /// The `(columns, rows)` it had room for.
    pub(crate) cells: (u16, u16),
    /// The pixels in one of those cells.
    pub(crate) cell_px: (u32, u32),
    /// Whether it was drawn for a Kitty terminal.
    pub(crate) kitty: bool,
}

/// An SVG picture being drawn on another thread.
#[cfg(feature = "svg")]
pub(crate) struct SvgJob {
    /// What it is drawn from.
    pub(crate) key: SvgKey,
    /// When it began.
    pub(crate) since: crate::pending::Pending,
    /// Where the picture, or why there is none, arrives.
    pub(crate) result: std::sync::mpsc::Receiver<Result<SvgRaster, String>>,
}

/// A drawn SVG picture.
#[cfg(feature = "svg")]
pub(crate) struct SvgRaster {
    /// The `(columns, rows)` it covers.
    pub(crate) cells: (u16, u16),
    /// How it is painted into them.
    pub(crate) paint: SvgPaint,
}

/// How an SVG picture is painted.
#[cfg(feature = "svg")]
pub(crate) enum SvgPaint {
    /// As halfblocks: a pixel a column, two a row.
    Pixels(karet_fileview::image::Image),
    /// As Kitty unicode placeholders, once the terminal holds the image.
    Placeholder {
        /// The image id.
        id: u32,
        /// The escapes sending and placing it, until they are written.
        payload: Option<String>,
    },
}
