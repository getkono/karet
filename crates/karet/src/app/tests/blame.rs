use super::support::*;
use crate::app::*;

#[test]
fn blame_without_a_code_tab_reports_status() {
    let mut app = app();
    app.settings.git.blame = false;
    app.dispatch(Command::ToggleInlineBlame);
    assert!(matches!(app.tabs[app.active].kind, TabKind::Welcome));
    assert!(app.settings.git.blame);
    assert_eq!(last_message(&app).as_deref(), Some("inline blame: on"));
}

#[test]
fn blame_command_toggles_inline_attribution() {
    let mut app = app();
    app.settings.git.blame = true;
    app.dispatch(Command::ToggleInlineBlame);
    assert!(!app.settings.git.blame);
    app.dispatch(Command::ToggleInlineBlame);
    assert!(app.settings.git.blame);
}

#[test]
fn live_blame_coalesces_motion_and_resolves_the_latest_cursor_line() {
    let backend = Arc::new(RecordingBackend::new());
    let mut app = app();
    app.backend = Some(backend.clone());
    app.push_tab(text_tab("main.rs", "zero\none\ntwo\n"));
    app.keyboard.focus_editor();
    app.settings.git.blame = true;
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(9));
    }

    app.request_live_blame();
    app.tabs[app.active]
        .editor
        .set_carets(&[LineCol::new(2, 0)]);
    app.request_live_blame();
    let first = blame_commands(&backend);
    assert_eq!(first.len(), 1, "cursor motion must not queue obsolete work");
    assert_eq!(first[0].3, 0);

    app.on_backend_event(
        Some(first[0].0),
        SessionEvent::BlameResult {
            doc: DocumentId(9),
            version: 0,
            line: 0,
            attribution: Ok(Some(BlameAttribution::Uncommitted)),
        },
    );
    let requests = blame_commands(&backend);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].3, 2, "the latest cursor line is requested next");

    app.on_backend_event(
        Some(requests[1].0),
        SessionEvent::BlameResult {
            doc: DocumentId(9),
            version: 0,
            line: 2,
            attribution: Ok(Some(BlameAttribution::Uncommitted)),
        },
    );
    assert_eq!(app.live_blame.as_ref().map(|blame| blame.line), Some(2));
}

/// An app with blame on, a backend recording what it is sent, and a code tab
/// of `lines` lines bound to document 9.
fn blame_app(lines: usize) -> (App, Arc<RecordingBackend>) {
    let backend = Arc::new(RecordingBackend::new());
    let mut app = app();
    app.backend = Some(backend.clone());
    app.push_tab(text_tab("main.rs", &"line\n".repeat(lines)));
    app.keyboard.focus_editor();
    app.settings.git.blame = true;
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(9));
    }
    (app, backend)
}

/// Answer the newest blame request with `attribution`.
fn answer_blame(
    app: &mut App,
    backend: &RecordingBackend,
    attribution: Result<Option<BlameAttribution>, String>,
) {
    if let Some(&(id, doc, version, line)) = blame_commands(backend).last() {
        app.on_backend_event(
            Some(id),
            SessionEvent::BlameResult {
                doc,
                version,
                line,
                attribution,
            },
        );
    }
}

/// Inline blame failing on line after line raises no notification and shows
/// no blame, but `Open Blame Details` states why. Falsified by the failure
/// arm raising a notification or by the detail action ignoring the reason.
#[test]
fn blame_failures_raise_nothing_until_the_details_are_asked_for() {
    let (mut app, backend) = blame_app(12);
    let reason = "git error: Failed to load the git configuration: The key \
                  \"extensions.objectFormat=sha512\" was invalid";
    for line in 0..10 {
        app.tabs[app.active]
            .editor
            .set_carets(&[LineCol::new(line, 0)]);
        app.request_live_blame();
        answer_blame(&mut app, &backend, Err(reason.to_string()));
    }
    assert_eq!(blame_commands(&backend).len(), 10, "one request per line");
    assert!(app.notifications.is_empty(), "no notification on failure");
    assert!(app.live_blame.is_none(), "no blame is shown");

    // The failed anchor is not retried while nothing moves.
    app.request_live_blame();
    assert_eq!(blame_commands(&backend).len(), 10);

    app.dispatch(Command::OpenBlameDetail);
    assert_eq!(
        last_message(&app).as_deref(),
        Some(format!("no blame: {reason}").as_str())
    );
}

/// A failure is logged once per distinct reason until a line is attributed
/// again, and forgotten then, so `Open Blame Details` stops citing it.
#[test]
fn a_blame_failure_is_kept_until_a_line_is_attributed() {
    let mut failure = BlameFailure::default();
    assert!(failure.record("a".to_string()), "a new reason is logged");
    assert!(!failure.record("a".to_string()), "a repeat is not");
    assert!(failure.record("b".to_string()));
    assert!(!failure.record("a".to_string()), "nor an earlier one");
    assert_eq!(failure.reason.as_deref(), Some("a"), "the latest is kept");

    let (mut app, backend) = blame_app(2);
    app.request_live_blame();
    answer_blame(&mut app, &backend, Err("unreadable".to_string()));
    assert!(app.blame_failure.reason.is_some());
    // Not even "no committed history" clears it; only an attribution does.
    app.tabs[app.active]
        .editor
        .set_carets(&[LineCol::new(1, 0)]);
    app.request_live_blame();
    answer_blame(&mut app, &backend, Ok(None));
    assert!(app.blame_failure.reason.is_some());
    app.tabs[app.active]
        .editor
        .set_carets(&[LineCol::new(0, 0)]);
    app.request_live_blame();
    answer_blame(&mut app, &backend, Ok(Some(BlameAttribution::Uncommitted)));
    assert!(app.blame_failure.reason.is_none());
    let tabs = app.tabs.len();
    app.dispatch(Command::OpenBlameDetail);
    assert_eq!(app.tabs.len(), tabs);
    assert!(app.notifications.is_empty(), "nothing to explain");
}

/// The session answers a blame for a version the buffer has moved past with
/// no attribution; that answer frees the one in-flight slot, so the newest
/// version is asked for at once rather than after the next status refresh.
#[test]
fn a_stale_blame_answer_requests_the_current_version() {
    let (mut app, backend) = blame_app(2);
    app.request_live_blame();
    let first = blame_commands(&backend);
    assert_eq!(first.len(), 1);
    if let TabKind::Code { buffer, .. } = &mut app.tabs[app.active].kind {
        let change = karet_core::Change::new(
            buffer.version(),
            vec![karet_core::TextEdit {
                range: karet_core::Range::default(),
                new_text: "x".to_string(),
            }],
        );
        let _ = std::sync::Arc::make_mut(buffer).apply_simple(&change);
    }
    answer_blame(&mut app, &backend, Ok(None));
    let requests = blame_commands(&backend);
    assert_eq!(requests.len(), 2, "the newest version is requested");
    assert!(requests[1].2 > first[0].2);
}

#[test]
fn mouse_cursor_motion_requests_inline_blame_without_typing() {
    let backend = Arc::new(RecordingBackend::new());
    let mut app = app();
    app.backend = Some(backend.clone());
    app.push_tab(text_tab("main.rs", "zero\none\ntwo\n"));
    app.keyboard.focus_editor();
    app.settings.git.blame = true;
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(9));
    }
    let area = Rect::new(0, 0, 40, 4);
    app.last_frame.panes = vec![content_frame(&app, area)];
    app.last_frame.focused_pane = Some(app.focus_pane());

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 3,
        row: 1,
        modifiers: KeyModifiers::NONE,
    });

    assert_eq!(app.tabs[app.active].editor.cursor().line, 1);
    let requests = blame_commands(&backend);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].3, 1);
}

#[test]
fn committed_blame_is_compact_muted_text_and_opens_commit_detail() {
    let mut app = app();
    app.live_blame = Some(LiveBlame {
        doc: DocumentId(7),
        version: 3,
        line: 4,
        attribution: Some(BlameAttribution::Commit(karet_core::BlameCommit {
            hash: "1234567890abcdef".to_string(),
            author: "Ada".to_string(),
            author_time: i64::MAX,
        })),
    });
    let text = app.live_blame.as_ref().and_then(LiveBlame::virtual_text);
    assert_eq!(
        text,
        Some(karet_core::VirtualText::end_of_line(
            4,
            "  Ada just now",
            ThemeRole::Muted,
            LiveBlame::BLAME_EOL_PRIORITY,
        ))
    );

    app.dispatch(Command::OpenBlameDetail);
    assert!(matches!(
        &app.tabs[app.active].kind,
        TabKind::CommitLoading { rev, .. } if rev == "1234567890abcdef"
    ));
}

#[test]
fn uncommitted_blame_is_informational_only() {
    let mut app = app();
    app.live_blame = Some(LiveBlame {
        doc: DocumentId(7),
        version: 3,
        line: 4,
        attribution: Some(BlameAttribution::Uncommitted),
    });
    assert_eq!(
        app.live_blame.as_ref().and_then(LiveBlame::text).as_deref(),
        Some("  Uncommitted changes")
    );
    let tabs = app.tabs.len();
    app.dispatch(Command::OpenBlameDetail);
    assert_eq!(app.tabs.len(), tabs);
}

#[test]
fn blame_requires_a_double_click_and_consumes_the_first_press() {
    let mut app = app();
    app.live_blame = Some(LiveBlame {
        doc: DocumentId(7),
        version: 3,
        line: 0,
        attribution: Some(BlameAttribution::Commit(karet_core::BlameCommit {
            hash: "abc123".to_string(),
            author: "Ada".to_string(),
            author_time: 0,
        })),
    });
    app.focused_frame_mut().blame_rect = Some(Rect::new(20, 5, 12, 1));
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 22,
        row: 5,
        modifiers: KeyModifiers::NONE,
    };
    let tabs = app.tabs.len();
    assert!(app.handle_blame_mouse(click));
    assert_eq!(app.tabs.len(), tabs, "a single click must not activate");
    assert!(!app.handle_blame_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        ..click
    }));
    assert_eq!(app.tabs.len(), tabs, "dragging must not activate");

    assert!(app.handle_blame_mouse(click));
    assert!(matches!(
        &app.tabs[app.active].kind,
        TabKind::CommitLoading { rev, .. } if rev == "abc123"
    ));
}

#[test]
fn the_blame_hit_region_is_the_painted_label_after_an_inlay_hint() {
    let mut app = app();
    app.push_tab(text_tab("main.rs", "let a\n"));
    app.keyboard.focus_editor();
    if let TabKind::Code { doc, .. } = &mut app.tabs[app.active].kind {
        *doc = Some(DocumentId(7));
    }
    app.docs.inlay_hints.insert(
        DocumentId(7),
        vec![karet_core::InlayHint::new(
            LineCol::new(0, 5),
            ": i32",
            karet_core::InlayHintKind::Type,
        )],
    );
    app.live_blame = Some(LiveBlame {
        doc: DocumentId(7),
        version: 0,
        line: 0,
        attribution: Some(BlameAttribution::Commit(karet_core::BlameCommit {
            hash: "abc123".to_string(),
            author: "Ada".to_string(),
            author_time: 0,
        })),
    });
    let painted = frame(&mut app, 100, 12);
    let Some(rect) = app.last_frame.blame_rect() else {
        unreachable!("the label is on screen");
    };
    let label: String = (rect.x..rect.right())
        .map(|x| painted[(x, rect.y)].symbol().to_owned())
        .collect();
    assert!(label.starts_with("  Ada"), "the region covers {label:?}");
    // The hint ends right before it, outside the region, which used to start
    // at the end-of-line caret cell -- on the hint's `:`.
    assert_eq!(painted[(rect.x.saturating_sub(1), rect.y)].symbol(), "2");
}

#[test]
fn a_single_click_on_the_blame_label_focuses_its_pane() {
    let mut app = app();
    app.keyboard.focus_sidebar();
    app.last_frame.panes = vec![content_frame(&app, Rect::new(0, 0, 40, 10))];
    app.focused_frame_mut().blame_rect = Some(Rect::new(20, 5, 12, 1));
    let tabs = app.tabs.len();
    assert!(app.handle_blame_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 22,
        row: 5,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(
        app.keyboard.focus(),
        Focus::Editor,
        "the click is not swallowed"
    );
    assert_eq!(app.tabs.len(), tabs, "and still does not activate");
}
