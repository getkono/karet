use super::support::*;
use crate::app::*;

#[test]
fn tab_navigation_wraps_and_jumps() {
    let mut app = app();
    app.push_tab(code_tab("a.rs"));
    app.push_tab(code_tab("b.rs"));
    app.push_tab(code_tab("c.rs"));
    assert_eq!(app.active, 2);
    app.next_tab();
    assert_eq!(app.active, 0, "next wraps to the first tab");
    app.prev_tab();
    assert_eq!(app.active, 2, "prev wraps to the last tab");
    app.go_to_tab(1);
    assert_eq!(app.active, 0);
    app.go_to_tab(9);
    assert_eq!(app.active, 2, "9 selects the last tab");
}

#[test]
fn move_active_tab_reorders_and_clamps() {
    let mut app = app();
    app.push_tab(code_tab("a.rs"));
    app.push_tab(code_tab("b.rs"));
    app.active = 0;
    app.move_active_tab(1);
    assert_eq!(app.tabs[1].title, "a.rs");
    assert_eq!(app.active, 1);
    app.move_active_tab(1); // already last: clamped, no change
    assert_eq!(app.active, 1);
}
#[test]
fn wrap_mode_uses_file_defaults_and_global_overrides() {
    let markdown = text_tab("notes.md", "a long prose line");
    let rust = text_tab("main.rs", "fn main() {}");
    assert!(markdown.word_wrap(None));
    assert!(!rust.word_wrap(None));
    assert!(!markdown.word_wrap(Some(false)));
    assert!(rust.word_wrap(Some(true)));
}

#[test]
fn word_wrap_resolves_against_the_tab_language() {
    let settings = Settings {
        editor: serde_json::from_str(
            r#"{
                    "wordWrap": false,
                    "[rust]": { "wordWrap": true }
                }"#,
        )
        .unwrap_or_default(),
        ..Settings::default()
    };
    let rust = text_tab("main.rs", "fn main() {}");
    let resolved = settings
        .editor
        .for_language(rust.config_file_type())
        .word_wrap();
    assert!(rust.word_wrap(resolved));

    let mut python = text_tab("main.py", "print('hi')");
    if let TabKind::Code { file_type, .. } = &mut python.kind {
        *file_type = language_type("Python");
    }
    let resolved = settings
        .editor
        .for_language(python.config_file_type())
        .word_wrap();
    assert!(!python.word_wrap(resolved));
}

#[test]
fn horizontal_mouse_events_scroll_code_and_pager_overflow() {
    let mut app = app();
    app.sidebar_visible = false;
    app.push_tab(text_tab(
        "main.rs",
        "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz\nsecond\nthird\nfourth",
    ));
    let _ = screen(&mut app, 24, 8);
    let column = app.last_frame.editor_rect().x.saturating_add(5);
    let row = app.last_frame.editor_rect().y;
    let mouse = |kind, modifiers| MouseEvent {
        kind,
        column,
        row,
        modifiers,
    };

    app.handle_mouse(mouse(MouseEventKind::ScrollRight, KeyModifiers::NONE));
    assert_eq!(app.tabs[app.active].editor.scroll_col(), 3);
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, KeyModifiers::SHIFT));
    assert_eq!(app.tabs[app.active].editor.scroll_col(), 0);
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, KeyModifiers::SHIFT));
    assert_eq!(app.tabs[app.active].editor.scroll_col(), 3);
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, KeyModifiers::NONE));
    assert_eq!(app.tabs[app.active].editor.scroll_line(), 3);

    app.tabs[app.active] = text_tab("notes.md", "prose that is much wider than the pane");
    let _ = screen(&mut app, 24, 8);
    app.handle_mouse(mouse(MouseEventKind::ScrollRight, KeyModifiers::NONE));
    assert_eq!(app.tabs[app.active].editor.scroll_col(), 0);

    app.tabs[app.active] = Tab::stash_preview(
        "stash@{0}",
        "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz\nsecond\nthird\nfourth".to_string(),
    );
    let _ = screen(&mut app, 24, 8);
    app.handle_mouse(mouse(MouseEventKind::ScrollRight, KeyModifiers::NONE));
    assert!(matches!(
        app.tabs[app.active].kind,
        TabKind::StashPreview {
            pager: PagerState { column: 3, .. },
            ..
        }
    ));
    app.handle_mouse(mouse(MouseEventKind::ScrollUp, KeyModifiers::SHIFT));
    assert!(matches!(
        app.tabs[app.active].kind,
        TabKind::StashPreview {
            pager: PagerState { column: 0, .. },
            ..
        }
    ));
    app.handle_mouse(mouse(MouseEventKind::ScrollDown, KeyModifiers::NONE));
    assert!(matches!(
        app.tabs[app.active].kind,
        TabKind::StashPreview {
            pager: PagerState { scroll: 3, .. },
            ..
        }
    ));

    app.tabs[app.active] = Tab::new(
        "compare",
        TabKind::Compare {
            base_label: "main".to_string(),
            head_label: "feature".to_string(),
            merge_base: true,
            files: CommitFiles::default(),
            view: CommitViewState::default(),
        },
    );
    app.handle_mouse(mouse(MouseEventKind::ScrollRight, KeyModifiers::NONE));
    assert!(matches!(
        &app.tabs[app.active].kind,
        TabKind::Compare { view, .. } if view.column == 3
    ));

    app.tabs[app.active] = Tab::commit_graph(None, "commits");
    app.handle_mouse(mouse(MouseEventKind::ScrollRight, KeyModifiers::NONE));
    assert!(matches!(
        app.tabs[app.active].kind,
        TabKind::CommitGraph { column: 3, .. }
    ));
}

/// An app with one Markdown code tab, in a pane wide enough to split.
fn markdown_app(text: &str) -> App {
    let mut app = app();
    let mut tab = text_tab("notes.md", text);
    if let TabKind::Code { file_type, .. } = &mut tab.kind {
        *file_type = language_type("Markdown");
    }
    app.push_tab(tab);
    app.last_frame.main_rect = Rect::new(0, 0, 80, 24);
    app
}

#[test]
fn markdown_preview_is_view_local_editor_state() {
    let mut app = markdown_app("# Title\n\nbody\n");
    let source_view = app.tabs[app.active].view;

    app.dispatch(Command::MarkdownPreviewSide);

    assert_eq!(app.layout.pane_count(), 1, "no tile was created");
    assert_eq!(app.tabs.len(), 1, "no preview tab was created");
    assert_eq!(app.tabs[app.active].view, source_view);
    assert!(app.tabs[app.active].markdown_preview.is_some());
    assert_eq!(app.keyboard.focus(), Focus::Editor);
    assert!(matches!(app.tabs[app.active].kind, TabKind::Code { .. }));
}

#[test]
fn markdown_preview_is_a_no_op_on_a_non_markdown_tab() {
    let mut app = app();
    app.push_tab(text_tab("main.rs", "fn main() {}"));
    app.last_frame.main_rect = Rect::new(0, 0, 80, 24);

    app.dispatch(Command::MarkdownPreviewSide);

    assert!(app.tabs[app.active].markdown_preview.is_none());
    assert!(
        last_message(&app).is_some(),
        "the refusal is surfaced, not silent"
    );
}

#[test]
fn re_invoking_markdown_preview_closes_the_view_local_preview() {
    let mut app = markdown_app("# Title\n");
    app.dispatch(Command::MarkdownPreviewSide);
    assert!(app.tabs[app.active].markdown_preview.is_some());

    app.dispatch(Command::MarkdownPreviewSide);

    assert!(app.tabs[app.active].markdown_preview.is_none());
    assert_eq!(app.layout.pane_count(), 1);
}

#[test]
fn markdown_preview_does_not_add_a_document_reference() {
    let mut app = markdown_app("# Title\n");
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(7));
    }
    app.dispatch(Command::MarkdownPreviewSide);

    assert_eq!(app.all_tabs().count(), 1);
    assert_eq!(App::tab_doc(&app.tabs[app.active]), Some(DocumentId(7)));
}

#[test]
fn markdown_preview_keeps_the_editor_keymap_active() {
    let mut app = markdown_app("# Title\n");
    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(app.active_editor_tab(), EditorTab::Plain);
}

/// A source doc whose blocks sit on known lines: headings on 0, 2, 4, 6.
const SYNC_DOC: &str = "# a\n\n# b\n\n# c\n\n# d\n";

fn rendered_preview_app() -> App {
    let mut app = markdown_app(SYNC_DOC);
    app.dispatch(Command::MarkdownPreviewSide);
    let _ = screen(&mut app, 100, 12);
    app
}

fn preview_scroll(app: &App) -> u16 {
    app.tabs[app.active]
        .markdown_preview
        .as_ref()
        .map_or(0, |preview| preview.scroll)
}

#[test]
fn source_scroll_aligns_the_in_editor_preview_on_draw() {
    let mut app = rendered_preview_app();
    app.tabs[app.active].editor.scroll_to_line(4);
    let _ = screen(&mut app, 100, 12);
    assert_eq!(preview_scroll(&app), 4);
    assert_eq!(app.tabs[app.active].editor.scroll_line(), 4);
}

#[test]
fn scrolling_the_in_editor_preview_moves_the_source_to_its_anchor() {
    let mut app = rendered_preview_app();
    app.scroll_markdown_preview(4);
    assert_eq!(preview_scroll(&app), 4);
    assert_eq!(app.tabs[app.active].editor.scroll_line(), 4);
}

#[test]
fn preview_geometry_and_wheel_are_routed_inside_the_editor_view() {
    let mut app = rendered_preview_app();
    assert!(app.last_frame.editor_rect().width > 0);
    assert!(app.last_frame.markdown_preview_rect().width > 0);
    assert!(app.last_frame.editor_rect().right() < app.last_frame.markdown_preview_rect().x);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: app.last_frame.markdown_preview_rect().x,
        row: app.last_frame.markdown_preview_rect().y,
        modifiers: KeyModifiers::NONE,
    });

    assert_eq!(preview_scroll(&app), 3);
    assert_eq!(app.tabs[app.active].editor.scroll_line(), 3);
}

#[test]
fn preview_state_is_not_copied_to_a_split_view() {
    let mut app = rendered_preview_app();
    app.split_focused(SplitDir::Right);
    assert_eq!(app.layout.pane_count(), 2);
    assert!(app.tabs[app.active].markdown_preview.is_none());
    assert!(
        app.stored
            .values()
            .flat_map(|pane| pane.tabs.iter())
            .any(|tab| tab.markdown_preview.is_some())
    );
}

fn full_pane(app: &App) -> Option<bool> {
    app.tabs[app.active]
        .markdown_preview
        .as_ref()
        .map(|preview| preview.full_pane)
}

#[test]
fn full_pane_preview_fills_the_pane_and_gives_the_source_no_rect() {
    let mut app = markdown_app(SYNC_DOC);
    app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(
        full_pane(&app),
        Some(true),
        "opens straight into the full pane"
    );
    assert_eq!(app.keyboard.focus(), Focus::Editor);

    let _ = screen(&mut app, 100, 12);

    let preview = app.last_frame.markdown_preview_rect();
    let editor = app.last_frame.editor_rect();
    assert_eq!(editor.area(), 0, "the hidden source takes no clicks");
    assert_eq!(preview.width, app.last_frame.main_rect.width);
}

#[test]
fn full_pane_toggle_returns_to_the_split_and_the_eye_closes_either_layout() {
    let mut app = rendered_preview_app();
    app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(full_pane(&app), Some(true), "the split widens in place");

    app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(full_pane(&app), Some(false));
    let _ = screen(&mut app, 100, 12);
    assert!(app.last_frame.editor_rect().width > 0);
    assert!(app.last_frame.markdown_preview_rect().width > 0);

    app.dispatch(Command::MarkdownPreviewFullPane);
    app.dispatch(Command::MarkdownPreviewSide);
    assert_eq!(full_pane(&app), None);
}

#[test]
fn full_pane_preview_is_a_no_op_on_a_non_markdown_tab() {
    let mut app = app();
    app.push_tab(text_tab("main.rs", "fn main() {}"));

    app.dispatch(Command::MarkdownPreviewFullPane);

    assert!(app.tabs[app.active].markdown_preview.is_none());
    assert!(last_message(&app).is_some());
}

/// A rig whose one tab is a Markdown document with a backend applying its edits.
fn markdown_rig(marked: &str) -> super::harness::Rig {
    let mut rig = super::harness::Rig::new(marked);
    let idx = rig.app.active;
    if let TabKind::Code { file_type, .. } = &mut rig.app.tabs[idx].kind {
        *file_type = language_type("Markdown");
    }
    rig
}

#[test]
fn full_pane_preview_never_edits_the_hidden_source_by_key_or_paste() {
    use super::harness::Step;
    let mut rig = markdown_rig("a|b");
    rig.app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(rig.app.active_editor_tab(), EditorTab::Pager);
    rig.app.clipboard.set("clip").unwrap_or_default();

    let plain = KeyModifiers::NONE;
    for code in [KeyCode::Char('z'), KeyCode::Enter, KeyCode::Backspace] {
        rig.step(Step::Key(code, plain));
    }
    // The pager's bare letters are for read-only views: `q` must not close a document.
    rig.step(Step::Key(KeyCode::Char('q'), plain));
    rig.step(Step::Key(KeyCode::Char('v'), KeyModifiers::CONTROL));
    rig.step(Step::Cmd(Command::Paste));
    rig.app.handle_paste("pasted".to_owned());
    assert_eq!(rig.app.tabs.len(), 1, "q kept the document open");
    assert_eq!(rig.marked(), "a|b");

    // Back beside the source, the same paste lands, so the rig does apply edits.
    rig.step(Step::Cmd(Command::MarkdownPreviewFullPane));
    rig.app.handle_paste("x".to_owned());
    assert_eq!(rig.marked(), "ax|b");
}

#[test]
fn full_pane_preview_still_saves_the_hidden_source() {
    let mut app = markdown_app(SYNC_DOC);
    let backend = Arc::new(RecordingBackend::new());
    app.backend = Some(backend.clone());
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(9));
    }
    app.keyboard.focus_editor();
    app.dispatch(Command::MarkdownPreviewFullPane);

    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);

    assert_eq!(saved_docs(&backend), vec![DocumentId(9)]);
}

#[test]
fn a_focused_sidebar_keeps_its_plain_letters_beside_a_full_pane_preview() {
    let mut app = markdown_app(SYNC_DOC);
    let backend = Arc::new(RecordingBackend::new());
    app.backend = Some(backend.clone());
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(9));
    }
    app.keyboard.focus_editor();
    app.dispatch(Command::MarkdownPreviewFullPane);
    app.sidebar_panel = SidebarPanel::Explorer;
    app.keyboard.focus_sidebar();

    // Ctrl+S is the Save chord the preview forwards; with the sidebar focused it
    // must not fire through the preview's fallback.
    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    send_key(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);

    assert!(
        app.explorer.is_editing(),
        "the Explorer's `a` (New File) reached the focused sidebar"
    );
    assert!(
        saved_docs(&backend).is_empty(),
        "the unfocused preview saved"
    );
}

#[test]
fn a_full_pane_preview_runs_a_global_sequence_ending_in_a_plain_letter() {
    let mut app = markdown_app(SYNC_DOC);
    app.keyboard.focus_editor();
    app.dispatch(Command::MarkdownPreviewFullPane);
    assert_eq!(full_pane(&app), Some(true));

    // `Ctrl+K V` (Markdown Preview to the Side) ends in a bare `v`, but it is a
    // Global sequence, not one of the pager's single letters.
    send_key(&mut app, KeyCode::Char('k'), KeyModifiers::CONTROL);
    send_key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);

    assert_eq!(full_pane(&app), None, "Ctrl+K V closed the preview");
}

#[test]
fn a_merge_conflict_outranks_the_full_pane_preview_for_keys_and_paste() {
    let mut rig = markdown_rig("a|b");
    rig.app.dispatch(Command::MarkdownPreviewFullPane);
    let idx = rig.app.active;
    rig.app.tabs[idx].merge_conflict = Some(crate::tab::MergeConflictState::loading());

    assert_eq!(rig.app.active_editor_tab(), EditorTab::Plain);
    rig.app.handle_paste("x".to_owned());
    assert_eq!(
        rig.marked(),
        "ax|b",
        "the visible conflict editor takes the paste"
    );
}

#[test]
fn full_pane_preview_scrolls_by_wrapped_row_and_carries_the_source_along() {
    // One source line that wraps to many preview rows, then a heading after it.
    let doc = format!("# a\n\n{}\n\n# b\n", "word ".repeat(200));
    let mut app = markdown_app(&doc);
    app.dispatch(Command::MarkdownPreviewFullPane);
    let _ = screen(&mut app, 100, 12);

    app.dispatch(Command::ScrollDown);
    app.dispatch(Command::ScrollDown);
    app.dispatch(Command::ScrollDown);
    let _ = screen(&mut app, 100, 12);
    // Row 3 sits inside the paragraph, whose only anchor is its first row: beside
    // the source the preview snaps back to that anchor, but full-pane it stays put.
    assert_eq!(preview_scroll(&app), 3);
    assert_eq!(
        app.tabs[app.active].editor.scroll_line(),
        2,
        "the hidden source follows to the paragraph"
    );

    app.dispatch(Command::Bottom);
    let _ = screen(&mut app, 100, 12);
    assert_eq!(app.tabs[app.active].editor.scroll_line(), 4);

    app.dispatch(Command::Top);
    assert_eq!(preview_scroll(&app), 0);
    assert_eq!(app.tabs[app.active].editor.scroll_line(), 0);
}

/// A standalone DOCX-style preview tab over `md`, with a wrapped model (standing
/// in for the first draw) and an initial `scroll`.
#[cfg(feature = "docx")]
fn docx_preview_tab(md: &str, scroll: u16) -> Tab {
    let mut tab = Tab::document_preview(PathBuf::from("report.docx"), md);
    if let TabKind::MarkdownPreview {
        wrapped, scroll: s, ..
    } = &mut tab.kind
    {
        *wrapped = karet_markdown::parse(md).wrap(40);
        *s = scroll;
    }
    tab
}

/// The preview command refuses politely on a focused DOCX preview — only code
/// editor views can own the in-editor preview state.
#[cfg(feature = "docx")]
#[test]
fn preview_side_is_a_no_op_on_a_focused_docx_preview() {
    let mut app = app();
    app.push_tab(docx_preview_tab("# doc", 0));
    app.last_frame.main_rect = Rect::new(0, 0, 80, 24);

    app.dispatch(Command::MarkdownPreviewSide);

    assert_eq!(app.layout.pane_count(), 1, "no pane was opened");
    assert!(
        last_message(&app).is_some(),
        "the refusal is surfaced, not silent"
    );
}

/// The unified close guard (#51) protects dirty *documents*; a docx preview has
/// none (`tab_doc` is `None`), so closing it never prompts — even if the dirty
/// flag were somehow set — and `reconcile_open_docs` has nothing to release.
#[cfg(feature = "docx")]
#[test]
fn closing_a_docx_preview_never_arms_the_close_guard() {
    let mut app = app();
    app.push_tab(docx_preview_tab("# doc", 0));
    let view = app.tabs[app.active].view;
    assert_eq!(App::tab_doc(&app.tabs[app.active]), None);
    app.tabs[app.active].dirty = true; // impossible in practice; the guard still passes

    assert!(app.docs_at_risk(CloseRequest::Tab { view }).is_empty());
    app.guarded_close(CloseRequest::Tab { view });

    assert!(app.pending_close.is_none(), "no confirmation was armed");
    assert!(
        !app.tabs.iter().any(|t| t.view == view),
        "the tab closed immediately"
    );
}

/// Document snapshots refresh previews by their bound `DocumentId`; a docx
/// preview is bound to none, so no snapshot can ever overwrite its content.
#[cfg(feature = "docx")]
#[test]
fn a_snapshot_never_touches_a_docx_preview() {
    use karet_core::Highlights;
    use karet_text::TextBuffer;
    let mut app = app();
    app.push_tab(docx_preview_tab("# original", 0));

    let buffer = TextBuffer::from_text("# changed\n");
    let version = buffer.version();
    app.on_snapshot(
        DocumentId(7),
        &DocSnapshot {
            version,
            buffer,
            highlights: Arc::new(Highlights::default()),
            semantic_blocks: Arc::new(karet_core::SemanticBlocks::default()),
            folds: Arc::new(FoldRegions::default()),
            syntax_error_lines: Arc::new(Vec::new()),
            table_lines: Arc::default(),
            language: Some("Markdown"),
            dirty: true,
            cursor: None,
        },
    );

    let TabKind::MarkdownPreview { buffer, .. } = &app.tabs[app.active].kind else {
        panic!("expected the docx preview tab");
    };
    assert_eq!(buffer.text(), "# original");
}

/// A minimal DOCX zipped in-memory (no fixture on disk).
#[cfg(feature = "docx")]
fn tiny_docx() -> Vec<u8> {
    use std::io::Write as _;
    const DOCUMENT_XML: &str = r#"<?xml version="1.0"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Report</w:t></w:r></w:p>
</w:body></w:document>"#;
    let mut buf = Vec::new();
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
    writer
        .start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .expect("start_file");
    writer
        .write_all(DOCUMENT_XML.as_bytes())
        .expect("write_all");
    writer.finish().expect("finish");
    buf
}

#[cfg(feature = "docx")]
#[test]
#[cfg(feature = "docx")]
fn closing_a_converting_docx_preview_cancels_the_conversion() {
    let dir = test_dir("docx-cancel");
    let file = dir.join("report.docx");
    std::fs::write(&file, tiny_docx()).expect("write the docx");
    let backend = Arc::new(RecordingBackend::new());
    let mut app = App::new(dir.clone(), Vec::new(), Vec::new(), false);
    app.backend = Some(backend.clone());

    app.open_path(&file);
    let request = backend.sent.lock().ok().and_then(|sent| {
        sent.iter().find_map(|(request, command)| {
            matches!(
                command,
                SessionCommand::Document(DocumentCommand::Convert { .. })
            )
            .then_some(*request)
        })
    });
    assert!(request.is_some(), "the conversion request was sent");

    app.dispatch(Command::CloseTab);
    let cancelled = backend.sent.lock().is_ok_and(|sent| {
            sent.iter().any(|(_, command)| {
                matches!(command, SessionCommand::Cancel { request: cancelled } if Some(*cancelled) == request)
            })
        });
    assert!(cancelled, "closing the pending preview cancels its request");
    // A late answer for the cancelled request cannot resurrect the tab.
    app.on_backend_event(
        request,
        SessionEvent::DocumentConverted {
            path: file.clone(),
            markdown: Ok("# Report".to_string()),
            len: 0,
        },
    );
    assert!(
        app.all_tabs()
            .all(|tab| !matches!(tab.kind, TabKind::MarkdownPreview { .. })),
        "the closed preview stays closed"
    );
}

#[cfg(feature = "docx")]
#[test]
fn reopening_the_same_docx_focuses_the_existing_tab() {
    let dir = test_dir("docx-dedup");
    let file = dir.join("report.docx");
    std::fs::write(&file, tiny_docx()).expect("write the docx");
    let backend = Arc::new(RecordingBackend::new());
    let mut app = App::new(dir.clone(), Vec::new(), Vec::new(), false);
    app.backend = Some(backend.clone());

    app.open_path(&file);
    assert!(matches!(
        app.tabs[app.active].kind,
        TabKind::MarkdownPreview {
            pending_since: Some(_),
            ..
        }
    ));
    // The backend answers the recorded ConvertDocument request; the preview
    // fills and its outline reflects the converted markdown.
    let request = backend.sent.lock().ok().and_then(|sent| {
        sent.iter().find_map(|(request, command)| {
            matches!(
                command,
                SessionCommand::Document(DocumentCommand::Convert { .. })
            )
            .then_some(*request)
        })
    });
    assert!(request.is_some(), "the conversion request was sent");
    app.on_backend_event(
        request,
        SessionEvent::DocumentConverted {
            path: file.clone(),
            markdown: Ok("# Report".to_string()),
            len: 0,
        },
    );
    assert_eq!(
        app.active_outline_rows()
            .first()
            .map(|row| row.label.as_str()),
        Some("Report")
    );
    assert_eq!(app.tabs.len(), 1);
    let view = app.tabs[app.active].view;

    // Move focus elsewhere, then open the same file again.
    app.push_tab(text_tab("other.rs", "fn x() {}"));
    assert_eq!(app.tabs.len(), 2);
    app.open_path(&file);

    assert_eq!(app.tabs.len(), 2, "no duplicate tab for the same document");
    assert_eq!(app.tabs[app.active].view, view, "the existing tab focused");

    let _ = std::fs::remove_dir_all(&dir);
}

/// End-to-end: the editor view splits, wraps and paints the preview through `ui::draw`.
///
/// A list is the giveaway — the source pane shows `- one`, the rendered preview shows
/// a `•` bullet — so this proves the preview is rendered, not echoed source.
#[test]
fn the_in_editor_preview_paints_rendered_markdown_beside_the_source() {
    let mut app = markdown_app("- one\n- two\n");
    app.dispatch(Command::MarkdownPreviewSide);

    let painted = screen(&mut app, 100, 12).join("\n");
    assert!(
        painted.contains("- one"),
        "the source pane still shows markup:\n{painted}"
    );
    assert!(
        painted.contains('\u{2022}'),
        "the preview pane should render a bullet:\n{painted}"
    );
}

#[test]
fn global_outline_navigates_markdown_headings() {
    let mut app = markdown_app("# Root\n\n## Child\n\nBody\n");
    let rows = app.active_outline_rows();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].depth, rows[0].label.as_str()), (0, "Root"));
    assert_eq!((rows[1].depth, rows[1].label.as_str()), (1, "Child"));

    app.dispatch(Command::ToggleOutline);
    app.outline.sel.move_to(1);
    app.dispatch(Command::OutlineActivate);
    assert_eq!(app.tabs[app.active].editor.cursor(), LineCol::new(2, 0));
}

#[test]
fn global_outline_adopts_language_server_symbols() {
    let mut app = app();
    app.push_tab(text_tab("main.rs", "😀fn run() {}\n"));
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(17));
    }
    app.on_backend_event(
        None,
        SessionEvent::Symbols {
            doc: DocumentId(17),
            symbols: vec![karet_core::Symbol {
                name: "run".into(),
                kind: karet_core::SymbolKind::Function,
                detail: Some("fn run()".into()),
                range: Range {
                    start: LineCol::new(0, 1),
                    end: LineCol::new(0, 12),
                },
                selection_range: Range {
                    start: LineCol::new(0, 4),
                    end: LineCol::new(0, 7),
                },
                container_name: None,
                children: Vec::new(),
            }],
        },
    );
    let rows = app.active_outline_rows();
    assert_eq!(rows.first().map(|row| row.label.as_str()), Some("run"));
    app.dispatch(Command::ToggleOutline);
    app.dispatch(Command::OutlineActivate);
    assert_eq!(app.tabs[app.active].editor.cursor(), LineCol::new(0, 4));
}

#[test]
fn narrow_outline_overlays_then_dismisses_on_editor_input() {
    let mut app = markdown_app("# Contents\n\nBody\n");
    app.sidebar_visible = false;
    app.dispatch(Command::ToggleOutline);
    let painted = screen(&mut app, 36, 10).join("\n");
    assert!(painted.contains("OUTLINE"));
    assert!(painted.contains("Contents"));
    assert!(app.outline.overlay);

    app.dispatch(Command::OutlineCollapse);
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert!(!app.outline.visible);
    assert!(!app.outline.overlay);
}

/// The draw-time render cache is keyed on the document version, so an edit re-renders
/// the preview on the next frame. Drives the edit through `TextBuffer::apply` — the
/// same path the session takes — because that is what moves the version.
#[test]
fn editing_the_source_re_renders_the_preview_on_the_next_draw() {
    let mut app = markdown_app("# before\n");
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(11));
    }
    app.dispatch(Command::MarkdownPreviewSide);
    let before = screen(&mut app, 100, 12).join("\n");
    assert!(before.contains("before"), "{before}");

    // "# before" -> "# after": delete "before", insert "after". Applying bumps the
    // version, which is exactly what invalidates the cache.
    let mut edited = karet_text::TextBuffer::from_text("# before\n");
    let change = karet_core::Change::new(
        edited.version(),
        vec![karet_core::TextEdit {
            range: Range {
                start: LineCol::new(0, 2),
                end: LineCol::new(0, 8),
            },
            new_text: "after".to_string(),
        }],
    );
    edited.apply_simple(&change).expect("apply the edit");
    assert!(edited.version() > 0, "the edit must move the version");

    if let TabKind::Code { buffer, text, .. } = &mut app.tabs[app.active].kind {
        *buffer = edited.content_snapshot().into();
        *text = edited.text_snapshot();
    }

    let after = screen(&mut app, 100, 12).join("\n");
    assert!(
        after.contains("after") && !after.contains("before"),
        "the preview must re-render once the document version moves:\n{after}"
    );
}

/// The labels of the active tab's outline rows.
fn outline_labels(app: &App) -> Vec<String> {
    app.active_outline_rows()
        .into_iter()
        .map(|row| row.label)
        .collect()
}

/// Asking for a Markdown outline again, as every frame does, reuses the rows
/// built the first time instead of parsing the document again.
#[test]
fn markdown_outline_is_reused_while_the_text_is_unchanged() {
    let app = markdown_app("# Title\n\n## Part\n");
    assert_eq!(outline_labels(&app), ["Title", "Part"]);
    assert_eq!(outline_labels(&app), ["Title", "Part"]);
    let _ = app.active_outline_rows();
    assert_eq!(app.outline.markdown.builds(), 1, "parsed once, then reused");
}

/// An edit moves the buffer version, so the next ask parses the new text.
#[test]
fn markdown_outline_refreshes_after_an_edit() {
    let mut app = markdown_app("# before\n");
    assert_eq!(outline_labels(&app), ["before"]);

    let mut edited = karet_text::TextBuffer::from_text("# before\n");
    let change = karet_core::Change::new(
        edited.version(),
        vec![karet_core::TextEdit {
            range: Range {
                start: LineCol::new(0, 2),
                end: LineCol::new(0, 8),
            },
            new_text: "after".to_string(),
        }],
    );
    edited.apply_simple(&change).expect("apply the edit");
    if let TabKind::Code { buffer, text, .. } = &mut app.tabs[app.active].kind {
        *buffer = edited.content_snapshot().into();
        *text = edited.text_snapshot();
    }

    assert_eq!(outline_labels(&app), ["after"]);
    assert_eq!(outline_labels(&app), ["after"]);
    assert_eq!(app.outline.markdown.builds(), 2, "one parse per text");
}

/// A version can repeat over different text — a reserved tab's placeholder and
/// the loaded file share one — so text replaced at the same version is parsed
/// again rather than served from the stale entry.
#[test]
fn markdown_outline_refreshes_when_text_changes_at_the_same_version() {
    let mut app = markdown_app("");
    assert!(outline_labels(&app).is_empty());

    if let TabKind::Code { buffer, text, .. } = &mut app.tabs[app.active].kind {
        let loaded = karet_text::TextBuffer::from_text("# Loaded\n");
        assert_eq!(loaded.version(), buffer.version());
        *text = loaded.text_snapshot();
        *buffer = loaded.into();
    }

    assert_eq!(outline_labels(&app), ["Loaded"]);
}

/// Switching tabs keys the cache on the newly active view, so each tab shows its
/// own headings even where both buffers sit at the same version.
#[test]
fn markdown_outline_follows_the_active_tab() {
    let mut app = markdown_app("# First\n");
    let mut second = text_tab("other.md", "# Second\n");
    if let TabKind::Code { file_type, .. } = &mut second.kind {
        *file_type = language_type("Markdown");
    }
    app.push_tab(second);
    assert_eq!(outline_labels(&app), ["Second"]);
    app.prev_tab();
    assert_eq!(outline_labels(&app), ["First"]);
}

/// A standalone rendered preview reads its outline through the same cache, and
/// a regenerated preview (a kernel re-render restarts the buffer at version 0)
/// shows the new headings.
#[test]
fn markdown_preview_outline_is_cached_and_refreshed() {
    let mut app = app();
    app.push_tab(Tab::document_preview(
        PathBuf::from("run.ipynb"),
        "# Out 1\n",
    ));
    assert_eq!(outline_labels(&app), ["Out 1"]);
    assert_eq!(outline_labels(&app), ["Out 1"]);
    assert_eq!(app.outline.markdown.builds(), 1);

    if let TabKind::MarkdownPreview { buffer, .. } = &mut app.tabs[app.active].kind {
        *buffer = karet_text::TextBuffer::from_text("# Out 2\n");
    }
    assert_eq!(outline_labels(&app), ["Out 2"]);
    assert_eq!(app.outline.markdown.builds(), 2);
}
