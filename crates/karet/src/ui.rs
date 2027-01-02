//! Ratatui layout and drawing for the IDE shell: a tab strip, an optional
//! breadcrumb, a switchable sidebar (explorer / search / source-control), the main
//! content area (the active tab), and a status bar.

pub(crate) mod commit;
mod commit_console;
#[cfg(test)]
pub(crate) use commit_console::console_lines;
mod confirm;
mod content;
mod display;
mod github;
mod language_servers;
mod lsp_badge;
mod markdown_images;
mod osc8;
mod panes;
mod rename;
mod reservation;
mod scm;
mod seam;
mod secondary;
mod sidebar;
mod status;
#[cfg(feature = "terminal")]
mod terminal;
mod view_chrome;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

use commit::*;
use content::*;
use display::EditorDisplay;
use github::*;
use karet_core::Decoration;
use karet_core::Diagnostic;
use karet_core::Highlights;
use karet_core::InlayHint;
use karet_core::SemanticBlocks;
use karet_core::Severity;
use karet_core::ThemeRole;
use karet_editor::Editor;
use karet_editor::EditorState;
use karet_filetype::FileKind;
use karet_fileview::hex::HexView;
use karet_fileview::image::GraphicsProtocol;
#[cfg(feature = "pdf")]
use karet_fileview::image::Image;
#[cfg(feature = "images")]
use karet_fileview::image::ImageWidget;
#[cfg(any(feature = "images", feature = "pdf"))]
use karet_fileview::image::fit_rect;
use karet_fileview::viewer::Placeholder;
use karet_markdown::WrappedDocument;
use karet_markdown::view::MarkdownView;
use karet_markdown::view::MarkdownViewState;
use karet_session::ConfigLayerStatus;
use karet_session::DocumentId;
use karet_session::LoadedConfig;
use karet_text::TextBuffer;
use karet_text::TextSnapshot;
use karet_theme::Theme;
use karet_vcs::StatusKind;
use karet_widgets::CompletionPopup;
use karet_widgets::Corner;
use karet_widgets::FileTree;
use karet_widgets::Spinner;
use karet_widgets::SplitAxis;
use karet_widgets::Toasts;
use karet_widgets::UiIcon;
use language_servers::*;
use markdown_images::PreviewEnv;
use panes::*;
use ratatui::Frame;
use ratatui::layout::Alignment;
use ratatui::layout::Constraint;
use ratatui::layout::Layout;
use ratatui::layout::Margin;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::text::Text;
use ratatui::widgets::Block;
use ratatui::widgets::Borders;
use ratatui::widgets::Clear;
use ratatui::widgets::List;
use ratatui::widgets::ListItem;
use ratatui::widgets::ListState;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Wrap;
use scm::draw_scm;
use secondary::*;
use sidebar::*;
use status::*;
use unicode_width::UnicodeWidthStr;
use view_chrome::*;

use crate::app::App;
use crate::app::LanguageServerBadgeSummary;
use crate::app::MIN_SCM_REGION;
use crate::app::OperationBlocker;
use crate::app::TabDrag;
use crate::app::TabHit;
use crate::app::TextFieldState;
use crate::app::ToastHit;
use crate::app::clamp_sidebar_width;
mod time;
pub(crate) use time::relative_time;

use crate::command::Command;
use crate::keymap::ChordStyle;
use crate::keymap::Context;
use crate::keymap::Focus;
use crate::pending::Pending;
use crate::tab::CommitFiles;
use crate::view::View;

/// Render single-line text-field content with a highlighted selection and an
/// insertion caret, through the shared `karet-widgets` text-area renderer.
pub(super) fn text_field_text(
    text: &str,
    edit: &TextFieldState,
    focused: bool,
    normal: Style,
    selection: Style,
    caret: Style,
) -> Text<'static> {
    karet_widgets::textarea::styled_text(
        text,
        focused.then(|| edit.cursor()),
        edit.selection(),
        karet_widgets::textarea::TextAreaStyle::new(normal, selection, caret),
    )
}

pub(crate) use commit::responsive::document_row as commit_document_row;
use content::diff as diff_paint;
pub(crate) use karet_widgets::scroll::ScrollAxes;
pub(crate) use karet_widgets::scroll::ScrollAxis;
pub(crate) use karet_widgets::scroll::ScrollBar;
pub(crate) use karet_widgets::scroll::ScrollExtent;
pub(crate) use karet_widgets::scroll::ScrollTrack;
pub(crate) use karet_widgets::scroll::ScrollbarStyles;
pub(crate) use karet_widgets::scroll::draw_scrollable_lines;
pub(crate) use karet_widgets::scroll::line_width;
pub(crate) use karet_widgets::scroll::reserve_tracks;

use crate::app::ContextMenuEntryExt;
pub(crate) use crate::app::FindBarRects;
use crate::app::FrameHits;
pub(crate) use crate::app::ScrollHits;
pub(crate) use crate::app::ScrollSurface;
use crate::keymap::SidebarPanel;
use crate::keymap::{self};
use crate::overlay::Overlay;
use crate::tab::FindState;
use crate::tab::MergeConflictState;
use crate::tab::Tab;
use crate::tab::TabKind;
use crate::tab::ViewMode;

/// Draw one frame of the shell.
///
/// Paints and records geometry only. The requests, fold openings and model
/// clamps a frame depends on run beforehand in [`App::prepare_frame`], so
/// drawing sends the backend nothing.
pub fn draw(f: &mut Frame, app: &mut App) {
    #[cfg(feature = "svg")]
    app.collect_svg_rasters();
    let theme = app.theme.clone();
    let area = f.area();
    // Every hit region is collected into a local and handed over at the end rather
    // than cleared on `app` up front: the panel draws already borrow `app` mutably,
    // so a field sink would not compile. One assignment is also one clear — no
    // half-rebuilt region can survive a frame that returns early, and a surface this
    // frame does not paint (Zen Mode's chrome rows, the panes under the GitHub
    // view, a hidden sidebar) records nothing and so claims no clicks.
    let mut hits = FrameHits {
        focused_pane: Some(app.focus_pane()),
        ..FrameHits::default()
    };

    // Top level: a one-row view switcher, the body (sidebar + panes) it sits above,
    // and a one-row status bar. Tab strips and breadcrumbs live *inside* each pane.
    // Zen Mode gives both rows to the body.
    let zen = app.modes.zen.is_some();
    let chrome_height = u16::from(!zen);
    let rows = Layout::vertical([
        Constraint::Length(chrome_height),
        Constraint::Min(0),
        Constraint::Length(chrome_height),
    ])
    .split(area);
    if !zen {
        draw_view_chrome(f, app, &theme, rows[0], &mut hits);
    }
    let body = rows[1];

    let sidebar = if app.sidebar_visible && app.view.shows_sidebar() {
        // Responsive clamp: `App::prepare_frame` already stored the clamped width;
        // clamping again here keeps a frame drawn without it inside the body.
        let width = clamp_sidebar_width(app.sidebar_width, body.width);
        let cols = Layout::horizontal([
            Constraint::Length(width),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(body);
        hits.sidebar_rect = cols[0];
        hits.sidebar_divider_x = cols[1].x;
        hits.main_rect = cols[2];
        Some((cols[0], cols[1]))
    } else {
        hits.main_rect = body;
        None
    };

    if let Some((rect, divider)) = sidebar {
        draw_sidebar(f, app, &theme, rect, &mut hits);
        draw_sidebar_divider(f, &theme, divider, app.sidebar_resizing);
    }

    // On wide terminals the fixed-width outline reserves space. On narrow ones it
    // temporarily overlays the right edge and dismisses as soon as the editor is used.
    let mut outline_area = None;
    let mut outline_divider = None;
    app.outline.overlay = false;
    let outline_shown = app.outline.visible && app.view == View::Editor;
    if outline_shown && hits.main_rect.width > app.outline.width + 8 {
        let region = hits.main_rect;
        let cols = Layout::horizontal([
            Constraint::Min(0),
            Constraint::Length(1),
            Constraint::Length(app.outline.width),
        ])
        .split(region);
        hits.main_rect = cols[0];
        app.outline.rect = cols[2];
        outline_area = Some(cols[2]);
        outline_divider = Some(cols[1]);
    } else if outline_shown && hits.main_rect.width > 0 {
        let main = hits.main_rect;
        let width = app.outline.width.min(main.width);
        let rect = Rect::new(
            main.right().saturating_sub(width),
            main.y,
            width,
            main.height,
        );
        app.outline.rect = rect;
        app.outline.overlay = true;
        outline_area = Some(rect);
    } else {
        app.outline.rect = Rect::default();
        app.outline.content_rect = Rect::default();
    }

    let main = hits.main_rect;
    match app.view {
        View::Editor => draw_panes(f, app, &theme, main, &mut hits),
        // The panes are not drawn under another view, so they record no hit
        // regions; the inlay hints kept on the app are dropped with them.
        View::GitHub => {
            app.clear_inlay_hits();
            draw_github_view(f, app, &theme, main, &mut hits.scroll);
        },
    }
    if let Some(divider) = outline_divider {
        draw_sidebar_divider(f, &theme, divider, false);
    }
    if let Some(area) = outline_area {
        draw_outline(f, app, &theme, area, &mut hits.scroll);
    }
    draw_drop_preview(f, app, &theme, &hits.panes);
    if !zen {
        draw_status(f, app, &theme, rows[2], &mut hits);
    }

    // The signature popup sits above the caret, under the completion popup
    // that may open below it (and over it, where the editor is too short).
    let editor = hits.editor_rect();
    draw_signature(f, app, &theme, editor);
    // The completion popup floats over the editor, anchored at the caret; it
    // sits under modal overlays and toasts.
    draw_completion(f, app, &theme, editor, &mut hits.scroll);
    // The hover popup floats the same way (they never overlap in practice —
    // one follows typing, the other an explicit keystroke).
    draw_hover(f, app, &theme, editor);
    // An inlay hint's tooltip, against the hint the pointer rests on.
    draw_inlay_tooltip(f, app, &theme, editor);
    // The rename prompt floats over both: while it is open, nothing else is
    // being typed into.
    rename::draw_rename(f, app, &theme, editor);
    draw_diagnostic_view(f, app, &theme, area);

    if let Some(overlay) = app.keyboard.overlay() {
        // Quick-open over a first walk (or a symbol request) that is taking a
        // while says so.
        let loading = app
            .quick_open_loading()
            .is_some_and(|pending| pending.visible());
        draw_overlay(f, overlay, loading, &theme, area);
    }
    if let Some(rev) = &app.rev_input {
        draw_rev_input(f, rev, &theme, area);
    }
    draw_context_menu(f, app, &theme, area);
    // A confirmation outranks every picker and menu: it is a question the user
    // must answer before anything under it can matter.
    confirm::draw_confirm(f, app, &theme, area);
    if let Some(blocker) = &app.operation_blocker {
        draw_operation_blocker(f, blocker, &theme, area);
    }

    // The commit console sits above the pickers but below a confirmation and the
    // toasts: it is a log to read, not a question to answer.
    commit_console::draw_commit_console(f, app, &theme, area, &mut hits.scroll);

    // Toasts float above everything, including the modal overlay.
    draw_toasts(f, app, &theme, area, &mut hits);

    app.last_frame = hits;
    // Every preview has looked up the images it shows: the rest may be evicted.
    app.preview_images.end_frame();
    // And every SVG preview has said how much room it has.
    #[cfg(feature = "svg")]
    app.request_svg_rasters();
}

/// Draw the modal explaining why a destructive operation is delaying shutdown.
fn draw_operation_blocker(f: &mut Frame, blocker: &OperationBlocker, theme: &Theme, area: Rect) {
    let rect = centered(area, 62, 7);
    let block = Block::default()
        .borders(Borders::ALL)
        .title("Finishing source control operation")
        .border_style(theme.style(ThemeRole::DiagnosticWarning))
        .style(Style::default().bg(theme.role(ThemeRole::Background).to_ratatui()));
    let inner = block.inner(rect);
    f.render_widget(Clear, rect);
    f.render_widget(block, rect);
    let remaining = blocker
        .deadline
        .saturating_duration_since(Instant::now())
        .as_secs();
    let text = vec![
        Line::raw(format!("{} must finish before karet exits.", blocker.label)),
        Line::raw(""),
        Line::raw(format!("Waiting up to {remaining}s · Esc cancels quit")),
    ];
    f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), inner);
}

/// Draw the signature-help popup above the caret, so the completion popup
/// below it can show at the same time; below the caret only when there is no
/// row above. Shifted left to stay inside the editor, and not drawn under an
/// open hover popup, which the user asked for more recently.
fn draw_signature(f: &mut Frame, app: &App, theme: &Theme, editor: Rect) {
    let Some(ui) = app.signature.ui.as_ref() else {
        return;
    };
    if app.hover_ui.is_some() || editor.width == 0 || editor.height == 0 {
        return;
    }
    let caret_cell = {
        let Some(tab) = app.tabs.get(app.active) else {
            return;
        };
        let TabKind::Code {
            doc: Some(doc),
            buffer,
            folds,
            folded,
            ..
        } = &tab.kind
        else {
            return;
        };
        if *doc != ui.doc {
            return;
        }
        let fold_lines = crate::app::resolve_folds(folds, folded);
        tab.editor.primary_caret_cell(editor, buffer, &fold_lines)
    };
    let Some((caret_x, caret_y)) = caret_cell else {
        return; // caret scrolled out of view
    };
    let popup = karet_widgets::SignaturePopup::new(&ui.help, theme).shown(ui.shown());
    let (width, rows) = popup.desired_size(editor.width);
    let above = caret_y.saturating_sub(editor.top());
    let below = editor.bottom().saturating_sub(caret_y.saturating_add(1));
    let (y, height) = if above > 0 {
        let height = rows.min(above);
        (caret_y - height, height)
    } else {
        (caret_y.saturating_add(1), rows.min(below))
    };
    if width == 0 || height == 0 {
        return;
    }
    let x = caret_x.clamp(
        editor.left(),
        editor.right().saturating_sub(width).max(editor.left()),
    );
    let rect = Rect::new(x, y, width, height);
    f.render_widget(Clear, rect);
    f.render_widget(popup, rect);
}

/// Draw the scrollable diagnostic detail view (Ctrl+K Ctrl+M): a centered
/// modal rendering the composed markdown through `MarkdownView`, so fenced
/// TypeScript types come out highlighted and long errors scroll.
fn draw_diagnostic_view(f: &mut Frame, app: &mut App, theme: &Theme, area: Rect) {
    let Some(view) = app.diagnostic_view.as_mut() else {
        return;
    };
    let width = area.width.saturating_sub(8).clamp(24, 100);
    let height = area.height.saturating_sub(4).clamp(5, 28);
    let rect = centered(area, width, height);
    // The view is modal for the pointer too: a click inside it is kept, one
    // outside it dismisses it, so the mouse needs to know where it is.
    view.rect = rect;
    let block = Block::default()
        .borders(Borders::ALL)
        .title("Diagnostics · ↑↓ scroll · Esc closes")
        .border_style(theme.style(ThemeRole::LineNumberActive))
        .style(Style::default().bg(theme.role(ThemeRole::Background).to_ratatui()));
    let inner = block.inner(rect);
    f.render_widget(Clear, rect);
    f.render_widget(block, rect);
    if view.wrapped.as_ref().map(|(w, _)| *w) != Some(inner.width) {
        let doc = karet_markdown::parse(&view.markdown);
        view.wrapped = Some((inner.width, doc.wrap(inner.width)));
    }
    let Some((_, wrapped)) = view.wrapped.as_ref() else {
        return;
    };
    let mut state = MarkdownViewState {
        scroll: view.scroll,
    };
    f.render_stateful_widget(MarkdownView::new(wrapped, theme), inner, &mut state);
    // The widget clamps the scroll to the document; keep the clamped value.
    view.scroll = state.scroll;
}

/// Draw the centered go-to-commit (revision) input prompt.
fn draw_rev_input(f: &mut Frame, rev: &str, theme: &Theme, area: Rect) {
    let width = area.width.clamp(20, 60);
    let rect = centered(area, width, 3);
    let block = Block::default()
        .borders(Borders::ALL)
        .title("Go to commit")
        .border_style(theme.style(ThemeRole::LineNumberActive))
        .style(Style::default().bg(theme.role(ThemeRole::Background).to_ratatui()));
    let inner = block.inner(rect);
    f.render_widget(Clear, rect);
    f.render_widget(block, rect);
    let line = Line::from(vec![
        Span::styled("› ", theme.style(ThemeRole::LineNumber)),
        Span::styled(rev.to_string(), theme.style(ThemeRole::Foreground)),
        Span::styled(" ", Style::default().add_modifier(Modifier::REVERSED)),
    ]);
    f.render_widget(Paragraph::new(line), inner);
}

/// Immutable per-pane render inputs, bundled to keep the render helpers' signatures
/// small.
struct PaneCtx<'a> {
    theme: &'a Theme,
    root: &'a Path,
    icon_style: karet_filetype::IconStyle,
    graphics: GraphicsProtocol,
    /// Whether this pane holds the window focus (affects tab-strip styling).
    pane_focused: bool,
    /// Whether the editor should draw its caret as focused.
    editor_focused: bool,
    /// Whether the app will draw a Kitty graphics caret after this frame.
    graphical_cursor: bool,
    /// Language-resolved word-wrap override; `None` delegates to the active file type.
    word_wrap: Option<bool>,
    /// Language-resolved gutter, cursor-line, ruler, scroll-margin and
    /// sticky-scroll settings.
    display: EditorDisplay<'a>,
    /// Per-document hard-tab display width.
    tab_width: u16,
    /// Complete diagnostic sets keyed by backend document.
    diagnostics: &'a HashMap<DocumentId, Vec<Diagnostic>>,
    /// Inlay hints keyed by backend document, in buffer columns.
    inlay_hints: &'a HashMap<DocumentId, Vec<InlayHint>>,
    /// Code lenses keyed by backend document, in buffer columns; empty while
    /// `editor.codeLens` is off.
    code_lenses: &'a HashMap<DocumentId, Vec<karet_core::CodeLens>>,
    /// The language servers' colours keyed by backend document, each with the
    /// buffer version its ranges are positioned against.
    document_colors: &'a crate::app::HeldColors,
    /// Cached document symbols keyed by backend document, for the breadcrumb's
    /// enclosing-symbol chain.
    symbols: &'a HashMap<DocumentId, Vec<karet_core::Symbol>>,
    /// Uncommitted-line gutter markers keyed by backend document; `None` while
    /// `git.decorations` is off.
    line_changes: Option<&'a HashMap<DocumentId, Vec<Decoration>>>,
    /// The client's one copy of the language-server inventory, which the manager
    /// tab draws from. Held on the app rather than the view, so a background
    /// pane's manager tab and the focused one cannot disagree.
    language_servers: &'a [karet_session::LanguageServerStatus],
    /// The find bar to draw atop this pane's content, if any (focused pane only).
    /// Owned (not borrowed): it now lives on the active `Tab` itself, and
    /// `render_pane` needs a mutable borrow of the tabs slice at the same time.
    find: Option<FindState>,
    /// Stale-checked inline blame for the focused editor.
    blame: Option<karet_core::VirtualText>,
    /// The Ctrl-hovered symbol to underline as navigable (focused pane only).
    definition_underline: Option<Decoration>,
    /// The code-action lightbulb on the caret line (focused pane only).
    code_action_bulb: Option<Decoration>,
    /// The ghost text on show at the caret: its first line after the caret
    /// and its further lines as rows below (focused pane only).
    inline_ghost: Option<(
        Option<karet_core::VirtualText>,
        Vec<karet_core::VirtualLine>,
    )>,
    /// The occurrences of the symbol under the caret (focused pane only).
    occurrences: Vec<Decoration>,
    /// Whether the blame decoration represents an attributed commit.
    blame_clickable: bool,
    /// Mouse position over a link in this pane, used for hover emphasis.
    markdown_link_hover: Option<(u16, u16)>,
    /// The live pointer selection to paint over this pane's rows (focused pane
    /// only) — read-only surfaces have no selection state of their own.
    selection: Option<crate::app::SurfaceSelection>,
    /// Mouse position over a format-specific pane action.
    pane_action_hover: Option<(u16, u16)>,
    /// What the markdown preview renders beyond text: mermaid fences and images.
    preview: PreviewEnv<'a>,
    /// Whether to tint visible color literals with their own color.
    color_highlight: bool,
    /// Dependency-freshness hints per open manifest.
    manifest_hints: &'a HashMap<DocumentId, (u64, Vec<karet_session::ManifestHint>)>,
    /// Armed breakpoints per absolute file path: line → verified.
    breakpoints: &'a HashMap<PathBuf, std::collections::BTreeMap<u32, bool>>,
    /// The debuggee's stop location, for the stopped-line tint.
    debug_stopped: Option<&'a (PathBuf, u32)>,
    /// Every ref per commit hash, for log-row decorations.
    ref_labels: &'a HashMap<String, Vec<karet_vcs::RefLabel>>,
    /// Branch, upstream and divergence, for the commit-graph header.
    repo_state: Option<&'a karet_vcs::RepositoryState>,
    /// This pane's own language-server condition, badged in its breadcrumb.
    ///
    /// Resolved per pane rather than read from the focused tab: a split showing a
    /// healthy Rust file beside a broken Python one has to say so twice.
    lsp_badge: Option<LanguageServerBadgeSummary>,
}

/// What a rendered pane reported back for hit-testing and image placement.
struct RenderedPane {
    tabstrip_rect: Rect,
    tab_hits: Vec<TabHit>,
    action_hits: Vec<(u16, u16, Command)>,
    breadcrumb_rect: Rect,
    breadcrumb_hits: Vec<crate::app::BreadcrumbHit>,
    lsp_badge_hit: Option<(u16, u16)>,
    content_rect: Rect,
    editor_rect: Rect,
    markdown_preview_rect: Rect,
    image_area: Option<Rect>,
    commit_badge_rect: Option<Rect>,
    commit_file_hits: Vec<crate::app::CommitFileHit>,
    commit_dir_hits: Vec<crate::app::CommitDirHit>,
    commit_rail_rect: Rect,
    commit_collapse_hits: Vec<crate::app::CommitCollapseHit>,
    blame_rect: Option<Rect>,
    inlay_hits: Vec<crate::app::InlayHintHit>,
    markdown_link_hits: Vec<crate::app::MarkdownLinkHit>,
    select_regions: Vec<crate::app::SelectRegion>,
    find_rects: FindBarRects,
}

/// Geometry a tab's content reported for post-draw use: a reserved Kitty image rect
/// and the commit view's signature-badge rect (for double-click hit-testing).
#[derive(Default)]
struct PaneContent {
    editor_rect: Rect,
    markdown_preview_rect: Rect,
    image_area: Option<Rect>,
    badge_rect: Option<Rect>,
    file_hits: Vec<crate::app::CommitFileHit>,
    dir_hits: Vec<crate::app::CommitDirHit>,
    rail_rect: Option<Rect>,
    collapse_hits: Vec<crate::app::CommitCollapseHit>,
    blame_rect: Option<Rect>,
    /// Where each inlay-hint label part was painted.
    inlay_hits: Vec<crate::app::InlayHintHit>,
    markdown_link_hits: Vec<crate::app::MarkdownLinkHit>,
    select_regions: Vec<crate::app::SelectRegion>,
}

/// A `width`×`height` rect centered within `area`.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// Draw the vertical divider between the sidebar and the main area. It doubles as
/// the drag handle for resizing the sidebar; it brightens while a resize is active.
fn draw_sidebar_divider(f: &mut Frame, theme: &Theme, area: Rect, active: bool) {
    let role = if active {
        ThemeRole::LineNumberActive
    } else {
        ThemeRole::IndentGuide
    };
    let style = theme.style(role);
    let buf = f.buffer_mut();
    for y in area.y..area.bottom() {
        buf.set_string(area.x, y, "\u{2502}", style); // │
    }
}

/// Draw a pane's tab strip and return its rect plus per-tab clickable regions. The
/// active tab is emphasized when the pane is focused, and muted when it is not, so
/// the focused pane reads clearly.
fn draw_pane_tabs(
    f: &mut Frame,
    tabs: &[Tab],
    active: usize,
    ctx: &PaneCtx<'_>,
    area: Rect,
) -> (Rect, Vec<TabHit>, Vec<(u16, u16, Command)>) {
    let mut hits = Vec::new();
    let mut spans = Vec::new();
    let mut x = area.x;
    let titles = tab_display_titles(tabs, ctx.root, ctx.icon_style);
    for (i, tab) in tabs.iter().enumerate() {
        let style = tab_text_style(ctx.theme, i == active, ctx.pane_focused, tab.is_preview);
        // A pre-allocated 1-cell status slot keeps the layout stable: `●` for
        // unsaved changes (a spinner frame while a slow save writes), else blank.
        let mark = save_mark(tab, ctx.icon_style);
        let title = &titles[i];
        let label_w = 4u16
            .saturating_add(cell_width(&title.prefix))
            .saturating_add(cell_width(&title.name));
        let start = x;
        spans.push(Span::styled(format!(" {mark} "), style));
        if !title.prefix.is_empty() {
            spans.push(Span::styled(
                title.prefix.clone(),
                tab_prefix_style(ctx.theme, style, i == active, ctx.pane_focused),
            ));
        }
        spans.push(Span::styled(title.name.clone(), style));
        spans.push(Span::styled(" ", style));
        spans.push(Span::styled("\u{00d7}", style));
        spans.push(Span::styled(" ", style));
        let close = start + label_w;
        x = close + 2;
        hits.push(TabHit {
            start,
            end: x,
            close,
        });
    }
    let bar = Style::default().bg(ctx.theme.role(ThemeRole::Background).to_ratatui());
    f.render_widget(Paragraph::new(Line::from(spans)).style(bar), area);
    let actions = tabs.get(active).map_or_else(Vec::new, pane_actions);
    let visible = usize::from(area.width / 3).min(actions.len());
    let start = area
        .right()
        .saturating_sub(u16::try_from(visible.saturating_mul(3)).unwrap_or(u16::MAX));
    let mut action_hits = Vec::with_capacity(visible);
    for (index, (icon, command, active)) in actions.into_iter().take(visible).enumerate() {
        let x = start.saturating_add(u16::try_from(index.saturating_mul(3)).unwrap_or(u16::MAX));
        let hovered = ctx
            .pane_action_hover
            .is_some_and(|(col, row)| row == area.y && col >= x && col < x.saturating_add(3));
        let state = match (active, hovered) {
            (true, true) => ChromeButtonState::ActiveHovered,
            (true, false) => ChromeButtonState::Active,
            (false, true) => ChromeButtonState::Hovered,
            (false, false) => ChromeButtonState::Normal,
        };
        f.buffer_mut().set_string(
            x,
            area.y,
            format!(" {} ", icon.glyph(ctx.icon_style)),
            chrome_button_style(ctx.theme, state)
                .bg(ctx.theme.role(ThemeRole::Background).to_ratatui()),
        );
        action_hits.push((x, x.saturating_add(3), command));
    }
    (area, hits, action_hits)
}

fn pane_actions(tab: &Tab) -> Vec<(UiIcon, Command, bool)> {
    let previews = |full_pane: Option<bool>| {
        [
            (
                UiIcon::Preview,
                Command::MarkdownPreviewSide,
                full_pane.is_some(),
            ),
            (
                UiIcon::PreviewFullPane,
                Command::MarkdownPreviewFullPane,
                full_pane == Some(true),
            ),
        ]
    };
    match &tab.kind {
        TabKind::Code { .. } if tab.is_markdown() => {
            let full_pane = tab.markdown_preview.as_ref().map(|open| open.full_pane);
            let mut actions = previews(full_pane).to_vec();
            actions.push((UiIcon::FormatTable, Command::FormatMarkdownTables, false));
            actions
        },
        TabKind::Code { .. } if tab.is_tsv() => {
            previews(tab.table_preview.as_ref().map(|open| open.full_pane)).to_vec()
        },
        #[cfg(feature = "svg")]
        TabKind::Code { .. } if tab.is_svg() => {
            previews(tab.svg_preview.as_ref().map(|open| open.full_pane)).to_vec()
        },
        TabKind::Code { path, .. }
            if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("tex")) =>
        {
            vec![(UiIcon::Preview, Command::LatexBuildPreview, false)]
        },
        _ => Vec::new(),
    }
}

fn tab_text_style(theme: &Theme, active: bool, pane_focused: bool, preview: bool) -> Style {
    let mut style = if active && pane_focused {
        theme
            .style(ThemeRole::Foreground)
            .add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else if active {
        // Active tab of an unfocused pane: a distinct accent keeps pane ownership
        // visible without competing with the reversed tab in the focused pane.
        theme
            .style(ThemeRole::DiagnosticInfo)
            .add_modifier(Modifier::BOLD)
    } else {
        theme.style(ThemeRole::LineNumber)
    };
    // The preview tab (VS Code-style single-reused-slot tab) renders italicized so
    // it reads as provisional until edited or promoted.
    if preview {
        style = style.add_modifier(Modifier::ITALIC);
    }
    style
}

fn tab_prefix_style(theme: &Theme, base: Style, active: bool, pane_focused: bool) -> Style {
    let muted = theme.role(ThemeRole::Muted).to_ratatui();
    if active && pane_focused {
        base.remove_modifier(Modifier::REVERSED)
            .fg(muted)
            .bg(theme.role(ThemeRole::Foreground).to_ratatui())
    } else {
        base.fg(muted)
    }
}

struct TabDisplayTitle {
    prefix: String,
    name: String,
}

fn tab_display_titles(
    tabs: &[Tab],
    root: &Path,
    icon_style: karet_filetype::IconStyle,
) -> Vec<TabDisplayTitle> {
    tabs.iter()
        .map(|tab| {
            let raw_name = tab_name(tab);
            let duplicate = tabs
                .iter()
                .filter(|other| tab_name(other) == raw_name)
                .count()
                > 1;
            let prefix = if duplicate {
                tab.path().and_then(|path| tab_parent_prefix(path, root))
            } else {
                None
            }
            .unwrap_or_default();
            let name = if tab.is_symlink {
                format!("{raw_name} {}", UiIcon::Symlink.glyph(icon_style))
            } else {
                raw_name
            };
            TabDisplayTitle { prefix, name }
        })
        .collect()
}

fn tab_name(tab: &Tab) -> String {
    tab.path()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .map_or_else(|| tab.title.clone(), str::to_string)
}

fn tab_parent_prefix(path: &Path, root: &Path) -> Option<String> {
    let display = path.strip_prefix(root).unwrap_or(path);
    let parent = display.parent()?;
    let prefix = parent.to_string_lossy();
    (!prefix.is_empty()).then(|| format!("{prefix}/"))
}

/// How long a save must run before its spinner appears. This is the save-specific
/// reveal policy — deliberately slower than the shared `LOADING_REVEAL_DELAY`,
/// since most saves finish imperceptibly — and it lives here rather than in the
/// [`Spinner`] widget, which owns only the frame cycle.
const SPINNER_DELAY: std::time::Duration = std::time::Duration::from_secs(1);

/// The scale at which document (PDF) pages are rasterized. Larger than a typical
/// pane so the Kitty protocol downscales (sharp) rather than upscales into the
/// reserved cell box; 2.0 ≈ 144 DPI for a native 72-DPI page.
#[cfg(feature = "pdf")]
const DOC_RENDER_SCALE: f32 = 2.0;

/// The 1-cell tab status mark: a spinner while a slow save writes, `●` for unsaved
/// changes, else blank. The slot is always one cell so the layout never shifts.
fn save_mark(tab: &Tab, icon_style: karet_filetype::IconStyle) -> char {
    if let Some(since) = tab.saving_since {
        let elapsed = since.elapsed();
        if elapsed >= SPINNER_DELAY {
            return Spinner::new(icon_style).frame(elapsed);
        }
    }
    if tab.dirty { '\u{25cf}' } else { ' ' }
}

/// Draw one pane's breadcrumb — the active tab's path components, then the
/// symbols enclosing its caret, joined by `›` — via the shared widget,
/// reserving the row's right edge for the LSP badge.
///
/// The badge is painted here rather than inside `karet_widgets::breadcrumbs`
/// because the widget crate must not learn what a language-server state is; it
/// keeps its neutral API and simply gets a narrower `Rect`. The symbol chain is
/// resolved here for the same reason: the widget takes plain labels.
///
/// Returns the segment hits and, when a badge was painted, the columns it
/// occupies.
fn draw_pane_breadcrumb(
    f: &mut Frame,
    tab: Option<&Tab>,
    ctx: &PaneCtx,
    area: Rect,
) -> (Vec<crate::app::BreadcrumbHit>, Option<(u16, u16)>) {
    let (theme, icon_style) = (ctx.theme, ctx.icon_style);
    let Some(path) = tab.and_then(Tab::path) else {
        return (Vec::new(), None);
    };
    let symbols = tab
        .map(|tab| symbol_chain(tab, ctx.symbols))
        .unwrap_or_default();
    // The path yields the badge's columns, not the other way round: a breadcrumb
    // too narrow to hold both keeps the path, because a truncated path is still
    // readable while a half-painted badge is not.
    let (crumbs, badge_hit) = match ctx.lsp_badge {
        Some(badge) => {
            let text = lsp_badge::compact(badge, icon_style);
            let width = cell_width(&text);
            if width < area.width {
                let x = area.right().saturating_sub(width);
                f.buffer_mut().set_string(
                    x,
                    area.y,
                    &text,
                    theme
                        .style(lsp_badge::role(badge.state))
                        .bg(theme.role(ThemeRole::Background).to_ratatui())
                        .add_modifier(Modifier::BOLD),
                );
                (
                    Rect {
                        width: area.width.saturating_sub(width),
                        ..area
                    },
                    Some((x, area.right())),
                )
            } else {
                (area, None)
            }
        },
        None => (area, None),
    };
    let hits = karet_widgets::breadcrumbs::Breadcrumbs {
        path,
        root: ctx.root,
        is_symlink: tab.is_some_and(|tab| tab.is_symlink),
        icon_style,
        symbols: &symbols,
    }
    .draw(f, theme, crumbs);
    (hits, badge_hit)
}

/// The names of the symbols enclosing `tab`'s caret, outermost first, from its
/// document's cached symbols. The cache may trail the buffer by an edit; the
/// chain then follows the last answer until the fresh one lands. Empty for a tab
/// with no backend document or no symbols yet.
fn symbol_chain(tab: &Tab, symbols: &HashMap<DocumentId, Vec<karet_core::Symbol>>) -> Vec<String> {
    let TabKind::Code { doc: Some(doc), .. } = &tab.kind else {
        return Vec::new();
    };
    let Some(symbols) = symbols.get(doc) else {
        return Vec::new();
    };
    let path = crate::outline::enclosing_path(symbols, tab.editor.cursor());
    crate::outline::resolve_path(symbols, &path)
        .into_iter()
        .map(|symbol| symbol.name.clone())
        .collect()
}
