//! The SVG preview: toggled like the Markdown one, drawn off the UI thread from the
//! buffer, and kept up while the source is redrawn or briefly invalid.

use ratatui::style::Color;

use super::support::*;
use crate::app::*;
use crate::tab::SvgPreviewState;

const RED: Color = Color::Rgb(255, 0, 0);
const BLUE: Color = Color::Rgb(0, 0, 255);
const SIZE: (u16, u16) = (100, 30);

/// A square document filled with `color`.
fn square(color: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="{color}"/></svg>"#
    )
}

fn svg_app(source: &str) -> App {
    let mut app = app();
    app.push_tab(text_tab("icon.svg", source));
    app
}

/// Draw a frame, which takes any finished picture and starts any due draw.
fn step(app: &mut App) -> ratatui::buffer::Buffer {
    frame(app, SIZE.0, SIZE.1)
}

/// [`step`] until the picture is up to date, and the frame showing it.
fn settled(app: &mut App) -> ratatui::buffer::Buffer {
    let _ = step(app);
    app.settle_svg_rasters();
    step(app)
}

/// How many cells of the preview are a halfblock of `color` alone.
fn cells_of(app: &App, buffer: &ratatui::buffer::Buffer, color: Color) -> usize {
    let rect = app.last_frame.markdown_preview_rect();
    rect.positions()
        .filter(|&at| {
            buffer[at].symbol() == "▀" && buffer[at].fg == color && buffer[at].bg == color
        })
        .count()
}

fn text_of(buffer: &ratatui::buffer::Buffer) -> String {
    buffer.content().iter().map(|cell| cell.symbol()).collect()
}

fn replace_source(app: &mut App, source: &str) {
    let idx = app.active;
    let TabKind::Code { buffer, text, .. } = &mut app.tabs[idx].kind else {
        panic!("not a code tab");
    };
    let end = buffer.clamp(karet_core::LineCol::new(u32::MAX, u32::MAX));
    let change = karet_core::Change::new(
        buffer.version(),
        vec![karet_core::TextEdit {
            range: karet_core::Range {
                start: karet_core::LineCol::new(0, 0),
                end,
            },
            new_text: source.to_owned(),
        }],
    );
    Arc::make_mut(buffer)
        .apply_simple(&change)
        .expect("a whole-buffer edit applies");
    *text = source.into();
}

fn preview(app: &App) -> Option<&SvgPreviewState> {
    app.tabs[app.active].svg_preview.as_ref()
}

#[test]
fn the_markdown_preview_commands_toggle_an_svg_preview() {
    let mut app = svg_app(&square("#f00"));
    let full_pane = |app: &App| preview(app).map(|preview| preview.full_pane);

    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(full_pane(&app), Some(false));
    assert_eq!(app.keyboard.focus(), Focus::Editor);
    assert_eq!(app.active_editor_tab(), EditorTab::Plain);
    assert_eq!((app.tabs.len(), app.layout.pane_count()), (1, 1));

    app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(full_pane(&app), Some(true));
    // The source is hidden, so typing must not reach it.
    assert_eq!(app.active_editor_tab(), EditorTab::Pager);

    app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(full_pane(&app), Some(false));
    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(full_pane(&app), None);
    app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(full_pane(&app), Some(true), "opens straight into the pane");
    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(full_pane(&app), None, "the eye closes either layout");
    assert!(last_message(&app).is_none());
}

#[test]
fn only_an_svg_or_markdown_tab_takes_a_preview() {
    let mut app = app();
    app.push_tab(text_tab("page.xml", &square("#f00")));
    app.dispatch(Command::MarkdownPreviewSide);
    app.dispatch(Command::MarkdownPreviewFullPane);
    assert!(preview(&app).is_none());
    assert_eq!(
        last_message(&app).as_deref(),
        Some("preview: not a Markdown, SVG or TSV file")
    );
}

#[test]
fn an_svg_tab_offers_both_preview_buttons_and_they_work() {
    let mut app = svg_app(&square("#f00"));
    let _ = step(&mut app);
    let pane = &app.last_frame.panes[0];
    let commands: Vec<Command> = pane.action_hits.iter().map(|hit| hit.2).collect();
    assert_eq!(
        commands,
        [
            Command::MarkdownPreviewSide,
            Command::MarkdownPreviewFullPane
        ]
    );
    let (column, row) = (pane.action_hits[0].0 + 1, pane.tabstrip_rect.y);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
    assert!(preview(&app).is_some_and(|preview| !preview.full_pane));
}

#[test]
fn the_picture_is_drawn_beside_the_source_in_its_own_proportions() {
    let mut app = svg_app(&square("#f00"));
    app.dispatch(Command::MarkdownPreviewSide);
    let buffer = step(&mut app);
    assert_eq!(cells_of(&app, &buffer, RED), 0, "drawn off the UI thread");
    assert!(
        !text_of(&buffer).contains("Rendering"),
        "nothing flashes before the reveal delay"
    );

    let buffer = settled(&mut app);
    let rect = app.last_frame.markdown_preview_rect();
    assert!(app.last_frame.editor_rect().right() <= rect.x);
    assert!(text_of(&buffer).contains("<svg"), "the source stays");
    // A square: as wide as the inset pane, and half as many rows as columns.
    let (width, height) = (rect.width - 4, rect.height - 2);
    let cells = preview(&app).and_then(|preview| Some(preview.shown.as_ref()?.cells));
    assert_eq!(cells, Some((width, width.div_ceil(2))));
    let picture = Rect::new(
        rect.x + 2,
        rect.y + 1 + (height - width.div_ceil(2)) / 2,
        width,
        width.div_ceil(2),
    );
    for at in rect.positions() {
        // Its outermost rows may share a cell with the page behind it.
        let inside = picture
            .inner(ratatui::layout::Margin::new(0, 1))
            .contains(at);
        assert!(
            !inside || (buffer[at].fg, buffer[at].bg) == (RED, RED),
            "{at:?}"
        );
        assert_eq!(buffer[at].symbol() == "▀", picture.contains(at), "{at:?}");
    }
}

#[test]
fn a_full_pane_picture_hides_the_source_and_redraws_to_its_new_size() {
    let mut app = svg_app(&square("#f00"));
    app.dispatch(Command::MarkdownPreviewSide);
    let _ = settled(&mut app);
    let beside = preview(&app).and_then(|preview| Some(preview.shown.as_ref()?.cells));

    app.dispatch(Command::MarkdownPreviewFullPane);
    let buffer = settled(&mut app);
    assert_eq!(app.last_frame.editor_rect().area(), 0);
    assert!(!text_of(&buffer).contains("<svg"));
    assert!(cells_of(&app, &buffer, RED) > 0);
    let full = preview(&app).and_then(|preview| Some(preview.shown.as_ref()?.cells));
    assert!(full > beside, "{full:?} is not larger than {beside:?}");
}

#[test]
fn an_edit_redraws_and_the_old_picture_stays_until_then() {
    let mut app = svg_app(&square("#f00"));
    app.dispatch(Command::MarkdownPreviewSide);
    let before = settled(&mut app);
    let cells = cells_of(&app, &before, RED);

    replace_source(&mut app, &square("#00f"));
    let buffer = step(&mut app);
    assert_eq!(cells_of(&app, &buffer, RED), cells, "no blank in between");
    app.settle_svg_rasters();
    let buffer = step(&mut app);
    assert_eq!(cells_of(&app, &buffer, BLUE), cells);
    assert_eq!(cells_of(&app, &buffer, RED), 0);
    // Up to date: nothing is drawn again, frame after frame.
    let _ = step(&mut app);
    assert!(preview(&app).is_some_and(|preview| preview.job.is_none()));
}

#[test]
fn text_edited_while_a_draw_runs_is_drawn_after_it() {
    let mut app = svg_app(&square("#f00"));
    app.dispatch(Command::MarkdownPreviewSide);
    let _ = step(&mut app);
    replace_source(&mut app, &square("#00f"));
    app.settle_svg_rasters();
    let buffer = step(&mut app);
    assert!(cells_of(&app, &buffer, RED) > 0, "the first draw shows");
    app.settle_svg_rasters();
    let buffer = step(&mut app);
    assert!(cells_of(&app, &buffer, BLUE) > 0, "then the newest text");
}

#[test]
fn invalid_source_keeps_the_last_picture_and_says_what_is_wrong() {
    let mut app = svg_app("<svg");
    app.dispatch(Command::MarkdownPreviewSide);
    let buffer = settled(&mut app);
    assert!(text_of(&buffer).contains("Cannot preview this SVG"));

    replace_source(&mut app, &square("#f00"));
    let good = settled(&mut app);
    let cells = cells_of(&app, &good, RED);
    assert!(cells > 0);
    assert!(!text_of(&good).contains("Cannot preview"));

    replace_source(&mut app, "<svg");
    let buffer = settled(&mut app);
    assert_eq!(cells_of(&app, &buffer, RED), cells);
    assert!(text_of(&buffer).contains("parsing failed"));
    assert!(preview(&app).is_some_and(|preview| preview.job.is_none()));
}

#[test]
fn a_running_draw_wakes_the_loop_and_a_slow_one_says_so() {
    let mut app = svg_app(&square("#f00"));
    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(app.svg_raster_wake(), None);
    let _ = step(&mut app);
    assert!(app.svg_raster_wake().is_some());
    assert!(
        app.next_wake() <= app.svg_raster_wake(),
        "the loop looks in on it"
    );

    // Held up in the worker, for as long as it takes to say so.
    let idx = app.active;
    let (hold, result) = std::sync::mpsc::channel();
    if let Some(job) = app.tabs[idx]
        .svg_preview
        .as_mut()
        .and_then(|preview| preview.job.as_mut())
    {
        job.result = result;
        job.since = crate::pending::Pending::revealed();
    }
    assert!(text_of(&step(&mut app)).contains("Rendering SVG…"));

    // And a worker that dies is reported, not waited on.
    drop(hold);
    assert!(text_of(&step(&mut app)).contains("the renderer failed"));
    assert_eq!(app.svg_raster_wake(), None);
}

#[test]
fn a_document_nested_to_the_parsers_limit_does_not_overflow_the_worker() {
    let nested = |depth: usize| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">{}<rect width="8" height="8" fill="red"/>{}</svg>"#,
            r#"<g opacity="0.999">"#.repeat(depth),
            "</g>".repeat(depth)
        )
    };
    let mut app = svg_app(&nested(1000));
    app.dispatch(Command::MarkdownPreviewSide);
    let _ = settled(&mut app);
    assert!(preview(&app).is_some_and(|preview| preview.shown.is_some()));

    replace_source(&mut app, &nested(100_000));
    let _ = settled(&mut app);
    assert!(preview(&app).is_some_and(|preview| preview.error.is_some()));
}

#[test]
fn a_kitty_terminal_is_sent_each_picture_once_and_told_to_drop_the_old() {
    let mut app = svg_app(&square("#f00"));
    app.caps.graphics = karet_fileview::image::GraphicsProtocol::Kitty;
    app.caps.placeholders = true;
    app.caps.cell_px = (10, 20);
    app.dispatch(Command::MarkdownPreviewSide);
    let buffer = settled(&mut app);
    let rect = app.last_frame.markdown_preview_rect();
    let placeholders = rect
        .positions()
        .filter(|&at| {
            buffer[at]
                .symbol()
                .starts_with(crate::preview_images::kitty::PLACEHOLDER)
        })
        .count();
    let cells = preview(&app).and_then(|preview| Some(preview.shown.as_ref()?.cells));
    let Some((columns, rows)) = cells else {
        panic!("nothing was drawn");
    };
    assert_eq!(placeholders, usize::from(columns) * usize::from(rows));

    let first = 0x0080_0000;
    let output = app.svg_raster_output();
    // Drawn at the pixels of the cells it covers, then placed over them.
    let (width, height) = (u32::from(columns) * 10, u32::from(rows) * 20);
    assert!(output.contains(&format!("a=t,i={first},f=32,s={width},v={height}")));
    assert!(output.ends_with(&karet_fileview::image::kitty_place(first, 1, columns, rows)));
    assert_eq!(app.svg_raster_output(), "", "sent once");

    let delete = karet_fileview::image::kitty_delete_image;
    replace_source(&mut app, &square("#00f"));
    let _ = settled(&mut app);
    let output = app.svg_raster_output();
    assert!(output.contains(&format!("a=t,i={}", first + 1)));
    assert!(output.ends_with(&delete(first)));
    assert_eq!(app.svg_rasters.teardown(), delete(first + 1));

    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(app.svg_raster_output(), delete(first + 1), "closed");
    assert_eq!(app.svg_rasters.teardown(), "");
}

#[test]
fn a_tab_still_waiting_for_its_text_draws_nothing() {
    let mut app = svg_app("");
    let idx = app.active;
    app.tabs[idx].fill_caret = Some(karet_core::LineCol::new(0, 0));
    app.dispatch(Command::MarkdownPreviewFullPane);
    let buffer = step(&mut app);
    assert!(preview(&app).is_some_and(|preview| preview.job.is_none()));
    assert!(!text_of(&buffer).contains("Cannot preview"));

    app.tabs[idx].fill_error = Some("no such file".to_owned());
    assert!(text_of(&step(&mut app)).contains("no such file"));
}

#[test]
fn a_merge_conflict_outranks_the_full_pane_picture() {
    let mut app = svg_app(&square("#f00"));
    app.dispatch(Command::MarkdownPreviewFullPane);
    let idx = app.active;
    app.tabs[idx].merge_conflict = Some(crate::tab::MergeConflictState::loading());
    assert_eq!(app.active_editor_tab(), EditorTab::Plain);
    assert!(text_of(&step(&mut app)).contains("MERGED"));
}

#[test]
fn a_file_renamed_to_another_type_closes_its_preview() {
    for (from, to) in [("a.svg", "a.txt"), ("a.md", "a.txt"), ("a.svg", "a.md")] {
        let mut app = app();
        app.push_tab(text_tab(from, "text"));
        app.dispatch(Command::MarkdownPreviewSide);
        let idx = app.active;
        assert!(app.tabs[idx].previewing(), "{from}");
        app.tabs[idx].retarget(std::path::Path::new(from));
        assert!(app.tabs[idx].previewing(), "{from} is still what it was");
        app.tabs[idx].retarget(std::path::Path::new(to));
        assert!(!app.tabs[idx].previewing(), "{from} → {to}");
    }
}

#[test]
fn an_svg_that_is_not_utf8_drops_its_preview_with_its_editor() {
    let mut app = svg_app("");
    app.dispatch(Command::MarkdownPreviewFullPane);
    app.on_backend_event(
        None,
        SessionEvent::NotUtf8 {
            path: "icon.svg".into(),
        },
    );
    assert!(matches!(app.tabs[app.active].kind, TabKind::Hex { .. }));
    assert!(preview(&app).is_none());
}
