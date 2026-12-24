//! What the shell does without this machine's disk when the workspace is on
//! another one: files that must exist are the backend's to find, processes do
//! not start here, and the explorer's listing says what is a directory.

use karet_session::api::PathMutation;
use karet_session::api::WorkspaceCommand;

use super::support::*;
use crate::app::*;

const ROOT: &str = "/not/on/this/machine";

/// A remote app with a recording backend, whose root this machine lacks.
fn remote_app() -> App {
    let mut app = app_at(PathBuf::from(ROOT));
    app.mark_workspace_remote();
    app
}

/// [`remote_app`], with the backend at hand to see what was asked of it.
fn recording_app() -> (App, Arc<RecordingBackend>) {
    let backend = Arc::new(RecordingBackend::new());
    let mut app = remote_app();
    app.backend = Some(backend.clone());
    (app, backend)
}

/// Answer the classification in flight for `path` the way a backend does when
/// nothing is there.
fn answer_missing(app: &mut App, path: &Path) {
    let id = app.classification_in_flight(path);
    assert!(id.is_some(), "{} was not asked about", path.display());
    app.on_backend_event(
        id,
        SessionEvent::PathClassified {
            path: path.to_path_buf(),
            result: Err("No such file or directory".to_owned()),
        },
    );
}

/// Show the diff of `lib.rs` in a tab.
fn open_diff(app: &mut App) {
    app.push_tab(Tab::diff(
        "lib.rs".to_owned(),
        PathBuf::from("lib.rs"),
        crate::tab::Section::Working,
        None,
        crate::tab::ViewMode::Unified,
    ));
}

#[test]
fn the_file_behind_a_diff_opens_through_the_backend() {
    let mut app = remote_app();
    open_diff(&mut app);
    let path = Path::new(ROOT).join("lib.rs");

    app.open_diff_file();

    assert_eq!(app.tabs[app.active].path(), Some(path.as_path()));
    assert!(app.classification_in_flight(&path).is_some());
    assert_eq!(last_message(&app), None);
}

/// The backend knows the file is gone: the reserved tab goes and the user is
/// refused, as beside the workspace, rather than left in a new empty file.
#[test]
fn a_file_the_backend_does_not_have_is_refused_not_left_empty() {
    let mut app = remote_app();
    open_diff(&mut app);
    let path = Path::new(ROOT).join("lib.rs");
    app.open_diff_file();

    answer_missing(&mut app, &path);

    assert_eq!(app.tabs.len(), 1);
    assert!(app.tabs[0].is_diff());
    assert!(
        last_message(&app).is_some_and(|message| message.contains("not in the working tree")),
        "{:?}",
        last_message(&app)
    );
    assert!(app.closed.is_empty(), "a missing file is not reopenable");
}

/// The tab may no longer be in the focused pane when the answer arrives.
#[test]
fn a_missing_files_tab_goes_from_a_background_pane() {
    let mut app = remote_app();
    let path = Path::new(ROOT).join("gone.md");
    app.open_linked_file(&path, None);
    app.dispatch(Command::SplitRight);
    app.tabs = vec![Tab::welcome()];
    app.active = 0;

    answer_missing(&mut app, &path);

    assert!(app.all_tabs().all(|tab| tab.path() != Some(&path)));
    assert_eq!(app.layout.pane_count(), 2);
}

#[test]
fn a_closed_tab_reopens_and_the_rest_stay_remembered() {
    let mut app = remote_app();
    let first = Path::new(ROOT).join("a.rs");
    let second = Path::new(ROOT).join("b.rs");
    app.closed = vec![first.clone(), second.clone()];

    app.reopen_closed_tab();

    assert_eq!(app.tabs[app.active].path(), Some(second.as_path()));
    assert_eq!(app.closed, std::slice::from_ref(&first));

    // A file deleted since is refused once, not offered again.
    answer_missing(&mut app, &second);
    assert_eq!(app.closed, std::slice::from_ref(&first));
    app.reopen_closed_tab();
    assert_eq!(app.tabs[app.active].path(), Some(first.as_path()));
}

/// A remote app that jumped from `a.rs` through `b.rs` to `c.rs`, with only
/// `c.rs` still open. Each file's text arrived before the next jump.
fn walked() -> (App, [PathBuf; 3]) {
    let mut app = remote_app();
    let paths = ["a.rs", "b.rs", "c.rs"].map(|name| Path::new(ROOT).join(name));
    for (path, line) in paths.iter().zip([4, 5, 6]) {
        app.jump_to_location(path, LineCol::new(line, 0));
        let tab = &mut app.tabs[app.active];
        if let TabKind::Code { buffer, .. } = &mut tab.kind {
            *buffer = Arc::new(TextBuffer::from_text(&"\n".repeat(10)));
            tab.editor.goto(buffer, LineCol::new(line, 0));
            tab.fill_caret = None;
        }
    }
    app.close_tab_at(0);
    app.close_tab_at(0);
    assert_eq!(app.tabs.len(), 1);
    // Their answers are not this test's subject.
    app.pending_classify.clear();
    (app, paths)
}

/// This machine lacks every one of these files, which says nothing about them.
#[test]
fn go_back_and_forward_open_through_the_backend() {
    let (mut app, [a, b, c]) = walked();

    app.dispatch(Command::JumpBack);
    assert_eq!(app.tabs[app.active].path(), Some(b.as_path()));
    assert!(app.classification_in_flight(&b).is_some());
    assert_eq!(app.tabs[app.active].fill_caret, Some(LineCol::new(5, 0)));
    app.dispatch(Command::JumpBack);
    assert_eq!(app.tabs[app.active].path(), Some(a.as_path()));
    app.dispatch(Command::JumpForward);
    assert_eq!(app.tabs[app.active].path(), Some(b.as_path()));
    app.dispatch(Command::JumpForward);
    assert_eq!(app.tabs[app.active].path(), Some(c.as_path()));
    assert_eq!(last_message(&app), None);
}

/// A step onto a deleted file is refused once, and the next goes on past it.
#[test]
fn a_history_entry_the_backend_does_not_have_is_dropped() {
    let (mut app, [a, b, c]) = walked();
    app.dispatch(Command::JumpBack);

    answer_missing(&mut app, &b);
    app.observe_navigation();

    assert_eq!(app.tabs[app.active].path(), Some(c.as_path()));
    assert!(
        last_message(&app).is_some_and(|message| message.contains("no longer exists")),
        "{:?}",
        last_message(&app)
    );
    app.dispatch(Command::JumpBack);
    assert_eq!(app.tabs[app.active].path(), Some(a.as_path()));
    app.dispatch(Command::JumpForward);
    assert_eq!(app.tabs[app.active].path(), Some(c.as_path()));
    app.dispatch(Command::JumpForward);
    assert_eq!(
        last_message(&app).as_deref(),
        Some("nothing to go forward to")
    );
}

#[test]
fn a_server_link_opens_at_the_position_it_names() {
    let mut app = remote_app();

    app.open_server_link_target(&format!("file://{ROOT}/src/lib.rs#L3,2"));

    let tab = &app.tabs[app.active];
    assert_eq!(
        tab.path(),
        Some(Path::new(ROOT).join("src/lib.rs").as_path())
    );
    assert_eq!(tab.fill_caret, Some(LineCol::new(2, 1)));
}

/// This machine's symlinks say nothing about the workspace's directories: a
/// remote path that happens to run through one here is opened as written.
#[cfg(unix)]
#[test]
fn a_link_is_not_rewritten_through_this_machines_symlinks() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let real = dir.path().join("real");
    std::fs::create_dir(&real)?;
    let root = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &root)?;
    let mut app = app_at(root.clone());
    app.mark_workspace_remote();

    app.open_server_link_target(&format!("file://{}/a.rs", root.display()));

    assert_eq!(
        app.tabs[app.active].path(),
        Some(root.join("a.rs").as_path())
    );
    Ok(())
}

/// A file at the same path on this machine is another file.
#[test]
fn a_location_preview_does_not_read_this_machines_disk() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("a.rs");
    std::fs::write(&path, "local text\n")?;
    let location = karet_core::Location {
        path,
        range: karet_core::Range::default(),
    };
    let mut app = app_at(dir.path().to_path_buf());
    let locations = [location];
    assert_eq!(app.location_previews(&locations), ["local text"]);

    app.mark_workspace_remote();

    assert_eq!(app.location_previews(&locations), [""]);
    Ok(())
}

/// A shell here would be on the wrong machine, whatever this one's disk holds.
#[cfg(feature = "terminal")]
#[test]
fn a_terminal_is_refused() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut app = app_at(dir.path().to_path_buf());
    app.mark_workspace_remote();

    app.dispatch(Command::NewTerminal);
    assert!(last_message(&app).is_some_and(|message| message.contains("remote session")));
    app.dispatch(Command::ToggleTerminal);

    assert!(app.all_tabs().all(|tab| !tab.is_terminal()));
    Ok(())
}

/// Refused from the picker and by label, though the directory exists here too.
#[test]
fn a_task_is_refused() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut app = app_at(dir.path().to_path_buf());
    app.mark_workspace_remote();
    let ran = dir.path().join("ran");
    let task = karet_session::config::schema::Task {
        command: format!("touch '{}'", ran.display()),
        ..Default::default()
    };
    app.settings.tasks.insert("build".to_owned(), task);

    app.dispatch(Command::RunTask);
    assert!(app.keyboard.overlay().is_none(), "no picker opens");
    app.run_task("build");

    assert!(last_message(&app).is_some_and(|message| message.contains("remote session")));
    assert!(
        app.all_tabs()
            .all(|tab| matches!(tab.kind, TabKind::Welcome))
    );
    assert!(!ran.exists());
    Ok(())
}

/// The targets of the copies in flight.
fn copy_targets(app: &App) -> Vec<PathBuf> {
    app.pending_mutations
        .values()
        .filter_map(|pending| match &pending.mutation {
            PathMutation::Copy { to, .. } => Some(to.clone()),
            _ => None,
        })
        .collect()
}

/// `v1.0` is a directory because the listing says so; this machine's disk has
/// no such path, and a file of that name would become `v1 copy.0`.
#[test]
fn a_dotted_directory_is_copied_under_a_directorys_name() {
    let mut app = remote_app();
    app.sidebar_panel = SidebarPanel::Explorer;
    let source = Path::new(ROOT).join("v1.0");
    app.explorer.supply(
        PathBuf::from(ROOT),
        vec![karet_core::DirEntry {
            path: source.clone(),
            is_dir: true,
            is_symlink: false,
            ignored: false,
            is_repository: false,
        }],
    );
    select_explorer_path(&mut app, &source);

    app.explorer_duplicate_files();
    assert_eq!(copy_targets(&app), [Path::new(ROOT).join("v1.0 copy")]);

    // Refused as taken, the retry keeps the directory's form.
    let id = app.pending_mutations.keys().copied().next();
    if let Some(id) = id {
        app.on_path_mutated(id, Err("v1.0 copy already exists".to_owned()));
    }
    assert_eq!(copy_targets(&app), [Path::new(ROOT).join("v1.0 copy 2")]);

    // Kept with the clipboard, for a paste made once the row is out of sight.
    app.explorer_copy_files();
    let kept = app.explorer_clipboard.as_ref();
    assert!(kept.is_some_and(|clipboard| clipboard.dirs.contains(&source)));
}

/// A root this machine has, holding a file of the same name as the workspace's:
/// whatever it says about that file is about another one.
#[cfg(feature = "docx")]
#[test]
fn a_failed_conversion_shows_the_length_the_backend_measured() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let present = dir.path().join("report.docx");
    std::fs::write(&present, "nine byte")?;
    for path in [present, Path::new(ROOT).join("report.docx")] {
        let mut app = remote_app();
        app.open_path(&path);
        app.pending_classify.clear();
        app.tabs[app.active].size_unchecked = false;
        app.register_doc(app.active);
        let request = app.pending_conversions.keys().next().copied();
        assert!(request.is_some(), "the conversion was asked for");

        app.on_backend_event(
            request,
            SessionEvent::DocumentConverted {
                path: path.clone(),
                markdown: Err("could not convert".to_owned()),
                len: 4321,
            },
        );

        assert!(
            matches!(
                app.tabs[app.active].kind,
                TabKind::Placeholder { len: 4321, .. }
            ),
            "{}",
            path.display()
        );
    }
    Ok(())
}

/// Tell the app that `path` is a link, or is not, as a backend classifying it does.
fn answer_symlink(app: &mut App, id: Option<RequestId>, path: &Path, is_symlink: bool) {
    app.on_backend_event(
        id,
        SessionEvent::PathClassified {
            path: path.to_path_buf(),
            result: Ok(karet_session::api::PathClass {
                kind: karet_filetype::classify_ignoring_size(path, &[]),
                len: 3,
                head: Vec::new(),
                is_symlink,
            }),
        },
    );
}

/// The last classification asked for, and what it was of.
fn last_classification(backend: &RecordingBackend) -> Option<(RequestId, PathBuf)> {
    backend
        .sent
        .lock()
        .ok()?
        .iter()
        .rev()
        .find_map(|(id, sent)| {
            let SessionCommand::Workspace(WorkspaceCommand::ClassifyPath { path, .. }) = sent
            else {
                return None;
            };
            Some((*id, path.clone()))
        })
}

/// The backend marks a tab, whatever a file of the same name here is.
#[cfg(unix)]
#[test]
fn a_tabs_symlink_flag_is_the_backends_answer() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("target.rs"), "x\n")?;
    let local_link = dir.path().join("alias.rs");
    std::os::unix::fs::symlink("target.rs", &local_link)?;

    // Beside the workspace, the disk marks the tab at once.
    let mut app = app_at(dir.path().to_path_buf());
    app.open_path(&local_link);
    assert!(app.tabs[app.active].is_symlink);
    let plain = dir.path().join("plain.rs");
    std::fs::write(&plain, "x\n")?;
    app.open_path(&plain);
    assert!(!app.tabs[app.active].is_symlink);

    let mut app = app_at(dir.path().to_path_buf());
    app.mark_workspace_remote();
    app.open_path(&local_link);
    assert!(!app.tabs[app.active].is_symlink, "this disk is not asked");
    let id = app.classification_in_flight(&local_link);
    answer_symlink(&mut app, id, &local_link, false);
    assert!(!app.tabs[app.active].is_symlink);

    for name in ["alias.rs", "alias.bin", "alias.docx"] {
        let mut app = remote_app();
        let path = Path::new(ROOT).join(name);
        app.open_path(&path);
        let id = app.classification_in_flight(&path);
        answer_symlink(&mut app, id, &path, true);
        assert!(app.tabs[app.active].is_symlink, "{name}");
    }
    Ok(())
}

/// The bytes replace the reserved tab, which must not lose what is known of it.
#[cfg(feature = "images")]
#[test]
fn a_symlink_stays_marked_once_its_bytes_arrive() {
    let mut app = remote_app();
    let path = Path::new(ROOT).join("alias.png");
    app.open_path(&path);
    let id = app.classification_in_flight(&path);
    answer_symlink(&mut app, id, &path, true);
    let read = app.pending_bytes.keys().copied().next();
    assert!(read.is_some(), "the bytes were asked for");
    app.on_backend_event(
        read,
        SessionEvent::FileBytes {
            path: path.clone(),
            result: Ok(karet_session::api::FileChunk {
                offset: 0,
                bytes: vec![1, 2, 3],
                total_len: 3,
                modified_nanos: None,
            }),
        },
    );

    assert!(app.pending_bytes.is_empty());
    assert!(app.tabs[app.active].is_symlink);
}

/// A second view of a document is of the same file.
#[test]
fn a_split_view_keeps_the_symlink_flag() {
    let mut app = remote_app();
    let path = Path::new(ROOT).join("alias.rs");
    app.open_path(&path);
    let id = app.classification_in_flight(&path);
    answer_symlink(&mut app, id, &path, true);

    app.dispatch(Command::SplitRight);

    let marked: Vec<bool> = app.all_tabs().map(|tab| tab.is_symlink).collect();
    assert_eq!(marked, [true, true]);
}

#[test]
fn a_moved_tab_asks_the_backend_about_its_new_path() {
    let (mut app, backend) = recording_app();
    let (from, to) = (Path::new(ROOT).join("a.rs"), Path::new(ROOT).join("b.rs"));
    app.open_path(&from);
    let id = app.classification_in_flight(&from);
    answer_symlink(&mut app, id, &from, true);

    app.retarget_open_paths(&from, &to);

    assert!(app.tabs[app.active].is_symlink, "a link moves as a link");
    let asked = last_classification(&backend);
    assert_eq!(asked.as_ref().map(|(_, path)| path), Some(&to));
    answer_symlink(&mut app, asked.map(|(id, _)| id), &to, false);
    assert!(!app.tabs[app.active].is_symlink);
}

/// No open classifies the file behind a diff, so showing it asks.
#[test]
fn a_diff_tab_is_marked_by_the_backend() {
    let (mut app, backend) = recording_app();
    open_diff(&mut app);

    let path = Path::new(ROOT).join("lib.rs");
    let asked = last_classification(&backend);
    assert_eq!(asked.as_ref().map(|(_, asked)| asked), Some(&path));
    answer_symlink(&mut app, asked.map(|(id, _)| id), &path, true);

    assert!(app.tabs[app.active].is_symlink);
}

/// Stepping re-targets the diff tab in place, so the last file's mark goes with it.
#[test]
fn a_diff_tab_stepped_to_another_file_is_marked_for_that_file() {
    let (mut app, backend) = recording_app();
    app.scm.changes = vec![
        change("a.rs", StatusKind::Modified),
        change("b.rs", StatusKind::Modified),
    ];
    app.sidebar_panel = SidebarPanel::SourceControl;
    app.dispatch(Command::SidebarActivate);
    let first = last_classification(&backend).map(|(id, _)| id);
    answer_symlink(&mut app, first, &Path::new(ROOT).join("a.rs"), true);
    assert!(app.tabs[app.active].is_symlink);

    app.dispatch(Command::NextChangedFile);

    assert!(
        !app.tabs[app.active].is_symlink,
        "that was the other file's"
    );
    let path = Path::new(ROOT).join("b.rs");
    let asked = last_classification(&backend);
    assert_eq!(asked.as_ref().map(|(_, asked)| asked), Some(&path));
    answer_symlink(&mut app, asked.map(|(id, _)| id), &path, true);
    assert!(app.tabs[app.active].is_symlink);
}

/// Beside the workspace the disk marks each file as the diff tab steps to it.
#[cfg(unix)]
#[test]
fn a_local_diff_tab_is_marked_from_the_disk_as_it_steps() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.rs"), "x\n")?;
    std::os::unix::fs::symlink("a.rs", dir.path().join("b.rs"))?;
    let mut app = app_at(dir.path().to_path_buf());
    app.scm.changes = vec![
        change("a.rs", StatusKind::Modified),
        change("b.rs", StatusKind::Modified),
    ];
    app.sidebar_panel = SidebarPanel::SourceControl;
    app.dispatch(Command::SidebarActivate);
    assert!(!app.tabs[app.active].is_symlink);

    app.dispatch(Command::NextChangedFile);
    assert!(app.tabs[app.active].is_symlink);
    app.dispatch(Command::PrevChangedFile);
    assert!(!app.tabs[app.active].is_symlink);
    Ok(())
}

/// Nothing classifies a document or a conversion again once it is opened past the
/// guard, so the placeholder's mark is all the new tab has to go on.
#[test]
fn a_link_opened_anyway_stays_marked() {
    let too_large = |app: &App| {
        matches!(
            app.tabs[app.active].kind,
            TabKind::Placeholder {
                kind: FileKind::TooLarge { .. },
                ..
            }
        )
    };
    for name in ["alias.rs", "alias.docx"] {
        let mut app = remote_app();
        let path = Path::new(ROOT).join(name);
        app.open_path(&path);
        let id = app.classification_in_flight(&path);
        let len = karet_filetype::SIZE_GUARD + 1;
        app.on_backend_event(
            id,
            SessionEvent::PathClassified {
                path: path.clone(),
                result: Ok(karet_session::api::PathClass {
                    kind: FileKind::TooLarge { len },
                    len,
                    head: Vec::new(),
                    is_symlink: true,
                }),
            },
        );
        assert!(too_large(&app), "{name}");
        assert!(app.tabs[app.active].is_symlink, "{name}");

        app.dispatch(Command::OpenAnyway);

        assert!(!too_large(&app), "{name}");
        assert!(app.tabs[app.active].is_symlink, "{name}");
    }
}

/// The size guard's own stat, beside the workspace, replaces a text tab in place.
#[cfg(unix)]
#[test]
fn a_link_the_local_size_guard_stops_stays_marked() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::File::create(dir.path().join("big.txt"))?.set_len(karet_filetype::SIZE_GUARD + 1)?;
    let link = dir.path().join("alias.txt");
    std::os::unix::fs::symlink("big.txt", &link)?;
    let mut app = app_at(dir.path().to_path_buf());
    let mut tab = Tab::open(&link);
    tab.is_symlink = true;

    app.push_tab(tab);

    assert!(matches!(
        app.tabs[app.active].kind,
        TabKind::Placeholder {
            kind: FileKind::TooLarge { .. },
            ..
        }
    ));
    assert!(app.tabs[app.active].is_symlink);
    Ok(())
}

/// Nor does anything classify a document the backend opened to edit it.
#[test]
fn a_document_a_workspace_edit_opened_is_marked_by_the_backend() {
    let (mut app, backend) = recording_app();
    let path = Path::new(ROOT).join("alias.rs");
    app.on_backend_event(
        None,
        SessionEvent::WorkspaceEdit {
            applied: karet_session::AppliedWorkspaceEdit {
                result: karet_core::ApplyWorkspaceEditResult::applied(),
                edited: vec![path.clone()],
                opened: vec![(DocumentId(43), path.clone())],
                ..karet_session::AppliedWorkspaceEdit::default()
            },
        },
    );

    let asked = last_classification(&backend);
    assert_eq!(asked.as_ref().map(|(_, asked)| asked), Some(&path));
    answer_symlink(&mut app, asked.map(|(id, _)| id), &path, true);

    let marked = app.all_tabs().find(|tab| tab.path() == Some(&path));
    assert!(marked.is_some_and(|tab| tab.is_symlink));
}
