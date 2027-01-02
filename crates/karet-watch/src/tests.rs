use std::fs;
use std::sync::Mutex;
use std::time::Instant;

use tempfile::TempDir;

use super::*;

/// Native watcher backends are process-global on some platforms, so the
/// integration-style watcher tests must not compete for one event stream.
static WATCH_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn ignores_build_and_vcs_dirs() {
    assert!(is_ignored(Path::new("/repo/target/debug/x")));
    assert!(is_ignored(Path::new("/repo/.git/HEAD")));
    assert!(is_ignored(Path::new("/repo/node_modules/p/i.js")));
    assert!(!is_ignored(Path::new("/repo/src/main.rs")));
}

#[test]
fn convert_maps_kinds_and_filters_ignored() {
    use notify::event::CreateKind;
    let src = vec![PathBuf::from("/r/src/a.rs")];
    let roots = vec![PathBuf::from("/r")];
    let exact = BTreeSet::new();
    let got = convert(
        EventKind::Create(CreateKind::File),
        &src,
        &roots,
        &[],
        &exact,
    );
    assert!(got.is_some());
    if let Some(got) = got {
        assert_eq!(got.kind, FsEventKind::Created);
        assert_eq!(got.paths, src);
    }

    // An event only touching an ignored path is dropped entirely.
    let ignored = vec![PathBuf::from("/r/target/a")];
    assert!(
        convert(
            EventKind::Create(CreateKind::File),
            &ignored,
            &roots,
            &[],
            &exact,
        )
        .is_none()
    );

    // An ignored directory itself appearing is surfaced, so the listing that
    // holds it gains the entry; only what lies inside it is dropped.
    let made = vec![PathBuf::from("/r/target")];
    assert!(
        convert(
            EventKind::Create(CreateKind::Folder),
            &made,
            &roots,
            &[],
            &exact,
        )
        .is_some_and(|event| event.paths == made)
    );

    // Access events are not changes.
    assert!(
        convert(
            EventKind::Access(notify::event::AccessKind::Read),
            &src,
            &roots,
            &[],
            &exact,
        )
        .is_none()
    );
}

#[test]
fn convert_maps_remove_rename_and_modify() {
    use notify::event::DataChange;
    use notify::event::MetadataKind;
    use notify::event::RemoveKind;
    use notify::event::RenameMode;
    let roots = vec![PathBuf::from("/r")];
    let exact = BTreeSet::new();
    let a = PathBuf::from("/r/src/a.rs");
    let b = PathBuf::from("/r/src/b.rs");
    let kind_of = |kind: EventKind, paths: &[PathBuf]| {
        convert(kind, paths, &roots, &[], &exact).map(|e| (e.kind, e.paths))
    };

    assert_eq!(
        kind_of(
            EventKind::Remove(RemoveKind::File),
            std::slice::from_ref(&a)
        ),
        Some((FsEventKind::Removed, vec![a.clone()]))
    );
    // A rename carries both locations, old then new.
    let both = [a.clone(), b.clone()];
    assert_eq!(
        kind_of(EventKind::Modify(ModifyKind::Name(RenameMode::Both)), &both),
        Some((FsEventKind::Renamed, both.to_vec()))
    );
    for modify in [
        ModifyKind::Data(DataChange::Content),
        ModifyKind::Metadata(MetadataKind::Permissions),
        ModifyKind::Any,
    ] {
        assert_eq!(
            kind_of(EventKind::Modify(modify), std::slice::from_ref(&a)),
            Some((FsEventKind::Modified, vec![a.clone()])),
            "{modify:?}"
        );
    }
    // Catch-alls carry no change worth surfacing.
    assert_eq!(kind_of(EventKind::Any, std::slice::from_ref(&a)), None);
    assert_eq!(kind_of(EventKind::Other, std::slice::from_ref(&a)), None);
    // A rename out of an ignored dir keeps only the surfaced side.
    let mixed = [PathBuf::from("/r/target/a.rs"), b.clone()];
    assert_eq!(
        kind_of(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &mixed
        ),
        Some((FsEventKind::Renamed, vec![b]))
    );
}

/// notify may report a watched path through its canonical spelling (macOS's
/// `/private/var` for `/var`); events must come back under the caller's root.
#[cfg(unix)]
#[test]
fn convert_reports_paths_under_a_symlinked_root() -> Result<(), Box<dyn std::error::Error>> {
    use notify::event::CreateKind;
    let scratch = TempDir::new()?;
    let real = scratch.path().join("real");
    fs::create_dir_all(real.join("src"))?;
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&real, &link)?;

    let reported = vec![fs::canonicalize(&real)?.join("src/a.rs")];
    let got = convert(
        EventKind::Create(CreateKind::File),
        &reported,
        std::slice::from_ref(&link),
        &[],
        &BTreeSet::new(),
    );
    assert_eq!(got.map(|e| e.paths), Some(vec![link.join("src/a.rs")]));
    Ok(())
}

/// The symlink case macOS hits by default (`/var` → `/private/var`), made
/// deterministic on any unix: an exact path named through a symlinked directory
/// — for a file that does not exist yet, so only its nearest existing ancestor
/// can be canonicalized — still matches the canonical spelling notify reports,
/// and the event comes back in the caller's spelling.
#[cfg(unix)]
#[test]
fn exact_path_through_a_symlink_matches_its_canonical_spelling()
-> Result<(), Box<dyn std::error::Error>> {
    use notify::event::CreateKind;
    let scratch = TempDir::new()?;
    let real = scratch.path().join("private-var");
    fs::create_dir_all(&real)?;
    let link = scratch.path().join("var");
    std::os::unix::fs::symlink(&real, &link)?;

    let exact_path = link.join("cfg/setting.jsonc");
    let canonical = fs::canonicalize(&real)?.join("cfg/setting.jsonc");
    assert_ne!(exact_path, canonical);
    assert_eq!(normalize_path(&exact_path), canonical);
    assert!(same_path(&canonical, &exact_path));
    assert!(path_is_within(&canonical, &link));
    // A sibling outside the symlinked directory is not the same path.
    assert!(!same_path(
        &scratch.path().join("cfg/setting.jsonc"),
        &exact_path
    ));

    let exact = BTreeSet::from([exact_path.clone()]);
    assert!(keep_path(&canonical, &[], &[], &exact));
    let got = convert(
        EventKind::Create(CreateKind::File),
        std::slice::from_ref(&canonical),
        &[],
        &[],
        &exact,
    );
    assert_eq!(got.map(|e| e.paths), Some(vec![exact_path]));
    Ok(())
}

#[test]
fn only_watch_exhaustion_falls_back_to_polling() {
    assert_eq!(
        native_watch_fallback(&ErrorKind::MaxFilesWatch),
        WatchFallback::Poll
    );
    for kind in [
        ErrorKind::Generic("boom".to_owned()),
        ErrorKind::Io(std::io::Error::other("io")),
        ErrorKind::PathNotFound,
        ErrorKind::WatchNotFound,
    ] {
        assert_eq!(
            native_watch_fallback(&kind),
            WatchFallback::Skip,
            "{kind:?}"
        );
    }
}

#[test]
fn only_the_first_polled_dir_reports_degradation() {
    let mut state = WatchState::default();
    let first = state.record_polled(PathBuf::from("/r/a"));
    assert_eq!(
        first.map(|e| (e.kind, e.paths)),
        Some((FsEventKind::WatchDegraded, vec![PathBuf::from("/r/a")]))
    );
    assert!(state.record_polled(PathBuf::from("/r/b")).is_none());
    assert_eq!(
        state.polled,
        BTreeSet::from([PathBuf::from("/r/a"), PathBuf::from("/r/b")])
    );
}

#[test]
fn exact_path_bypasses_workspace_and_hidden_filters() {
    let exact_path = PathBuf::from("/outside/.karet/setting.jsonc");
    let exact = BTreeSet::from([exact_path.clone()]);
    assert!(keep_path(&exact_path, &[], &[], &exact));
    assert!(!keep_path(
        Path::new("/outside/.karet/other.jsonc"),
        &[],
        &[],
        &exact
    ));
}

#[test]
fn git_meta_allowlist() {
    // Kept: the index, HEAD family, and refs.
    assert!(is_interesting_git_meta(Path::new("index")));
    assert!(is_interesting_git_meta(Path::new("HEAD")));
    assert!(is_interesting_git_meta(Path::new("packed-refs")));
    assert!(is_interesting_git_meta(Path::new("MERGE_HEAD")));
    assert!(is_interesting_git_meta(Path::new("refs/heads/main")));
    // Dropped: lock files, the object/log trees, and scratch files.
    assert!(!is_interesting_git_meta(Path::new("index.lock")));
    assert!(!is_interesting_git_meta(Path::new("objects/ab/cdef")));
    assert!(!is_interesting_git_meta(Path::new("logs/HEAD")));
    assert!(!is_interesting_git_meta(Path::new("FETCH_HEAD")));
    assert!(!is_interesting_git_meta(Path::new("COMMIT_EDITMSG")));
}

#[test]
fn keep_path_applies_git_allowlist_under_git_dir() {
    let roots = vec![PathBuf::from("/repo")];
    let git_dirs = vec![PathBuf::from("/repo/.git")];
    let exact = BTreeSet::new();
    // Inside the git dir: only allowlisted metadata survives.
    assert!(keep_path(
        Path::new("/repo/.git/index"),
        &roots,
        &git_dirs,
        &exact
    ));
    assert!(keep_path(
        Path::new("/repo/.git/refs/heads/main"),
        &roots,
        &git_dirs,
        &exact
    ));
    assert!(!keep_path(
        Path::new("/repo/.git/objects/ab/cd"),
        &roots,
        &git_dirs,
        &exact
    ));
    assert!(!keep_path(
        Path::new("/repo/.git/index.lock"),
        &roots,
        &git_dirs,
        &exact
    ));
    // Outside the git dir: the usual ignore rules apply.
    assert!(keep_path(
        Path::new("/repo/src/main.rs"),
        &roots,
        &git_dirs,
        &exact
    ));
    assert!(!keep_path(
        Path::new("/repo/target/x"),
        &roots,
        &git_dirs,
        &exact
    ));
    // With no git dirs tracked, `.git` is dropped wholesale as before.
    assert!(!keep_path(
        Path::new("/repo/.git/index"),
        &roots,
        &[],
        &exact
    ));
}

#[test]
fn keep_path_handles_worktree_git_dirs() {
    let roots = vec![PathBuf::from("/main")];
    // The per-worktree git dir (longest) is listed before the common dir.
    let git_dirs = vec![
        PathBuf::from("/main/.git/worktrees/wt"),
        PathBuf::from("/main/.git"),
    ];
    let exact = BTreeSet::new();
    assert!(keep_path(
        Path::new("/main/.git/worktrees/wt/index"),
        &roots,
        &git_dirs,
        &exact
    ));
    assert!(keep_path(
        Path::new("/main/.git/worktrees/wt/HEAD"),
        &roots,
        &git_dirs,
        &exact
    ));
    assert!(keep_path(
        Path::new("/main/.git/refs/heads/main"),
        &roots,
        &git_dirs,
        &exact
    ));
    assert!(!keep_path(
        Path::new("/main/.git/worktrees/wt/ORIG_HEAD.lock"),
        &roots,
        &git_dirs,
        &exact
    ));
}

#[test]
fn error_displays() {
    assert_eq!(
        WatchError::Backend("nope".to_string()).to_string(),
        "filesystem watch error: nope"
    );
}

#[test]
fn enumerate_dirs_skips_ignored_and_gitignored_but_not_dot_dirs()
-> Result<(), Box<dyn std::error::Error>> {
    let root = TempDir::new()?;
    let root = root.path();
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("node_modules/x"))?;
    fs::create_dir_all(root.join("target/debug"))?;
    fs::create_dir_all(root.join(".github/workflows"))?;
    fs::create_dir_all(root.join(".git/objects"))?;
    fs::create_dir_all(root.join("build"))?;
    fs::write(root.join(".gitignore"), "build/\n")?;

    let dirs = enumerate_dirs(root);
    assert!(dirs.contains(&root.to_path_buf()));
    assert!(dirs.contains(&root.join("src")));
    assert!(
        !dirs
            .iter()
            .any(|d| d.starts_with(root.join("node_modules")))
    );
    assert!(!dirs.iter().any(|d| d.starts_with(root.join("target"))));
    assert!(dirs.contains(&root.join(".github/workflows")));
    assert!(!dirs.iter().any(|d| d.starts_with(root.join(".git"))));
    assert!(!dirs.contains(&root.join("build")));
    Ok(())
}

#[test]
fn remove_watched_under_prunes_descendants_only() {
    let mut watched = BTreeSet::from([
        PathBuf::from("/repo"),
        PathBuf::from("/repo/src"),
        PathBuf::from("/repo/src/nested"),
        PathBuf::from("/repo2/src"),
    ]);

    let removed = remove_watched_under(&mut watched, Path::new("/repo/src"));

    assert_eq!(
        removed,
        vec![
            PathBuf::from("/repo/src"),
            PathBuf::from("/repo/src/nested"),
        ]
    );
    assert!(watched.contains(Path::new("/repo")));
    assert!(watched.contains(Path::new("/repo2/src")));
    assert!(!watched.contains(Path::new("/repo/src")));
}

/// Poll `rx` until an event matching `pred` arrives or `deadline` elapses.
fn wait_for_event(
    rx: &mut UnboundedReceiver<FsEvent>,
    deadline: Duration,
    pred: impl Fn(&FsEvent) -> bool,
) -> bool {
    let start = Instant::now();
    while start.elapsed() < deadline {
        match rx.try_recv() {
            Ok(event) if pred(&event) => return true,
            Ok(_) => {},
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    false
}

#[test]
fn watcher_surfaces_nested_source_file() -> Result<(), Box<dyn std::error::Error>> {
    let _guard = WATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = TempDir::new()?;
    let deep = root.path().join("src/deep");
    fs::create_dir_all(&deep)?;

    let (_watcher, mut rx) = Watcher::spawn(&[root.path().to_path_buf()], &[])?;
    // Let the background worker finish registering watches.
    std::thread::sleep(Duration::from_secs(1));

    let file = deep.join("new.rs");
    fs::write(&file, "fn main() {}")?;

    assert!(wait_for_event(&mut rx, Duration::from_secs(5), |e| {
        e.kind == FsEventKind::Created && e.paths.contains(&file)
    }));
    Ok(())
}

#[test]
fn watcher_covers_dynamically_created_dir() -> Result<(), Box<dyn std::error::Error>> {
    let _guard = WATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = TempDir::new()?;
    fs::create_dir_all(root.path().join("src"))?;

    let (_watcher, mut rx) = Watcher::spawn(&[root.path().to_path_buf()], &[])?;
    std::thread::sleep(Duration::from_secs(1));

    let sub = root.path().join("src/added/sub");
    fs::create_dir_all(&sub)?;
    // Give the worker a moment to notice the new directory and watch it before a
    // file lands inside it.
    std::thread::sleep(Duration::from_secs(1));
    let file = sub.join("f.rs");
    fs::write(&file, "fn main() {}")?;

    assert!(wait_for_event(&mut rx, Duration::from_secs(10), |e| {
        e.paths.contains(&file)
    }));
    Ok(())
}

#[test]
fn watcher_surfaces_exact_hidden_file_outside_roots() -> Result<(), Box<dyn std::error::Error>> {
    let _guard = WATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = TempDir::new()?;
    let config_dir = root.path().join(".karet");
    fs::create_dir_all(&config_dir)?;
    let config = config_dir.join("setting.jsonc");
    fs::write(&config, "{}")?;

    let (_watcher, mut rx) = Watcher::spawn_with_paths(&[], &[], std::slice::from_ref(&config))?;
    std::thread::sleep(Duration::from_secs(1));
    fs::write(&config, r#"{ "editor": {} }"#)?;

    assert!(wait_for_event(&mut rx, Duration::from_secs(5), |e| {
        e.paths.contains(&config)
    }));
    Ok(())
}

#[test]
fn watcher_follows_missing_exact_path_and_atomic_replace() -> Result<(), Box<dyn std::error::Error>>
{
    let _guard = WATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = TempDir::new()?;
    let config_dir = root.path().join("config/karet");
    let config = config_dir.join("setting.jsonc");

    let (_watcher, mut rx) = Watcher::spawn_with_paths(&[], &[], std::slice::from_ref(&config))?;
    std::thread::sleep(Duration::from_secs(1));

    fs::create_dir_all(&config_dir)?;
    std::thread::sleep(Duration::from_millis(500));
    let unrelated = config_dir.join("other.jsonc");
    fs::write(&unrelated, "{}")?;
    assert!(!wait_for_event(&mut rx, Duration::from_millis(600), |e| e
        .paths
        .contains(&unrelated)));

    let temporary = config_dir.join("setting.jsonc.tmp");
    fs::write(&temporary, r#"{ "editor": { "tabSize": 2 } }"#)?;
    fs::rename(&temporary, &config)?;
    assert!(wait_for_event(&mut rx, Duration::from_secs(5), |e| {
        e.paths.contains(&config)
    }));
    Ok(())
}

#[test]
fn watcher_filters_build_dirs() -> Result<(), Box<dyn std::error::Error>> {
    let _guard = WATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = TempDir::new()?;
    fs::create_dir_all(root.path().join("target"))?;
    fs::create_dir_all(root.path().join("node_modules"))?;

    let (_watcher, mut rx) = Watcher::spawn(&[root.path().to_path_buf()], &[])?;
    std::thread::sleep(Duration::from_secs(1));

    let pruned = [root.path().join("target"), root.path().join("node_modules")];
    fs::write(pruned[0].join("x"), "x")?;
    fs::write(pruned[1].join("y"), "y")?;
    // Positive control: a live watcher must still surface a kept file written
    // after the pruned ones, and nothing pruned may arrive before it.
    let kept = root.path().join("kept.rs");
    fs::write(&kept, "fn main() {}")?;

    assert!(wait_for_event(&mut rx, Duration::from_secs(5), |e| {
        assert!(
            !e.paths
                .iter()
                .any(|p| pruned.iter().any(|dir| p.starts_with(dir))),
            "pruned path surfaced: {e:?}"
        );
        e.paths.contains(&kept)
    }));
    Ok(())
}

#[test]
fn watcher_surfaces_git_ref_updates_but_not_objects() -> Result<(), Box<dyn std::error::Error>> {
    let _guard = WATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = TempDir::new()?;
    let git_dir = root.path().join(".git");
    fs::create_dir_all(git_dir.join("refs/heads"))?;
    fs::create_dir_all(git_dir.join("objects/ab"))?;
    fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n")?;

    let (_watcher, mut rx) =
        Watcher::spawn(&[root.path().to_path_buf()], std::slice::from_ref(&git_dir))?;
    std::thread::sleep(Duration::from_secs(1));

    // `objects/` is never watched, so the loose object never surfaces; the ref
    // under the recursively watched `refs/` does.
    let object = git_dir.join("objects/ab/cdef");
    fs::write(&object, "blob")?;
    let branch = git_dir.join("refs/heads/main");
    fs::write(&branch, "0123456789abcdef0123456789abcdef01234567\n")?;

    assert!(wait_for_event(&mut rx, Duration::from_secs(5), |e| {
        assert!(!e.paths.contains(&object), "object surfaced: {e:?}");
        e.paths.contains(&branch)
    }));
    Ok(())
}
