//! The TSV table preview: toggled like the Markdown one, drawn from the buffer, and
//! scrolled together with its source.

use super::support::*;
use crate::app::hit::ScrollSurface;
use crate::app::*;
use crate::tab::TablePreviewState;

const SIZE: (u16, u16) = (120, 20);

fn tsv_app(source: &str) -> App {
    let mut app = app();
    app.sidebar_visible = false;
    app.push_tab(text_tab("parts.tsv", source));
    app
}

/// A header and `rows` data rows, the last column wide enough to overflow a split.
fn numbered(rows: usize) -> String {
    let rows: String = (1..=rows)
        .map(|n| format!("r{n}\tv{n}\t{}|\n", "x".repeat(150)))
        .collect();
    format!("id\tvalue\tnotes\n{rows}")
}

/// Draw a frame and return the preview's rows, trailing blanks trimmed.
fn table_rows(app: &mut App) -> Vec<String> {
    let buffer = frame(app, SIZE.0, SIZE.1);
    let rect = app.last_frame.markdown_preview_rect();
    rect.rows()
        .map(|row| {
            let text: String = row.positions().map(|at| buffer[at].symbol()).collect();
            text.trim_end().to_owned()
        })
        .collect()
}

fn preview(app: &App) -> Option<&TablePreviewState> {
    app.tabs[app.active].table_preview.as_ref()
}

fn full_pane(app: &App) -> Option<bool> {
    preview(app).map(|preview| preview.full_pane)
}

/// The table's first data row, its leftmost column, and the source's first line.
fn scrolled(app: &App) -> (usize, usize, u32) {
    let view = preview(app).map(|preview| preview.view).unwrap_or_default();
    let source = app.tabs[app.active].editor.scroll_line();
    (view.row(), view.column(), source)
}

/// Turn the wheel once over the middle of the preview.
fn wheel(app: &mut App, kind: MouseEventKind, modifiers: KeyModifiers) {
    let rect = app.last_frame.markdown_preview_rect();
    app.handle_mouse(MouseEvent {
        kind,
        column: rect.x + rect.width / 2,
        row: rect.y + rect.height / 2,
        modifiers,
    });
}

#[test]
fn the_preview_commands_toggle_a_table() {
    let mut app = tsv_app("a\tb\n1\t2\n");
    assert_eq!(full_pane(&app), None, "a TSV file opens as text");
    assert_eq!(app.active_editor_tab(), EditorTab::Plain);

    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(full_pane(&app), Some(false));
    assert_eq!(app.keyboard.focus(), Focus::Editor);
    assert_eq!(app.active_editor_tab(), EditorTab::Plain);

    app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(full_pane(&app), Some(true));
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
fn a_csv_file_takes_no_preview_and_an_upper_case_extension_does() {
    let mut app = app();
    app.push_tab(text_tab("parts.csv", "a\tb\n"));
    app.dispatch(Command::MarkdownPreviewSide);
    app.dispatch(Command::MarkdownPreviewFullPane);
    assert!(preview(&app).is_none());
    assert!(last_message(&app).is_some_and(|message| message.starts_with("preview: ")));

    app.push_tab(text_tab("PARTS.TSV", "a\tb\n"));
    app.dispatch(Command::MarkdownPreviewSide);
    assert!(preview(&app).is_some());
}

#[test]
fn a_tsv_tab_offers_both_preview_buttons_and_they_work() {
    let mut app = tsv_app("a\tb\n");
    let _ = table_rows(&mut app);
    let pane = &app.last_frame.panes[0];
    let commands: Vec<Command> = pane.action_hits.iter().map(|hit| hit.2).collect();
    assert_eq!(
        commands,
        [
            Command::MarkdownPreviewSide,
            Command::MarkdownPreviewFullPane
        ]
    );
    let (column, row) = (pane.action_hits[1].0 + 1, pane.tabstrip_rect.y);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(full_pane(&app), Some(true));
}

#[test]
fn the_table_is_drawn_beside_its_source_each_row_level_with_its_line() {
    let mut app = tsv_app("id\tname\n1\tbolt\n200\tnut\n");
    app.dispatch(Command::MarkdownPreviewSide);
    let rows = table_rows(&mut app);
    assert_eq!(rows[..4], ["id  │ name", "1   │ bolt", "200 │ nut", ""]);

    let (source, table) = (
        app.last_frame.editor_rect(),
        app.last_frame.markdown_preview_rect(),
    );
    assert!(source.right() < table.x);
    let screen = screen(&mut app, SIZE.0, SIZE.1);
    let line: String = screen[usize::from(table.y) + 2]
        .chars()
        .take(source.right().into())
        .collect();
    assert!(line.contains("200"), "{line:?} is not the row's own line");
}

#[test]
fn an_edit_is_drawn_on_the_next_frame() {
    let mut app = tsv_app("id\n1\n");
    app.backend = Some(Arc::new(RecordingBackend::new()));
    let idx = app.active;
    if let TabKind::Code { doc, .. } = &mut app.tabs[idx].kind {
        *doc = Some(DocumentId(9));
    }
    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(table_rows(&mut app)[..2], ["id", "1"]);
    send_key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert_eq!(table_rows(&mut app)[..2], ["xid", "1"]);
}

#[test]
fn a_full_pane_table_hides_the_source_and_takes_its_keys() {
    let source = numbered(60);
    let mut app = tsv_app(&source);
    app.dispatch(Command::MarkdownPreviewFullPane);
    let rows = table_rows(&mut app);
    assert!(rows[0].starts_with("id  │ value │ notes"), "{}", rows[0]);
    assert_eq!(app.last_frame.editor_rect().area(), 0);
    assert_eq!(app.active_editor_tab(), EditorTab::Pager);

    send_key(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(
        code_tab_text(&app),
        source,
        "the hidden source is untouched"
    );
    let rows = table_rows(&mut app);
    assert!(rows[0].starts_with("id "), "the header stays");
    assert!(rows[1].starts_with("r3 "), "{}", rows[1]);
    assert_eq!(scrolled(&app), (2, 0, 2));

    send_key(&mut app, KeyCode::End, KeyModifiers::NONE);
    let rows = table_rows(&mut app);
    let last = app.last_frame.markdown_preview_rect().height - 2;
    assert!(rows[usize::from(last)].starts_with("r60 "), "{rows:?}");
    let (end, ..) = scrolled(&app);
    send_key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(
        scrolled(&app).0,
        end - 1,
        "no offset is banked past the end"
    );

    // Back in the split, both are where the table was left.
    app.dispatch(Command::MarkdownPreviewFullPane);
    let _ = table_rows(&mut app);
    assert_eq!(scrolled(&app), (end - 1, 0, end as u32 - 1));
    app.dispatch(Command::MarkdownPreviewFullPane);
    send_key(&mut app, KeyCode::Home, KeyModifiers::NONE);
    assert_eq!(scrolled(&app), (0, 0, 0));
}

#[test]
fn the_wheel_scrolls_the_table_with_its_source_and_pans_it_alone() {
    let mut app = tsv_app(&numbered(60));
    app.dispatch(Command::MarkdownPreviewSide);
    let _ = table_rows(&mut app);

    wheel(&mut app, MouseEventKind::ScrollDown, KeyModifiers::NONE);
    wheel(&mut app, MouseEventKind::ScrollDown, KeyModifiers::NONE);
    assert!(table_rows(&mut app)[1].starts_with("r7 "));
    assert_eq!(scrolled(&app), (6, 0, 6));

    wheel(&mut app, MouseEventKind::ScrollRight, KeyModifiers::NONE);
    wheel(&mut app, MouseEventKind::ScrollDown, KeyModifiers::SHIFT);
    wheel(&mut app, MouseEventKind::ScrollLeft, KeyModifiers::NONE);
    let rows = table_rows(&mut app);
    assert!(rows[0].starts_with(" │ value │ notes"), "{}", rows[0]);
    assert_eq!(scrolled(&app), (6, 3, 6));
    assert_eq!(app.tabs[app.active].editor.scroll_col(), 0);

    // Scrolling the source takes the table along.
    app.tabs[app.active].editor.scroll_to_line(20);
    assert!(table_rows(&mut app)[0].starts_with(" │ value"));
    assert_eq!(scrolled(&app), (20, 3, 20));
}

/// Draw a frame, check that every table row below the header shows the record of the
/// source line beside it, and return those records.
fn level_records(app: &mut App) -> Vec<String> {
    let table = table_rows(app);
    let buffer = frame(app, SIZE.0, SIZE.1);
    let source = app.last_frame.editor_rect();
    let mut records = Vec::new();
    for (y, row) in (source.y..source.bottom()).zip(&table).skip(1) {
        let line: String = (source.x..source.right())
            .map(|x| buffer[(x, y)].symbol())
            .collect();
        // Neither a line number nor a scrollbar starts with the letter a record does.
        let beside = line.split_whitespace().find(|word| word.starts_with('r'));
        let record = row.split_whitespace().find(|word| word.starts_with('r'));
        assert_eq!(record, beside, "{row:?} is beside {line:?}");
        records.extend(record.map(str::to_owned));
    }
    records
}

#[test]
fn the_table_stays_level_with_its_source_to_the_end_and_past_it() {
    let mut app = tsv_app(&numbered(60));
    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(level_records(&mut app)[0], "r1");

    send_key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    let page = level_records(&mut app);
    assert!(page.len() > 10, "{page:?}");
    assert_eq!(page.last().map(String::as_str), Some("r60"));

    // On past the end, with the wheel over the source and then over the table.
    let source = app.last_frame.editor_rect();
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: source.x + source.width / 2,
        row: source.y + 1,
        modifiers: KeyModifiers::NONE,
    });
    let past = level_records(&mut app);
    assert!(past.len() < page.len(), "{past:?}");
    wheel(&mut app, MouseEventKind::ScrollDown, KeyModifiers::NONE);
    assert!(level_records(&mut app).len() < past.len());
    for _ in 0..20 {
        wheel(&mut app, MouseEventKind::ScrollDown, KeyModifiers::NONE);
    }
    assert!(level_records(&mut app).is_empty());
    assert_eq!(scrolled(&app), (60, 0, 60));

    // A table that fills the pane shows its last page instead.
    app.dispatch(Command::MarkdownPreviewFullPane);
    let rows = table_rows(&mut app);
    assert!(rows[1].starts_with('r'), "{rows:?}");
    assert!(rows[rows.len() - 2].starts_with("r60 "), "{rows:?}");
}

#[test]
fn the_table_has_its_own_scrollbars() {
    let mut app = tsv_app(&numbered(60));
    app.dispatch(Command::MarkdownPreviewSide);
    let _ = table_rows(&mut app);
    for (surface, want) in [
        (ScrollSurface::EditorPreview, (1, 0, 1)),
        (ScrollSurface::EditorPreviewColumns, (1, 1, 1)),
    ] {
        let hit = app.last_frame.scroll.of(surface).expect("a bar to scroll");
        let track = hit.track.rect();
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: track.x,
            row: track.y,
            modifiers: KeyModifiers::NONE,
        });
        let _ = table_rows(&mut app);
        assert_eq!(scrolled(&app), want);
    }
    // The last column's end is reachable, and nothing scrolls past it.
    let hit = app
        .last_frame
        .scroll
        .of(ScrollSurface::EditorPreviewColumns)
        .expect("a bar to scroll");
    let extent = hit.track.extent();
    app.scroll_surface_to(ScrollSurface::EditorPreviewColumns, usize::MAX, 0);
    assert!(table_rows(&mut app)[1].contains("x|"));
    assert_eq!(scrolled(&app).1, extent.max_position());
}

#[test]
fn a_background_panes_table_scrolls_from_its_own_bar() {
    let mut app = tsv_app(&numbered(60));
    app.dispatch(Command::MarkdownPreviewFullPane);
    app.split_focused(SplitDir::Right);
    let _ = frame(&mut app, SIZE.0, SIZE.1);
    let hit = app
        .last_frame
        .scroll
        .of(ScrollSurface::EditorPreviewColumns)
        .expect("a bar to scroll");
    let track = hit.track.rect();
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: track.x,
        row: track.y,
        modifiers: KeyModifiers::NONE,
    });
    let column = app
        .stored
        .values()
        .flat_map(|pane| pane.tabs.iter())
        .find_map(|tab| tab.table_preview.as_ref())
        .map(|preview| preview.view.column());
    assert_eq!(column, Some(1));
}

/// Give the waiting active tab its text, at the version its placeholder already had.
fn finish_loading(app: &mut App, source: &str) {
    let tab = &mut app.tabs[app.active];
    if let TabKind::Code { buffer, text, .. } = &mut tab.kind {
        let loaded = TextBuffer::from_text(source);
        assert_eq!(loaded.version(), buffer.version());
        *text = loaded.text_snapshot();
        *buffer = Arc::new(loaded);
    }
    tab.fill_caret = None;
}

#[test]
fn a_tab_still_waiting_for_its_text_says_so_and_then_shows_it() {
    let mut app = tsv_app("");
    let idx = app.active;
    app.tabs[idx].fill_caret = Some(LineCol::new(0, 0));
    app.dispatch(Command::MarkdownPreviewFullPane);
    assert!(table_rows(&mut app).iter().all(String::is_empty));
    app.tabs[idx].fill_since = Some(Pending::revealed());
    assert_eq!(table_rows(&mut app)[0], "Loading file…");
    app.tabs[idx].fill_error = Some("no such file".to_owned());
    assert_eq!(table_rows(&mut app)[0], "no such file");

    finish_loading(&mut app, "id\n1\n");
    assert_eq!(table_rows(&mut app)[..2], ["id", "1"]);
}

#[test]
fn a_side_table_opened_while_its_text_loads_shows_it_once_it_arrives() {
    let mut app = tsv_app("");
    let idx = app.active;
    app.tabs[idx].fill_caret = Some(LineCol::new(0, 0));
    app.dispatch(Command::MarkdownPreviewSide);
    assert!(table_rows(&mut app).iter().all(String::is_empty));

    finish_loading(&mut app, "id\n1\n");
    assert_eq!(table_rows(&mut app)[..2], ["id", "1"]);
}

#[test]
fn a_merge_conflict_outranks_the_full_pane_table() {
    let mut app = tsv_app("a\tb\n");
    app.dispatch(Command::MarkdownPreviewFullPane);
    let idx = app.active;
    app.tabs[idx].merge_conflict = Some(crate::tab::MergeConflictState::loading());
    assert_eq!(app.active_editor_tab(), EditorTab::Plain);
    let screen = screen(&mut app, SIZE.0, SIZE.1).concat();
    assert!(screen.contains("MERGED"));
}

#[test]
fn a_file_that_is_no_longer_tsv_text_closes_its_table() {
    let mut app = tsv_app("a\tb\n");
    app.dispatch(Command::MarkdownPreviewSide);
    let idx = app.active;
    app.tabs[idx].retarget(Path::new("moved.tsv"));
    assert!(app.tabs[idx].previewing());
    app.tabs[idx].retarget(Path::new("moved.csv"));
    assert!(!app.tabs[idx].previewing());

    app.tabs[idx].retarget(Path::new("parts.tsv"));
    app.dispatch(Command::MarkdownPreviewFullPane);
    app.on_backend_event(
        None,
        SessionEvent::NotUtf8 {
            path: "parts.tsv".into(),
        },
    );
    assert!(matches!(app.tabs[idx].kind, TabKind::Hex { .. }));
    assert!(preview(&app).is_none());
}
