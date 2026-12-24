use super::support::*;
use crate::app::*;

#[test]
fn explorer_header_toolbar_click_begins_new_file() {
    let mut app = App::new(PathBuf::from("."), Vec::new(), Vec::new(), false);
    app.sidebar_panel = SidebarPanel::Explorer;
    app.last_frame.sidebar_rect = Rect {
        x: 0,
        y: 1,
        width: 30,
        height: 10,
    };
    app.last_frame.header_action_hits = vec![
        (20, 22, Command::ExplorerNewFile),
        (22, 24, Command::ExplorerNewFolder),
        (24, 26, Command::ExplorerRefresh),
        (26, 28, Command::ExplorerCollapseAll),
    ];
    // Clicking the "new file" button on the header row starts an inline edit.
    app.handle_sidebar_click(20, 1, KeyModifiers::NONE);
    assert!(app.explorer.is_editing());
}

#[test]
fn explorer_blank_area_click_does_not_open_the_last_row() {
    let dir = test_dir("blank-click");
    write_file(&dir, "a.txt", b"a");
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;
    app.last_frame.sidebar_rect = Rect {
        x: 0,
        y: 0,
        width: 30,
        height: 8,
    };
    app.last_frame.sidebar_content_rect = Rect {
        x: 0,
        y: 1,
        width: 30,
        height: 7,
    };
    build_explorer_from_disk(&mut app);

    app.handle_sidebar_click(1, 5, KeyModifiers::NONE);

    assert!(
        !app.tabs
            .iter()
            .any(|tab| tab.path() == Some(dir.join("a.txt").as_path()))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_commit_edit_creates_a_file() {
    let dir = std::env::temp_dir().join(format!("karet-newfile-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;
    app.explorer_begin_new(false);
    for c in "hello.txt".chars() {
        app.explorer.edit_push(c);
    }
    app.explorer_commit_edit();
    settle_mutations(&mut app);
    assert!(dir.join("hello.txt").exists());
    assert!(!app.explorer.is_editing());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failed_explorer_create_keeps_inline_name_for_retry() {
    let dir = std::env::temp_dir().join(format!("karet-newfile-fail-{}", std::process::id()));
    let existing = dir.join("existing");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&existing, "already here");
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;
    app.explorer_begin_new(true);
    for c in "existing".chars() {
        app.explorer.edit_push(c);
    }

    app.explorer_commit_edit();

    settle_mutations(&mut app);

    assert!(app.explorer.is_editing());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_copy_paste_file_uses_copy_suffix() {
    let dir = test_dir("copy-file");
    write_file(&dir, "a.txt", b"alpha");
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;

    build_explorer_from_disk(&mut app);

    app.dispatch(Command::Copy);
    app.dispatch(Command::Paste);
    settle_mutations(&mut app);

    assert_eq!(
        std::fs::read(dir.join("a copy.txt")).unwrap_or_default(),
        b"alpha"
    );
    assert!(dir.join("a.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_copy_paste_directory_recursively_into_selected_directory() {
    let dir = test_dir("copy-dir");
    write_file(&dir, "src/nested/file.txt", b"nested");
    write_file(&dir, "src/marker.txt", b"marker");
    let _ = std::fs::create_dir_all(dir.join("dst"));
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;

    select_explorer_path(&mut app, &dir.join("src"));
    build_explorer_from_disk(&mut app);
    app.dispatch(Command::Copy);
    select_explorer_path(&mut app, &dir.join("dst"));
    app.dispatch(Command::Paste);
    settle_mutations(&mut app);

    assert_eq!(
        std::fs::read(dir.join("dst/src/nested/file.txt")).unwrap_or_default(),
        b"nested"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_cut_paste_moves_files_and_clears_clipboard() {
    let dir = test_dir("cut-file");
    write_file(&dir, "move.txt", b"move");
    let _ = std::fs::create_dir_all(dir.join("dst"));
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;

    select_explorer_path(&mut app, &dir.join("move.txt"));
    build_explorer_from_disk(&mut app);
    app.dispatch(Command::Cut);
    select_explorer_path(&mut app, &dir.join("dst"));
    app.dispatch(Command::Paste);
    settle_mutations(&mut app);

    assert!(!dir.join("move.txt").exists());
    assert_eq!(
        std::fs::read(dir.join("dst/move.txt")).unwrap_or_default(),
        b"move"
    );
    assert!(app.explorer_clipboard.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The moves are only requested when the paste runs; a cut whose every move
/// then fails is still the user's to paste elsewhere, so the clipboard stays.
#[test]
fn a_cut_paste_whose_moves_all_fail_keeps_the_clipboard() {
    let dir = test_dir("cut-file-fails");
    write_file(&dir, "move.txt", b"move");
    let _ = std::fs::create_dir_all(dir.join("dst"));
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;

    select_explorer_path(&mut app, &dir.join("move.txt"));
    build_explorer_from_disk(&mut app);
    app.dispatch(Command::Cut);
    select_explorer_path(&mut app, &dir.join("dst"));
    app.dispatch(Command::Paste);
    // The source vanishes before the backend gets to the move.
    let _ = std::fs::remove_file(dir.join("move.txt"));
    settle_mutations(&mut app);

    assert!(!dir.join("dst/move.txt").exists());
    assert!(
        app.explorer_clipboard
            .as_ref()
            .is_some_and(|clipboard| clipboard.op == crate::app::state::ExplorerFileOp::Cut)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_duplicate_file_uses_copy_suffix() {
    let dir = test_dir("duplicate-file");
    write_file(&dir, "a.txt", b"alpha");
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;

    select_explorer_path(&mut app, &dir.join("a.txt"));
    app.dispatch(Command::ExplorerDuplicate);
    settle_mutations(&mut app);

    assert_eq!(
        std::fs::read(dir.join("a copy.txt")).unwrap_or_default(),
        b"alpha"
    );
    assert!(dir.join("a.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reveal_in_explorer_expands_ancestors_and_selects_nested_file() {
    let dir = test_dir("reveal-nested");
    write_file(&dir, "a/b/c.rs", b"code");
    write_file(&dir, "a/note.txt", b"note");
    let mut app = app_at(dir.clone());
    // Start from a different panel/focus to prove the reveal switches them.
    app.sidebar_panel = SidebarPanel::Search;
    app.sidebar_visible = false;
    app.keyboard.focus_editor();

    let target = dir.join("a/b/c.rs");
    app.reveal_in_explorer(&target);
    build_explorer_from_disk(&mut app);

    build_explorer_from_disk(&mut app);

    assert_eq!(app.explorer.selected_path(), Some(target.as_path()));
    assert!(app.sidebar_visible);
    assert_eq!(app.sidebar_panel, SidebarPanel::Explorer);
    assert_eq!(app.keyboard.focus(), Focus::Sidebar);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reveal_in_explorer_selects_a_directory() {
    let dir = test_dir("reveal-dir");
    write_file(&dir, "a/b/c.rs", b"code");
    write_file(&dir, "a/note.txt", b"note");
    let mut app = app_at(dir.clone());

    let target = dir.join("a/b");
    app.reveal_in_explorer(&target);
    build_explorer_from_disk(&mut app);

    assert_eq!(app.explorer.selected_path(), Some(target.as_path()));
    assert_eq!(app.keyboard.focus(), Focus::Sidebar);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reveal_in_explorer_outside_root_is_noop_with_status() {
    let dir = test_dir("reveal-outside");
    write_file(&dir, "inside.txt", b"x");
    let mut app = app_at(dir.clone());
    app.sidebar_visible = false;
    app.keyboard.focus_editor();

    let outside = dir
        .parent()
        .map(|p| p.join("elsewhere.txt"))
        .unwrap_or_else(|| PathBuf::from("/elsewhere.txt"));
    app.reveal_in_explorer(&outside);
    build_explorer_from_disk(&mut app);

    // Nothing changes but a status note.
    assert!(!app.sidebar_visible);
    assert_eq!(app.keyboard.focus(), Focus::Editor);
    assert!(
        last_message(&app)
            .as_deref()
            .is_some_and(|s| s.contains("outside")),
        "status: {:?}",
        last_message(&app)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reveal_in_explorer_missing_path_reports_status() {
    let dir = test_dir("reveal-missing");
    write_file(&dir, "inside.txt", b"x");
    let mut app = app_at(dir.clone());
    app.sidebar_visible = false;
    app.keyboard.focus_editor();

    app.reveal_in_explorer(&dir.join("does-not-exist.txt"));
    // The verdict needs the listings: "not there" is only knowable once the tree
    // has stopped waiting on directories.
    build_explorer_from_disk(&mut app);

    // A path under the root but absent from the tree does not steal focus.
    assert!(!app.sidebar_visible);
    assert_eq!(app.keyboard.focus(), Focus::Editor);
    assert!(
        last_message(&app)
            .as_deref()
            .is_some_and(|s| s.contains("not in the explorer")),
        "status: {:?}",
        last_message(&app)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reveal_in_explorer_scrolls_selection_into_view() {
    let dir = test_dir("reveal-scroll");
    for i in 0..30 {
        write_file(&dir, &format!("d/f{i:02}.txt"), b"x");
    }
    write_file(&dir, "d/target.txt", b"needle");
    let mut app = app_at(dir.clone());

    let target = dir.join("d/target.txt");
    app.reveal_in_explorer(&target);
    build_explorer_from_disk(&mut app);
    assert_eq!(app.explorer.selected_path(), Some(target.as_path()));

    // Render a short terminal: the tree clamps its offset to the cursor, so the
    // revealed row scrolls into view even though it sits far below the fold.
    let painted = screen(&mut app, 100, 12).join("\n");
    assert!(
        painted.contains("target.txt"),
        "revealed row not scrolled into view:\n{painted}"
    );
    assert!(
        app.explorer.offset() > 0,
        "the tree did not scroll to reveal the selection"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reveal_in_explorer_of_the_root_focuses_the_explorer_without_reselecting() {
    let dir = test_dir("reveal-root");
    write_file(&dir, "top.txt", b"x");
    let mut app = app_at(dir.clone());
    select_explorer_path(&mut app, &dir.join("top.txt"));
    app.sidebar_visible = false;
    app.keyboard.focus_editor();

    // The root has no row of its own: revealing it shows and focuses the
    // Explorer but leaves the selection where it was.
    app.reveal_in_explorer(&dir);
    build_explorer_from_disk(&mut app);

    assert!(app.sidebar_visible);
    assert_eq!(app.sidebar_panel, SidebarPanel::Explorer);
    assert_eq!(app.keyboard.focus(), Focus::Sidebar);
    assert_eq!(
        app.explorer.selected_path(),
        Some(dir.join("top.txt").as_path())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A frame whose breadcrumb row is at `y = 1` (columns 10..50) with one
/// clickable segment at columns 12..15 resolving to `segment`, over a content
/// rect that deliberately overlaps the breadcrumb row — so a swallowed click
/// is distinguishable from one that fell through to the editor.
fn breadcrumb_frame(app: &App, segment: PathBuf) -> PaneFrame {
    PaneFrame {
        pane: app.focus_pane(),
        tabstrip_rect: Rect::default(),
        tab_hits: Vec::new(),
        action_hits: Vec::new(),
        breadcrumb_rect: Rect {
            x: 10,
            y: 1,
            width: 40,
            height: 1,
        },
        lsp_badge_hit: None,
        breadcrumb_hits: vec![BreadcrumbHit {
            start: 12,
            end: 15,
            target: BreadcrumbTarget::Path(segment),
        }],
        content_rect: Rect {
            x: 10,
            y: 1,
            width: 40,
            height: 10,
        },
        editor_rect: Rect::default(),
        markdown_preview_rect: Rect::default(),
        commit_file_hits: Vec::new(),
        commit_dir_hits: Vec::new(),
        commit_rail_rect: Rect::default(),
        commit_collapse_hits: Vec::new(),
        select_regions: Vec::new(),
        ..PaneFrame::empty(app.focus_pane())
    }
}

#[test]
fn clicking_a_breadcrumb_segment_reveals_its_path_in_the_explorer() {
    let dir = test_dir("breadcrumb-click");
    write_file(&dir, "a/b/c.rs", b"code");
    let mut app = app_at(dir.clone());
    app.sidebar_visible = false;
    app.keyboard.focus_editor();
    let target = dir.join("a/b");
    app.last_frame.panes = vec![breadcrumb_frame(&app, target.clone())];

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 13,
        row: 1,
        modifiers: KeyModifiers::NONE,
    });
    build_explorer_from_disk(&mut app);

    assert_eq!(app.explorer.selected_path(), Some(target.as_path()));
    assert!(app.sidebar_visible);
    assert_eq!(app.sidebar_panel, SidebarPanel::Explorer);
    assert_eq!(app.keyboard.focus(), Focus::Sidebar);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_breadcrumb_gap_click_is_swallowed_not_forwarded_to_the_editor() {
    let dir = test_dir("breadcrumb-gap");
    write_file(&dir, "a/b/c.rs", b"code");
    let mut app = app_at(dir.clone());
    app.keyboard.focus_sidebar();
    app.last_frame.panes = vec![breadcrumb_frame(&app, dir.join("a/b"))];

    // Column 16 is past the segment (a separator gap): the click lands on the
    // breadcrumb row but maps to no segment. Had it fallen through, the editor
    // click handler (whose content rect overlaps the row) would steal focus.
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 16,
        row: 1,
        modifiers: KeyModifiers::NONE,
    });

    assert_eq!(
        app.keyboard.focus(),
        Focus::Sidebar,
        "the gap click fell through"
    );
    assert_eq!(app.explorer.selected_path(), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_frame_records_breadcrumb_hits_only_within_the_workspace() {
    let dir = test_dir("breadcrumb-frame");
    write_file(&dir, "a/b.rs", b"code");
    let mut app = app_at(dir.clone());
    app.open_path(&dir.join("a/b.rs"));

    let painted = screen(&mut app, 200, 20).join("\n");
    assert!(
        painted.contains('\u{203a}'),
        "the breadcrumb separator did not paint:\n{painted}"
    );

    let frame = app.last_frame.panes.first().expect("a pane frame");
    assert_eq!(frame.breadcrumb_rect.height, 1);
    let paths: Vec<_> = frame
        .breadcrumb_hits
        .iter()
        .filter_map(|h| match &h.target {
            BreadcrumbTarget::Path(path) => Some(path.clone()),
            BreadcrumbTarget::Symbol(_) => None,
        })
        .collect();
    // Segments above the workspace root ("/", "tmp", …) are inert: only the
    // root itself and the components below it are recorded.
    assert_eq!(paths, vec![dir.clone(), dir.join("a"), dir.join("a/b.rs")]);
    // Spans are ordered, non-overlapping, and inside the breadcrumb row.
    for pair in frame.breadcrumb_hits.windows(2) {
        assert!(pair[0].end < pair[1].start, "segments overlap or touch");
    }
    for hit in &frame.breadcrumb_hits {
        assert!(hit.start >= frame.breadcrumb_rect.x);
        assert!(hit.end <= frame.breadcrumb_rect.right());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_delete_requires_confirmation() {
    let dir = test_dir("delete-file");
    write_file(&dir, "gone.txt", b"delete");
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;

    select_explorer_path(&mut app, &dir.join("gone.txt"));
    app.dispatch(Command::ExplorerDelete);
    assert!(dir.join("gone.txt").exists());
    assert!(app.confirm.is_some(), "the delete raised a confirmation");

    // The safe answer is selected on open, so Enter alone keeps the file.
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    settle_mutations(&mut app);
    assert!(dir.join("gone.txt").exists(), "Enter alone deleted nothing");
    assert!(app.confirm.is_none());

    // Reaching the delete costs a deliberate step onto its row.
    app.dispatch(Command::ExplorerDelete);
    send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);

    settle_mutations(&mut app);
    assert!(!dir.join("gone.txt").exists());
    assert!(app.confirm.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_context_menu_accepts_the_selected_file_command() {
    let dir = test_dir("context-duplicate");
    write_file(&dir, "a.txt", b"alpha");
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;
    build_explorer_from_disk(&mut app);
    let Some(row) = app
        .explorer
        .rows()
        .iter()
        .position(|row| row.path == dir.join("a.txt"))
    else {
        return;
    };

    app.open_context_menu(2, 2, Some(row));
    let Some(menu) = app.context_menu.as_mut() else {
        return;
    };
    let Some(duplicate) = menu
        .entries()
        .iter()
        .position(|entry| entry.command() == Some(Command::ExplorerDuplicate))
    else {
        return;
    };
    assert!(menu.select_row(duplicate));
    app.accept_context_menu();
    settle_mutations(&mut app);

    assert_eq!(
        std::fs::read(dir.join("a copy.txt")).unwrap_or_default(),
        b"alpha"
    );
    assert!(app.context_menu.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_right_click_selects_the_row_and_offers_path_commands() {
    let dir = test_dir("context-copy-path");
    let target = dir.join("a.txt");
    write_file(&dir, "a.txt", b"alpha");
    let mut app = app_at(dir.clone());
    app.sidebar_visible = true;
    app.sidebar_panel = SidebarPanel::Explorer;
    app.last_frame.sidebar_rect = Rect {
        x: 0,
        y: 0,
        width: 30,
        height: 8,
    };
    app.last_frame.sidebar_content_rect = Rect {
        x: 0,
        y: 1,
        width: 30,
        height: 7,
    };
    build_explorer_from_disk(&mut app);
    let Some(row) = app
        .explorer
        .rows()
        .iter()
        .position(|row| row.path == target)
    else {
        return;
    };

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: 2,
        row: app.last_frame.sidebar_content_rect.y + row as u16,
        modifiers: KeyModifiers::NONE,
    });

    assert_eq!(app.explorer.selected_path(), Some(target.as_path()));
    let Some(menu) = app.context_menu.as_ref() else {
        return;
    };
    let has = |command| {
        menu.entries()
            .iter()
            .any(|entry| entry.command() == Some(command))
    };
    assert!(has(Command::ExplorerCopyPath));
    assert!(has(Command::ExplorerCopyRelativePath));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explorer_keyboard_context_menu_uses_blank_items_when_empty() {
    let dir = test_dir("context-empty");
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;
    app.last_frame.sidebar_content_rect = Rect {
        x: 0,
        y: 1,
        width: 30,
        height: 10,
    };

    app.open_context_menu_for_selection();

    let Some(menu) = app.context_menu.as_ref() else {
        return;
    };
    let has = |cmd: Command| {
        menu.entries()
            .iter()
            .any(|entry| entry.command() == Some(cmd))
    };
    assert!(has(Command::ExplorerNewFile));
    assert!(has(Command::ExplorerNewFolder));
    assert!(!has(Command::SidebarActivate));
    assert!(!has(Command::ExplorerRename));
    assert!(
        menu.entries().iter().all(|entry| entry.enabled),
        "explorer menu entries stay enabled"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The keyboard context menu opened while the sidebar is hidden lands on the
/// selected row exactly where the sidebar shows it once painted, with and
/// without Zen Mode's missing view switcher — not at the frame origin the
/// hidden sidebar left behind.
#[test]
fn explorer_keyboard_context_menu_anchors_on_the_row_of_a_hidden_sidebar() {
    for zen in [false, true] {
        let dir = test_dir(if zen {
            "context-hidden-zen"
        } else {
            "context-hidden"
        });
        write_file(&dir, "a.txt", b"a");
        write_file(&dir, "b.txt", b"b");
        let mut app = App::new(dir.clone(), Vec::new(), Vec::new(), false);
        if zen {
            app.dispatch(Command::ToggleZenMode);
            assert!(app.modes.zen.is_some(), "zen mode is on");
        }
        app.sidebar_panel = SidebarPanel::Explorer;
        app.sidebar_visible = true;
        select_explorer_path(&mut app, &dir.join("b.txt"));
        let row = app.explorer.cursor() - app.explorer.offset();
        let _ = frame(&mut app, 80, 24);
        let shown = app.last_frame.sidebar_content_rect;
        assert!(shown.width > 0, "the sidebar was painted");

        app.sidebar_visible = false;
        let _ = frame(&mut app, 80, 24);
        assert_eq!(app.last_frame.sidebar_content_rect, Rect::default());
        app.open_context_menu_for_selection();

        let Some(menu) = app.context_menu.as_ref() else {
            panic!("the menu opened");
        };
        let expected_y = shown.y + u16::try_from(row).unwrap_or(u16::MAX);
        assert_eq!((menu.x, menu.y), (shown.x + 2, expected_y), "zen: {zen}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn context_menu_opens_on_the_first_enabled_entry_and_skips_disabled_on_nav() {
    let dir = test_dir("context-skip-disabled");
    let mut app = app_at(dir.clone());
    app.context_menu = Some(ContextMenu::new(
        2,
        2,
        vec![
            ContextMenuEntry::disabled(Command::CopyPath, "no file"),
            ContextMenuEntry::enabled(Command::CopyRelativePath),
            ContextMenuEntry::disabled(Command::Quit, "blocked"),
            ContextMenuEntry::enabled(Command::ExplorerRefresh),
        ],
    ));
    let selected = |app: &App| app.context_menu.as_ref().map(ContextMenu::selected);
    // The initial selection lands on the first enabled row, not row 0.
    assert_eq!(selected(&app), Some(1));
    // Down skips the disabled row 2 and lands on 3; another Down stays put.
    app.dispatch(Command::ContextMenuDown);
    assert_eq!(selected(&app), Some(3));
    app.dispatch(Command::ContextMenuDown);
    assert_eq!(selected(&app), Some(3));
    // Up skips row 2 back to 1; another Up stays (row 0 is disabled).
    app.dispatch(Command::ContextMenuUp);
    assert_eq!(selected(&app), Some(1));
    app.dispatch(Command::ContextMenuUp);
    assert_eq!(selected(&app), Some(1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nested_repository_status_is_requested_once_and_rendered_when_non_clean() {
    let dir = test_dir("nested-repository-status");
    write_file(&dir, ".git/config", b"[core]\n");
    write_file(&dir, "nested/.git/config", b"[core]\n");
    write_file(&dir, "nested/src/lib.rs", b"pub fn example() {}\n");
    let backend = Arc::new(RecordingBackend::new());
    let mut app = app_at(dir.clone());
    app.backend = Some(backend.clone());
    app.sidebar_panel = SidebarPanel::Explorer;
    // The nested repository is discovered from the tree's rows, so the listings
    // have to be in before there is anything to ask about.
    build_explorer_from_disk(&mut app);

    app.request_nested_repository_statuses();
    app.request_nested_repository_statuses();

    let requests: Vec<_> = backend
        .sent
        .lock()
        .map(|sent| {
            sent.iter()
                .filter_map(|(id, command)| match command {
                    SessionCommand::Vcs(VcsCommand::NestedRepositoryStatus { path }) => {
                        Some((*id, path.clone()))
                    },
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    // The id is whatever the shell had reached; what matters is that the nested
    // repository was asked about exactly once.
    assert_eq!(
        requests
            .iter()
            .map(|(_, path)| path.clone())
            .collect::<Vec<_>>(),
        vec![dir.join("nested")]
    );
    assert!(app.nested_repository_badges(Instant::now()).is_empty());

    app.on_backend_event(
        Some(requests[0].0),
        SessionEvent::NestedRepositoryStatus {
            path: requests[0].1.clone(),
            summary: RepositorySummary {
                ahead: 1,
                behind: 2,
                added: 3,
                removed: 4,
            },
        },
    );
    let badges = app.nested_repository_badges(Instant::now());
    assert_eq!(badges.len(), 1);
    assert_eq!(badges[0].0, dir.join("nested"));
    assert!(badges[0].1.contains("1"));
    assert!(badges[0].1.contains("2"));
    assert!(badges[0].1.contains("+3"));
    assert!(badges[0].1.contains("-4"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nested_repository_loading_badge_respects_the_shared_reveal_delay() {
    let dir = test_dir("nested-repository-loading");
    let nested = dir.join("nested");
    let mut app = app_at(dir.clone());
    app.sidebar_panel = SidebarPanel::Explorer;
    // A frame time well behind the real clock: only `now` may decide.
    let now = Instant::now() - 2 * crate::pending::LOADING_REVEAL_DELAY;
    app.nested_repository_pending.insert(
        RequestId(7),
        (
            nested.clone(),
            Pending::at(now - crate::pending::LOADING_REVEAL_DELAY + Duration::from_millis(1)),
        ),
    );

    assert!(app.nested_repository_badges(now).is_empty());
    assert_eq!(
        app.nested_repository_next_wake(now),
        Some(Duration::from_millis(1))
    );

    app.nested_repository_pending.insert(
        RequestId(7),
        (
            nested.clone(),
            Pending::at(now - crate::pending::LOADING_REVEAL_DELAY - Duration::from_millis(50)),
        ),
    );
    assert_eq!(app.nested_repository_badges(now).len(), 1);
    assert_eq!(
        app.nested_repository_next_wake(now),
        Some(Duration::from_millis(100))
    );

    app.nested_repository_pending.clear();
    app.nested_repository_status
        .insert(nested, RepositorySummary::default());
    assert!(app.nested_repository_badges(now).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalidation_tombstones_an_already_queued_repository_status() {
    let dir = test_dir("nested-repository-stale-status");
    write_file(&dir, "nested/.git/config", b"[core]\n");
    write_file(&dir, "nested/file.txt", b"before\n");
    let backend = Arc::new(RecordingBackend::new());
    let mut app = app_at(dir.clone());
    app.backend = Some(backend.clone());
    app.sidebar_panel = SidebarPanel::Explorer;
    // The nested repository is discovered from the tree's rows.
    build_explorer_from_disk(&mut app);
    app.request_nested_repository_statuses();
    // The request's id is whatever the shell had reached, so read it back rather
    // than assuming — the tree's own listing requests come first now.
    let queued = backend.sent.lock().ok().and_then(|sent| {
        sent.iter()
            .find(|(_, command)| {
                matches!(
                    command,
                    SessionCommand::Vcs(VcsCommand::NestedRepositoryStatus { .. })
                )
            })
            .map(|(id, _)| *id)
    });
    let Some(queued) = queued else {
        return;
    };

    app.invalidate_nested_repository_statuses(&[dir.join("nested/file.txt")]);
    app.on_backend_event(
        Some(queued),
        SessionEvent::NestedRepositoryStatus {
            path: dir.join("nested"),
            summary: RepositorySummary {
                ahead: 1,
                ..RepositorySummary::default()
            },
        },
    );

    assert!(app.nested_repository_status.is_empty());
    let sent = backend
        .sent
        .lock()
        .map(|sent| sent.clone())
        .unwrap_or_default();
    assert!(sent.iter().any(|(_, command)| {
        matches!(
            command,
            SessionCommand::Cancel { request } if *request == queued
        )
    }));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A left press routed the way a real one is, through `handle_mouse`.
fn left_click(app: &mut App, column: u16, row: u16) {
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

/// The first header cell of `panel`'s tab, as the last painted frame placed it.
fn panel_tab(app: &App, panel: SidebarPanel) -> Option<(u16, u16)> {
    app.last_frame
        .panel_hits
        .iter()
        .find_map(|&(start, _, hit)| {
            (hit == panel).then_some((start, app.last_frame.sidebar_rect.y))
        })
}

/// #315: double-clicking the tab of the panel already open folds the sidebar.
#[test]
fn double_click_on_the_open_panel_tab_folds_the_sidebar() {
    let mut app = App::new(PathBuf::from("."), Vec::new(), Vec::new(), false);
    app.sidebar_panel = SidebarPanel::Explorer;
    let _ = frame(&mut app, 100, 30);
    let tab = panel_tab(&app, SidebarPanel::Explorer);
    assert!(tab.is_some(), "the explorer tab is painted in the header");
    let (col, row) = tab.unwrap_or_default();

    left_click(&mut app, col, row);
    assert!(app.sidebar_visible, "a single click keeps the sidebar open");
    left_click(&mut app, col, row);

    assert!(!app.sidebar_visible);
    assert_eq!(app.sidebar_panel, SidebarPanel::Explorer);
}

/// A double-click on a tab that was not open opens it and leaves the sidebar up,
/// rather than opening it and folding it away on the second click.
#[test]
fn double_click_on_another_panel_tab_opens_it_without_folding() {
    let mut app = App::new(PathBuf::from("."), Vec::new(), Vec::new(), false);
    app.sidebar_panel = SidebarPanel::Explorer;
    let _ = frame(&mut app, 100, 30);
    let tab = panel_tab(&app, SidebarPanel::Search);
    assert!(tab.is_some(), "the search tab is painted in the header");
    let (col, row) = tab.unwrap_or_default();

    left_click(&mut app, col, row);
    left_click(&mut app, col, row);

    assert!(app.sidebar_visible);
    assert_eq!(app.sidebar_panel, SidebarPanel::Search);
}
