//! Inlay hints under the pointer and the toggle key: each label part is its
//! own hit region, resting on one shows its tooltip (resolved on demand),
//! Ctrl+click follows a part's location, and Toggle Inlay Hints flips them --
//! for the session, or only until the next key under an `…UnlessPressed`
//! setting.

use std::path::PathBuf;

use karet_core::InlayHint;
use karet_core::InlayHintKind;
use karet_core::InlayHintLabelPart;
use karet_core::LineCol;
use karet_core::Location;
use karet_core::Markup;
use karet_core::MarkupKind;
use karet_core::Range;
use karet_session::config::schema::InlayHintsEnabled;

use super::support::*;
use crate::app::*;

const DOC: DocumentId = DocumentId(9);

fn plain(value: &str) -> Markup {
    Markup {
        kind: MarkupKind::PlainText,
        value: value.to_owned(),
    }
}

fn part(value: &str) -> InlayHintLabelPart {
    InlayHintLabelPart {
        value: value.to_owned(),
        ..InlayHintLabelPart::default()
    }
}

/// A file a part can lead to, with three lines to land on.
fn target(name: &str) -> PathBuf {
    let dir = test_dir(name);
    write_file(&dir, "vec.rs", b"pub struct Vec;\nimpl Vec {}\nfn f() {}\n");
    dir.join("vec.rs")
}

fn at(path: &std::path::Path, line: u32, col: u32) -> Location {
    Location {
        path: path.to_path_buf(),
        range: Range {
            start: LineCol::new(line, col),
            end: LineCol::new(line, col),
        },
    }
}

/// `: Vec` after `let v` on the first line, split into `: ` and `Vec`.
fn split_hint() -> InlayHint {
    InlayHint {
        parts: vec![part(": "), part("Vec")],
        ..InlayHint::new(LineCol::new(0, 5), ": Vec", InlayHintKind::Type)
    }
}

/// An editor over a few lines, holding `hint`, painted once so its parts have
/// hit regions.
fn painted_app(hint: InlayHint) -> (std::sync::Arc<RecordingBackend>, App) {
    let (backend, mut app) = completion_app("let v\nlet w\nlet x\n", LineCol::new(2, 0));
    app.docs.inlay_hints.insert(DOC, vec![hint]);
    frame(&mut app, 100, 12);
    (backend, app)
}

/// The hit region of part `part` of the first hint.
fn part_hit(app: &App, part: usize) -> Option<InlayHintHit> {
    app.inlay_ui
        .hits
        .iter()
        .copied()
        .find(|hit| hit.hint == 0 && hit.part == part)
}

fn mouse(kind: MouseEventKind, (column, row): (u16, u16), modifiers: KeyModifiers) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers,
    }
}

fn rest_on(app: &mut App, hit: InlayHintHit) {
    app.handle_mouse(mouse(
        MouseEventKind::Moved,
        (hit.rect.x, hit.rect.y),
        KeyModifiers::NONE,
    ));
}

fn ctrl_click(app: &mut App, hit: InlayHintHit) {
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        (hit.rect.x, hit.rect.y),
        KeyModifiers::CONTROL,
    ));
}

/// The resolve requests a backend received, as `(id, hint)`.
fn resolve_requests(backend: &RecordingBackend) -> Vec<(RequestId, InlayHint)> {
    backend
        .sent
        .lock()
        .map(|sent| {
            sent.iter()
                .filter_map(|(id, command)| match command {
                    SessionCommand::Lsp(LspCommand::ResolveInlayHint { hint, .. }) => {
                        Some((*id, hint.clone()))
                    },
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The active tab's file and caret, once a tab the follow opened has filled.
fn landed(app: &mut App) -> (Option<PathBuf>, LineCol) {
    fill_reserved_tabs(app);
    let tab = &app.tabs[app.active];
    (
        tab.path().map(std::path::Path::to_path_buf),
        tab.editor.cursor(),
    )
}

#[test]
fn each_label_part_is_its_own_hit_region_in_paint_order() {
    let (_, app) = painted_app(split_hint());
    let (Some(colon), Some(ty)) = (part_hit(&app, 0), part_hit(&app, 1)) else {
        panic!("both parts are on screen: {:?}", app.inlay_ui.hits);
    };
    assert_eq!(colon.doc, DOC);
    assert_eq!((colon.rect.width, ty.rect.width), (2, 3));
    assert_eq!(ty.rect.x, colon.rect.right(), "the parts sit side by side");
    assert_eq!(ty.rect.y, colon.rect.y);
}

#[test]
fn resting_on_a_part_shows_its_tooltip_and_leaving_hides_it() {
    let hint = InlayHint {
        tooltip: Some(plain("the whole hint")),
        parts: vec![
            part(": "),
            InlayHintLabelPart {
                tooltip: Some(plain("struct Vec<T>")),
                ..part("Vec")
            },
        ],
        ..split_hint()
    };
    let (backend, mut app) = painted_app(hint);
    let ty = part_hit(&app, 1).expect("painted");
    rest_on(&mut app, ty);
    let tooltip = app.inlay_ui.tooltip.clone().expect("a tooltip");
    assert_eq!(tooltip.markup, plain("struct Vec<T>"));
    assert_eq!(tooltip.anchor, ty.rect);
    let screen = screen(&mut app, 100, 12).join("\n");
    assert!(screen.contains("struct Vec<T>"), "drawn:\n{screen}");

    let colon = part_hit(&app, 0).expect("painted");
    rest_on(&mut app, colon);
    assert_eq!(
        app.inlay_ui.tooltip.as_ref().map(|t| t.markup.clone()),
        Some(plain("the whole hint")),
        "a part without its own tooltip shows the hint's"
    );

    app.handle_mouse(mouse(MouseEventKind::Moved, (0, 11), KeyModifiers::NONE));
    assert_eq!(app.inlay_ui.tooltip, None);
    assert!(
        resolve_requests(&backend).is_empty(),
        "nothing was deferred, so nothing is resolved"
    );
}

#[test]
fn a_deferred_tooltip_is_resolved_on_hover_and_shown_when_it_arrives() {
    let hint = InlayHint {
        payload: Some("{\"data\":1}".to_owned()),
        ..split_hint()
    };
    let (backend, mut app) = painted_app(hint.clone());
    let ty = part_hit(&app, 1).expect("painted");
    rest_on(&mut app, ty);
    assert_eq!(app.inlay_ui.tooltip, None);
    // Moving within the same part asks once, not once per motion.
    rest_on(&mut app, ty);
    let requests = resolve_requests(&backend);
    assert_eq!(requests.len(), 1);
    let (id, asked) = requests[0].clone();
    assert_eq!(asked, hint, "the hint goes out with its payload");

    let mut resolved = hint;
    resolved.parts[1].tooltip = Some(plain("struct Vec<T>"));
    app.on_backend_event(
        Some(id),
        SessionEvent::InlayHintResolved {
            doc: DOC,
            hint: resolved,
        },
    );
    assert_eq!(
        app.inlay_ui.tooltip.as_ref().map(|t| t.markup.clone()),
        Some(plain("struct Vec<T>"))
    );
    assert_eq!(
        app.docs.inlay_hints[&DOC][0].payload, None,
        "a resolved hint is not resolved again"
    );
}

#[test]
fn a_late_resolve_for_a_hint_no_longer_hovered_shows_nothing() {
    let hint = InlayHint {
        payload: Some("{\"data\":1}".to_owned()),
        ..split_hint()
    };
    let (backend, mut app) = painted_app(hint.clone());
    let ty = part_hit(&app, 1).expect("painted");
    rest_on(&mut app, ty);
    let (id, _) = resolve_requests(&backend)[0].clone();
    app.handle_mouse(mouse(MouseEventKind::Moved, (0, 11), KeyModifiers::NONE));
    let resolved = InlayHint {
        tooltip: Some(plain("late")),
        ..hint
    };
    app.on_backend_event(
        Some(id),
        SessionEvent::InlayHintResolved {
            doc: DOC,
            hint: resolved,
        },
    );
    assert_eq!(app.inlay_ui.tooltip, None);
    // Still adopted: the next hover needs no round trip.
    assert_eq!(app.docs.inlay_hints[&DOC][0].tooltip, Some(plain("late")));
}

#[test]
fn ctrl_click_on_a_part_with_a_location_goes_there() {
    let vec = target("inlay-follow");
    let hint = InlayHint {
        parts: vec![
            part(": "),
            InlayHintLabelPart {
                location: Some(at(&vec, 1, 4)),
                ..part("Vec")
            },
        ],
        ..split_hint()
    };
    let (backend, mut app) = painted_app(hint);
    let ty = part_hit(&app, 1).expect("painted");
    ctrl_click(&mut app, ty);
    assert_eq!(landed(&mut app), (Some(vec.clone()), LineCol::new(1, 4)));
    assert!(resolve_requests(&backend).is_empty());
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

#[test]
fn ctrl_click_on_a_deferred_part_resolves_then_follows() {
    let hint = InlayHint {
        payload: Some("{\"data\":2}".to_owned()),
        ..split_hint()
    };
    let vec = target("inlay-resolve-follow");
    let (backend, mut app) = painted_app(hint.clone());
    let before = landed(&mut app);
    let ty = part_hit(&app, 1).expect("painted");
    ctrl_click(&mut app, ty);
    assert_eq!(landed(&mut app), before, "nothing to follow yet");
    let (id, _) = resolve_requests(&backend)
        .last()
        .cloned()
        .expect("a resolve request");

    let mut resolved = hint;
    resolved.parts[1].location = Some(at(&vec, 1, 2));
    app.on_backend_event(
        Some(id),
        SessionEvent::InlayHintResolved {
            doc: DOC,
            hint: resolved,
        },
    );
    assert_eq!(landed(&mut app), (Some(vec.clone()), LineCol::new(1, 2)));
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

/// A Ctrl+click whose answer is still in flight is followed even when the
/// pointer moves on to another deferred hint, whose hover asks too.
///
/// Falsified by: the hover's resolve replacing the pending follow, so the
/// click's answer no longer matches and is dropped.
#[test]
fn a_pending_follow_survives_hovering_another_deferred_hint() {
    let first = InlayHint {
        payload: Some("{\"data\":3}".to_owned()),
        ..split_hint()
    };
    let second = InlayHint {
        payload: Some("{\"data\":4}".to_owned()),
        ..InlayHint {
            position: LineCol::new(1, 5),
            ..split_hint()
        }
    };
    let vec = target("inlay-follow-then-hover");
    let (backend, mut app) = completion_app("let v\nlet w\nlet x\n", LineCol::new(2, 0));
    app.docs
        .inlay_hints
        .insert(DOC, vec![first.clone(), second]);
    frame(&mut app, 100, 12);
    let ty = part_hit(&app, 1).expect("painted");
    let other = app
        .inlay_ui
        .hits
        .iter()
        .copied()
        .find(|hit| hit.hint == 1 && hit.part == 1)
        .expect("painted");

    ctrl_click(&mut app, ty);
    let (follow_id, _) = resolve_requests(&backend)
        .last()
        .cloned()
        .expect("a resolve request");
    rest_on(&mut app, other);
    assert_eq!(
        resolve_requests(&backend).len(),
        2,
        "the hover asks about its own hint"
    );

    let mut resolved = first;
    resolved.parts[1].location = Some(at(&vec, 2, 3));
    app.on_backend_event(
        Some(follow_id),
        SessionEvent::InlayHintResolved {
            doc: DOC,
            hint: resolved,
        },
    );
    assert_eq!(landed(&mut app), (Some(vec.clone()), LineCol::new(2, 3)));
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

/// A plain click, or a Ctrl+click on a part that leads nowhere, is the
/// editor's: the hint does not swallow it.
#[test]
fn a_click_a_hint_cannot_serve_falls_through_to_the_editor() {
    let (_, mut app) = painted_app(split_hint());
    let ty = part_hit(&app, 1).expect("painted");
    let plain_click = mouse(
        MouseEventKind::Down(MouseButton::Left),
        (ty.rect.x, ty.rect.y),
        KeyModifiers::NONE,
    );
    assert!(!app.handle_inlay_hint_mouse(&plain_click));
    let ctrl = MouseEvent {
        modifiers: KeyModifiers::CONTROL,
        ..plain_click
    };
    assert!(!app.handle_inlay_hint_mouse(&ctrl));
}

/// `split_hint` with its `Vec` part already leading to `vec.rs`.
fn located_hint(vec: &std::path::Path) -> InlayHint {
    InlayHint {
        parts: vec![
            part(": "),
            InlayHintLabelPart {
                location: Some(at(vec, 1, 4)),
                ..part("Vec")
            },
        ],
        ..split_hint()
    }
}

fn ctrl_rest_on(app: &mut App, hit: InlayHintHit) {
    app.handle_mouse(mouse(
        MouseEventKind::Moved,
        (hit.rect.x, hit.rect.y),
        KeyModifiers::CONTROL,
    ));
}

/// Whether every cell of `hit`'s rect in `painted` is underlined.
fn underlined(painted: &ratatui::buffer::Buffer, hit: InlayHintHit) -> bool {
    (hit.rect.x..hit.rect.right()).all(|x| {
        painted[(x, hit.rect.y)]
            .modifier
            .contains(ratatui::style::Modifier::UNDERLINED)
    })
}

/// Whether any cell of `hit`'s rect in `painted` is underlined.
fn any_underlined(painted: &ratatui::buffer::Buffer, hit: InlayHintHit) -> bool {
    (hit.rect.x..hit.rect.right()).any(|x| {
        painted[(x, hit.rect.y)]
            .modifier
            .contains(ratatui::style::Modifier::UNDERLINED)
    })
}

/// Holding Ctrl over a part a click would follow shows it as a link: its
/// cells are underlined and the pointer becomes a hand. A part that leads
/// nowhere, or the same part without Ctrl, promises nothing.
///
/// Falsified by: `inlay_link_hovered` ignoring the location (the `: ` part
/// underlines) or the modifier (a plain hover underlines).
#[test]
fn ctrl_over_a_part_with_a_location_underlines_it_and_shows_a_pointer() {
    let vec = target("inlay-affordance");
    let (_, mut app) = painted_app(located_hint(&vec));
    app.caps.pointer_shapes = true;
    let (colon, ty) = (
        part_hit(&app, 0).expect("painted"),
        part_hit(&app, 1).expect("painted"),
    );

    ctrl_rest_on(&mut app, ty);
    assert_eq!(app.caps.pointer_shape, Some("pointer"));
    let painted = frame(&mut app, 100, 12);
    assert!(underlined(&painted, ty), "the type name is underlined");
    assert!(!any_underlined(&painted, colon), "only the part that leads");

    ctrl_rest_on(&mut app, colon);
    assert_eq!(app.caps.pointer_shape, None, "`: ` leads nowhere");
    let painted = frame(&mut app, 100, 12);
    assert!(!any_underlined(&painted, colon));
    assert!(!any_underlined(&painted, ty));

    rest_on(&mut app, ty);
    assert_eq!(app.caps.pointer_shape, None, "no Ctrl, no promise");
    let painted = frame(&mut app, 100, 12);
    assert!(!any_underlined(&painted, ty));
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

/// A part whose location the server deferred is underlined once the resolve
/// the hover sent brings it, while the pointer still rests there.
///
/// Falsified by: the hover resolving only for a missing tooltip, which this
/// hint has, so the location never arrives.
#[test]
fn a_deferred_part_is_underlined_once_its_location_arrives() {
    let vec = target("inlay-affordance-deferred");
    let hint = InlayHint {
        tooltip: Some(plain("the whole hint")),
        payload: Some("{\"data\":6}".to_owned()),
        ..split_hint()
    };
    let (backend, mut app) = painted_app(hint.clone());
    let ty = part_hit(&app, 1).expect("painted");
    ctrl_rest_on(&mut app, ty);
    let painted = frame(&mut app, 100, 12);
    assert!(!any_underlined(&painted, ty), "nothing promised yet");
    let (id, _) = resolve_requests(&backend)
        .last()
        .cloned()
        .expect("the hover asks for the location");

    let mut resolved = hint;
    resolved.parts[1].location = Some(at(&vec, 1, 4));
    app.on_backend_event(
        Some(id),
        SessionEvent::InlayHintResolved {
            doc: DOC,
            hint: resolved,
        },
    );
    let painted = frame(&mut app, 100, 12);
    assert!(underlined(&painted, ty));
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

/// Type `text` at the caret, through the same path a keystroke takes.
fn type_text(app: &mut App, text: &str) {
    app.submit_edit(|caret, selection, _, base| {
        Some(karet_editor::editing::insert(caret, selection, base, text))
    });
}

/// The inlay-hint requests a backend received.
fn inlay_request_ids(backend: &RecordingBackend) -> Vec<RequestId> {
    backend
        .sent
        .lock()
        .map(|sent| {
            sent.iter()
                .filter_map(|(id, command)| {
                    matches!(command, SessionCommand::Lsp(LspCommand::InlayHints { .. }))
                        .then_some(*id)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// An app holding `hint` as answered for the current buffer, then edited on
/// a later line: the held set is carried across, and the buffer has moved
/// past what it was answered for.
fn edited_after_paint(hint: InlayHint) -> (std::sync::Arc<RecordingBackend>, App) {
    let (backend, mut app) = painted_app(hint);
    let version = app.buffer_version(DOC).unwrap_or_default();
    app.docs.inlay_version.insert(DOC, version);
    app.docs.inlay_answered.insert(DOC, version);
    type_text(&mut app, "x");
    assert!(app.inlay_hints_stale(DOC));
    (backend, app)
}

/// Ask for the fresh set once the edits have paused, and answer it with
/// `hints`.
fn adopt_fresh(app: &mut App, backend: &RecordingBackend, hints: Vec<InlayHint>) {
    let quiet = std::time::Instant::now()
        + karet_session::LSP_CHANGE_DEBOUNCE
        + std::time::Duration::from_secs(1);
    app.request_inlay_hints_at(quiet);
    let id = inlay_request_ids(backend)
        .last()
        .copied()
        .expect("the pause asks for a fresh set");
    let version = app.buffer_version(DOC).unwrap_or_default();
    app.on_inlay_hints(Some(id), DOC, version, hints);
}

/// Right after an edit, the held set's payloads are keyed to text the server
/// no longer has: neither a hover nor a Ctrl+click resolves from it. The
/// click waits, and the matching hint of the fresh set is resolved and
/// followed with no second click.
///
/// Falsified by: resolving from the stale set (a request goes out with the
/// old payload), or not following the deferred click on adoption.
#[test]
fn a_ctrl_click_after_an_edit_follows_the_fresh_hint() {
    let vec = target("inlay-follow-after-edit");
    let stale = InlayHint {
        payload: Some("{\"data\":\"old\"}".to_owned()),
        ..split_hint()
    };
    let (backend, mut app) = edited_after_paint(stale.clone());
    let ty = part_hit(&app, 1).expect("painted");
    rest_on(&mut app, ty);
    ctrl_click(&mut app, ty);
    assert!(
        resolve_requests(&backend).is_empty(),
        "a stale payload is never sent"
    );

    let fresh = InlayHint {
        payload: Some("{\"data\":\"new\"}".to_owned()),
        ..stale
    };
    adopt_fresh(&mut app, &backend, vec![fresh.clone()]);
    let requests = resolve_requests(&backend);
    assert_eq!(requests.len(), 1, "the fresh hint is resolved");
    let (id, asked) = requests[0].clone();
    assert_eq!(asked.payload, fresh.payload);

    let mut resolved = fresh;
    resolved.parts[1].location = Some(at(&vec, 2, 3));
    app.on_backend_event(
        Some(id),
        SessionEvent::InlayHintResolved {
            doc: DOC,
            hint: resolved,
        },
    );
    assert_eq!(landed(&mut app), (Some(vec.clone()), LineCol::new(2, 3)));
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

/// A fresh set that already carries the location is followed at once; one
/// without the clicked hint follows nothing, silently.
#[test]
fn a_deferred_click_follows_a_located_fresh_hint_and_drops_a_missing_one() {
    let vec = target("inlay-follow-fresh-located");
    let stale = InlayHint {
        payload: Some("{\"data\":\"old\"}".to_owned()),
        ..split_hint()
    };
    let (backend, mut app) = edited_after_paint(stale.clone());
    let ty = part_hit(&app, 1).expect("painted");
    ctrl_click(&mut app, ty);
    adopt_fresh(&mut app, &backend, vec![located_hint(&vec)]);
    assert!(resolve_requests(&backend).is_empty());
    assert_eq!(landed(&mut app), (Some(vec.clone()), LineCol::new(1, 4)));
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));

    let (backend, mut app) = edited_after_paint(stale);
    let before = landed(&mut app);
    let ty = part_hit(&app, 1).expect("painted");
    ctrl_click(&mut app, ty);
    let elsewhere = InlayHint {
        position: LineCol::new(1, 5),
        ..split_hint()
    };
    adopt_fresh(&mut app, &backend, vec![elsewhere]);
    assert!(resolve_requests(&backend).is_empty());
    assert_eq!(landed(&mut app), before, "nothing to follow");
    assert_eq!(app.inlay_ui.deferred, None);
}

/// With one document in two splits, Ctrl+click on a hint in the split that
/// is not focused focuses it and goes where the part leads.
///
/// Falsified by: recording hit regions for the focused split only, so the
/// click misses and falls through to the editor.
#[test]
fn ctrl_click_on_a_hint_in_an_unfocused_split_focuses_it_and_follows() {
    let vec = target("inlay-follow-split");
    let (_, mut app) = painted_app(located_hint(&vec));
    let first = app.focus_pane();
    app.split_focused(karet_widgets::SplitDir::Right);
    frame(&mut app, 100, 12);
    assert_ne!(app.focus_pane(), first);
    let Some(&(pane, hit)) = app
        .inlay_ui
        .background_hits
        .iter()
        .find(|(_, hit)| hit.hint == 0 && hit.part == 1)
    else {
        panic!("the unfocused split's hint is recorded");
    };
    assert_eq!(pane, first);

    ctrl_click(&mut app, hit);
    assert_eq!(app.focus_pane(), first, "the clicked split takes focus");
    assert_eq!(landed(&mut app), (Some(vec.clone()), LineCol::new(1, 4)));
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

/// A set adopted while Ctrl rests on a part can hold another hint at the
/// hovered index, painted elsewhere: the underline and the pointer's promise
/// stay with the cells under the pointer, not with the index.
///
/// Falsified by: matching the hovered part to this frame's hits by
/// `(doc, hint, part)` alone, which underlines the new hint on another line.
#[test]
fn an_adopted_set_moves_no_underline_to_another_hint_at_the_hovered_index() {
    let vec = target("inlay-affordance-adopted");
    let (backend, mut app) = painted_app(located_hint(&vec));
    let ty = part_hit(&app, 1).expect("painted");
    ctrl_rest_on(&mut app, ty);
    assert!(underlined(&frame(&mut app, 100, 12), ty));

    let elsewhere = InlayHint {
        position: LineCol::new(1, 5),
        ..located_hint(&vec)
    };
    adopt_fresh(&mut app, &backend, vec![elsewhere]);
    let painted = frame(&mut app, 100, 12);
    let moved = part_hit(&app, 1).expect("painted");
    assert_ne!(moved.rect, ty.rect, "the new hint is on another line");
    assert!(!any_underlined(&painted, moved), "the pointer is not on it");
    assert_eq!(app.inlay_link_hovered(), None);
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

/// A Ctrl+click waiting for the fresh set holds only until the user does
/// something newer -- a key, another press, hiding the hints -- so the fresh
/// set's arrival never moves the caret away from what came after.
///
/// Falsified by: removing the drop from `begin_inlay_key`, from the press in
/// `update_inlay_hover`, or from `apply_inlay_visibility`: the fresh located
/// hint is then followed.
#[test]
fn a_key_a_press_or_hiding_hints_drops_a_waiting_click() {
    /// Something the user does while the click waits, given the clicked part.
    type Interruption = fn(&mut App, InlayHintHit);
    let vec = target("inlay-deferred-dropped");
    let stale = InlayHint {
        payload: Some("{\"data\":\"old\"}".to_owned()),
        ..split_hint()
    };
    let interruptions: [(&str, Interruption); 3] = [
        ("a key", |app, _| {
            press(app, KeyCode::Esc, KeyModifiers::NONE)
        }),
        ("a press", |app, ty| {
            app.handle_mouse(mouse(
                MouseEventKind::Down(MouseButton::Left),
                (ty.rect.x, ty.rect.y),
                KeyModifiers::NONE,
            ));
        }),
        ("hiding hints", |app, _| {
            app.toggle_inlay_hints();
            app.toggle_inlay_hints();
        }),
    ];
    for (what, interrupt) in interruptions {
        let (backend, mut app) = edited_after_paint(stale.clone());
        let ty = part_hit(&app, 1).expect("painted");
        ctrl_click(&mut app, ty);
        assert!(app.inlay_ui.deferred.is_some(), "the click waits");
        interrupt(&mut app, ty);
        assert_eq!(app.inlay_ui.deferred, None, "{what} drops it");
        adopt_fresh(&mut app, &backend, vec![located_hint(&vec)]);
        assert_ne!(landed(&mut app).0, Some(vec.clone()), "{what}: no follow");
    }
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));
}

/// Replace `selection` (or insert at `caret`) with `text`, as a keystroke
/// would, wherever the caret is.
fn edit_at(app: &mut App, caret: LineCol, selection: Option<Range>, text: &str) {
    app.submit_edit(|_, _, _, base| {
        Some(karet_editor::editing::insert(caret, selection, base, text))
    });
}

/// A waiting click names its hint by position, carried across what is typed
/// while it waits; an edit that removes the hint's anchor drops the click.
///
/// Falsified by: `shift_inlay_hints` leaving the waiting position alone (the
/// fresh hint, pushed along by the typing, no longer matches it) or keeping
/// it once its anchor is gone.
#[test]
fn a_waiting_click_moves_with_later_edits_and_goes_with_its_anchor() {
    let vec = target("inlay-deferred-shifted");
    let stale = InlayHint {
        payload: Some("{\"data\":\"old\"}".to_owned()),
        ..split_hint()
    };
    let (backend, mut app) = edited_after_paint(stale.clone());
    let ty = part_hit(&app, 1).expect("painted");
    ctrl_click(&mut app, ty);
    edit_at(&mut app, LineCol::new(0, 0), None, "ab");
    let waiting = app.inlay_ui.deferred.as_ref().map(|d| d.position);
    assert_eq!(waiting, Some(LineCol::new(0, 7)), "pushed along");
    let pushed = InlayHint {
        position: LineCol::new(0, 7),
        ..located_hint(&vec)
    };
    adopt_fresh(&mut app, &backend, vec![pushed]);
    assert_eq!(landed(&mut app), (Some(vec.clone()), LineCol::new(1, 4)));
    let _ = std::fs::remove_dir_all(vec.parent().unwrap_or(&vec));

    let (_, mut app) = edited_after_paint(stale);
    let ty = part_hit(&app, 1).expect("painted");
    ctrl_click(&mut app, ty);
    let around_anchor = Range {
        start: LineCol::new(0, 4),
        end: LineCol::new(1, 0),
    };
    edit_at(&mut app, around_anchor.start, Some(around_anchor), "");
    assert_eq!(app.inlay_ui.deferred, None, "its anchor is gone");
}

fn press(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    app.handle_key(KeyEvent::new(code, modifiers));
}

/// The bound chord, Ctrl+K Ctrl+T.
fn toggle_key(app: &mut App) {
    press(app, KeyCode::Char('k'), KeyModifiers::CONTROL);
    press(app, KeyCode::Char('t'), KeyModifiers::CONTROL);
}

#[test]
fn the_toggle_key_hides_hints_until_pressed_again() {
    let (_, mut app) = painted_app(split_hint());
    assert!(app.inlay_hints_visible());
    toggle_key(&mut app);
    assert!(!app.inlay_hints_visible());
    assert!(
        app.docs.inlay_hints.is_empty(),
        "hidden hints are dropped, not left painted"
    );
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert!(
        !app.inlay_hints_visible(),
        "a plain toggle outlasts other keys"
    );
    toggle_key(&mut app);
    assert!(app.inlay_hints_visible());
}

#[test]
fn the_palette_offers_toggle_inlay_hints() {
    assert_eq!(Command::ToggleInlayHints.label(), "Toggle Inlay Hints");
    assert_eq!(
        crate::command::resolve_named("Toggle Inlay Hints"),
        Ok(Command::ToggleInlayHints)
    );
}

/// `onUnlessPressed`: the toggle key hides them, and the next key brings
/// them back -- a terminal's stand-in for "while held".
#[test]
fn an_unless_pressed_mode_flips_only_until_the_next_key() {
    let (_, mut app) = painted_app(split_hint());
    app.settings.editor.inlay_hints.enabled = InlayHintsEnabled::OnUnlessPressed;
    toggle_key(&mut app);
    assert!(
        !app.inlay_hints_visible(),
        "the key that toggled keeps its flip"
    );
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert!(app.inlay_hints_visible());

    app.settings.editor.inlay_hints.enabled = InlayHintsEnabled::OffUnlessPressed;
    app.apply_inlay_visibility();
    assert!(!app.inlay_hints_visible());
    toggle_key(&mut app);
    assert!(app.inlay_hints_visible());
    press(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert!(!app.inlay_hints_visible());
}

/// Changing the setting is the user's latest word and ends a toggle made
/// against the old one.
#[test]
fn a_changed_setting_ends_the_toggle() {
    let (_, mut app) = painted_app(split_hint());
    toggle_key(&mut app);
    assert!(!app.inlay_hints_visible());
    let mut settings = app.settings.clone();
    settings.editor.inlay_hints.enabled = InlayHintsEnabled::OnUnlessPressed;
    app.on_backend_event(
        None,
        SessionEvent::ConfigChanged {
            report: Box::new(karet_session::LoadedConfig::from_settings(settings)),
        },
    );
    assert!(app.inlay_hints_visible());
}

#[test]
fn each_kind_paints_in_its_own_color() {
    let (_, mut app) = completion_app("f(a)\nlet v\n", LineCol::new(1, 0));
    app.docs.inlay_hints.insert(
        DOC,
        vec![
            InlayHint::new(LineCol::new(0, 2), "x:", InlayHintKind::Parameter),
            InlayHint::new(LineCol::new(1, 5), ": u8", InlayHintKind::Type),
        ],
    );
    let painted = frame(&mut app, 100, 12);
    let fg = |hit: &InlayHintHit| painted[(hit.rect.x, hit.rect.y)].fg;
    let hits = app.inlay_ui.hits.clone();
    let param = hits.iter().find(|hit| hit.hint == 0).expect("painted");
    let ty = hits.iter().find(|hit| hit.hint == 1).expect("painted");
    let theme = &app.theme;
    assert_eq!(
        fg(param),
        theme
            .role(karet_core::ThemeRole::InlayHintParameter)
            .to_ratatui()
    );
    assert_eq!(
        fg(ty),
        theme
            .role(karet_core::ThemeRole::InlayHintType)
            .to_ratatui()
    );
}
