    /// Whether a working `git` binary is on `PATH`: the one genuine precondition here.
    fn git_on_path() -> bool {
        std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
    }

    /// Run `git args` in `root`, failing the test if it does not succeed.
    fn git_in(root: &std::path::Path, args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("git {args:?} failed: {status}").into())
        }
    }

    /// A temp git repository: the temp dir, its root path, and the repo-relative file.
    type TempRepo = (tempfile::TempDir, PathBuf, PathBuf);

    /// Initialize a temp git repository with one untracked `a.txt`, returning the
    /// temp dir, its root path, and the repo-relative file path. `Ok(None)` only if
    /// `git` isn't available: any fixture failure past that is an error, so a test
    /// cannot pass on a repo it never built.
    ///
    /// Also makes the session's own `git` commands ignore config the environment
    /// supplies, as [`git_in`] does: it would outrank everything set here.
    fn init_git_repo() -> Result<Option<TempRepo>, Box<dyn std::error::Error>> {
        if !git_on_path() {
            return Ok(None);
        }
        karet_vcs::ignore_environment_config();
        let dir = tempfile::tempdir()?;
        let root = dir.path().to_path_buf();
        git_in(&root, &["init", "-q"])?;
        git_in(&root, &["config", "user.email", "test@example.com"])?;
        git_in(&root, &["config", "user.name", "karet test"])?;
        // Set in the repository, so it also covers the commit the session makes: that
        // one honours the developer's own git config file, and a signing agent can take
        // longer to answer than a test waits.
        git_in(&root, &["config", "commit.gpgsign", "false"])?;
        std::fs::write(root.join("a.txt"), "hello\n")?;
        Ok(Some((dir, root, PathBuf::from("a.txt"))))
    }

    /// [`await_event`] for a `pick` that ignores which request an event answers. The
    /// VCS answers come from the worker thread, so tests must wait, not `try_recv`.
    fn wait_for<T>(
        events: &mut EventRx,
        mut pick: impl FnMut(Event) -> Option<T>,
    ) -> Option<T> {
        await_event(events, EVENT_DEADLINE, |_, ev| pick(ev))
    }

    /// Wait for the next [`Event::VcsStatus`].
    fn wait_vcs_status(
        events: &mut EventRx,
    ) -> Option<(Vec<crate::api::ChangeSummary>, Vec<crate::api::ChangeSummary>)> {
        wait_for(events, |ev| match ev {
            Event::VcsStatus { staged, working } => Some((staged, working)),
            _ => None,
        })
    }

    #[test]
    fn staging_through_the_session_updates_status() -> TestResult {
        let Some((_dir, root, file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            roots: vec![root],
            ..SessionConfig::default()
        });
        // The actor normally calls this; here we drive the session directly.
        session.start();

        // The session seeds an initial status: the file is untracked in `working`.
        let (staged, working) =
            wait_vcs_status(&mut events).ok_or("no initial VcsStatus arrived")?;
        assert!(staged.is_empty());
        assert!(
            working
                .iter()
                .any(|c| c.path == file && c.status == karet_vcs::StatusKind::Untracked)
        );

        // Stage it → a fresh status with the file staged as Added.
        session.handle(
            RequestId(1),
            VcsCommand::Stage {
                paths: vec![file.clone()],
            },
        );
        let (staged, _working) =
            wait_vcs_status(&mut events).ok_or("no VcsStatus arrived after staging")?;
        assert!(
            staged
                .iter()
                .any(|c| c.path == file && c.status == karet_vcs::StatusKind::Added)
        );
        Ok(())
    }

    #[test]
    fn commit_detail_and_file_history_round_trip() -> TestResult {
        let Some((_dir, root, file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        // One commit touching a.txt, one touching only b.txt.
        git_in(&root, &["add", "a.txt"])?;
        git_in(&root, &["commit", "-q", "-m", "add a"])?;
        std::fs::write(root.join("b.txt"), "b\n")?;
        git_in(&root, &["add", "b.txt"])?;
        git_in(&root, &["commit", "-q", "-m", "add b"])?;
        // The app passes the file's absolute path (a relative path would resolve
        // against the process CWD, not the repo root — see `Repository::file_history`).
        let file_abs = root.join(&file);

        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            roots: vec![root],
            ..SessionConfig::default()
        });
        session.start();
        while events.try_recv().is_some() {} // drain the seeded status/log

        // CommitDetail(HEAD) answers with the "add b" commit and its single change.
        session.handle(
            RequestId(1),
            VcsCommand::CommitDetail {
                rev: "HEAD".to_string(),
            },
        );
        let detail = wait_for(&mut events, |ev| match ev {
            Event::CommitDetailReady { detail } => Some(detail),
            _ => None,
        })
        .ok_or("no CommitDetailReady arrived")?;
        assert_eq!(detail.summary, "add b");
        let (detail, changes) = wait_for(&mut events, |ev| match ev {
            Event::CommitReady { detail, changes } => Some((detail, changes)),
            _ => None,
        })
        .ok_or("no CommitReady arrived")?;
        assert_eq!(detail.summary, "add b");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, PathBuf::from("b.txt"));

        // FileHistory(a.txt) answers with exactly the "add a" commit.
        session.handle(
            RequestId(2),
            VcsCommand::FileHistory {
                path: file_abs,
                skip: 0,
                limit: 10,
            },
        );
        let commits = wait_for(&mut events, |ev| match ev {
            Event::FileHistory { commits, .. } => Some(commits),
            _ => None,
        })
        .ok_or("no FileHistory arrived")?;
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].summary, "add a");
        Ok(())
    }

    #[test]
    fn range_changes_between_two_revs_round_trip() -> TestResult {
        let Some((_dir, root, _file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        // c0 adds a.txt; c1 modifies a.txt and adds b.txt.
        git_in(&root, &["add", "a.txt"])?;
        git_in(&root, &["commit", "-q", "-m", "c0"])?;
        std::fs::write(root.join("a.txt"), "hello\nworld\n")?;
        std::fs::write(root.join("b.txt"), "b\n")?;
        git_in(&root, &["add", "."])?;
        git_in(&root, &["commit", "-q", "-m", "c1"])?;

        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            roots: vec![root],
            ..SessionConfig::default()
        });
        session.start();
        while events.try_recv().is_some() {} // drain the seeded status/log

        // A two-dot HEAD~1..HEAD range answers with a.txt (modified) and b.txt (added).
        session.handle(
            RequestId(1),
            VcsCommand::RangeChanges {
                spec: RangeSpec::Between {
                    base: "HEAD~1".to_string(),
                    head: "HEAD".to_string(),
                    merge_base: false,
                },
            },
        );
        let (base_label, head_label, changes) = wait_for(&mut events, |ev| match ev {
            Event::RangeReady {
                base_label,
                head_label,
                changes,
                ..
            } => Some((base_label, head_label, changes)),
            _ => None,
        })
        .ok_or("no RangeReady arrived")?;
        assert_eq!(base_label, "HEAD~1");
        assert_eq!(head_label, "HEAD");
        let paths: Vec<_> = changes.iter().map(|c| c.path.clone()).collect();
        assert!(paths.contains(&PathBuf::from("a.txt")));
        assert!(paths.contains(&PathBuf::from("b.txt")));

        // Unpushed with no configured upstream is a graceful notification, not a panic.
        session.handle(
            RequestId(2),
            VcsCommand::RangeChanges {
                spec: RangeSpec::Unpushed,
            },
        );
        let notified = wait_for(&mut events, |ev| match ev {
            Event::Notification {
                kind: NotificationKind::Vcs,
                ..
            } => Some(true),
            Event::RangeReady { .. } => Some(false),
            _ => None,
        });
        assert_eq!(
            notified,
            Some(true),
            "no upstream yields a VCS notification, never a RangeReady"
        );
        Ok(())
    }

    #[test]
    fn filesystem_event_refreshes_vcs_status() -> TestResult {
        let Some((_dir, root, _file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            roots: vec![root.clone()],
            ..SessionConfig::default()
        });
        // The actor normally calls this; here we drive the session directly.
        session.start();
        // Initial status: just the seeded `a.txt`.
        let (_staged, working) =
            wait_vcs_status(&mut events).ok_or("no initial VcsStatus arrived")?;
        assert_eq!(working.len(), 1);

        // A new file appears on disk; the debounced watcher would deliver this event.
        std::fs::write(root.join("b.txt"), "hi\n")?;
        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Created,
            paths: vec![root.join("b.txt")],
        });

        // The recompute re-emits a status that now lists both untracked files.
        let refreshed = wait_for(&mut events, |ev| match ev {
            Event::VcsStatus { staged, working } if working.len() == 2 => {
                Some((staged, working))
            },
            _ => None,
        });
        assert!(refreshed.is_some(), "fs event should refresh the status");
        Ok(())
    }

    #[test]
    fn filesystem_event_emits_fs_changed_with_the_affected_paths() {
        let (mut session, mut events, _snaps) = Session::new(SessionConfig::default());
        let path = PathBuf::from("/work/touched.rs");
        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Modified,
            paths: vec![path.clone()],
        });
        let mut seen = None;
        while let Some((_, ev)) = events.try_recv() {
            if let Event::FsChanged { paths } = ev {
                seen = Some(paths);
            }
        }
        assert_eq!(seen, Some(vec![path]));
    }

    /// Install an executable `pre-commit` hook running `body`.
    #[cfg(unix)]
    fn hook(root: &std::path::Path, body: &str) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt as _;
        let path = root.join(".git/hooks/pre-commit");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n"))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
    }

    /// Start a session over `root` and stage `file`, waiting out both statuses so the
    /// commit under test is the next thing the worker does.
    #[cfg(unix)]
    fn staged_session(
        root: &std::path::Path,
        file: PathBuf,
    ) -> Result<(Session, EventRx), Box<dyn std::error::Error>> {
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            roots: vec![root.to_path_buf()],
            ..SessionConfig::default()
        });
        session.start();
        wait_vcs_status(&mut events).ok_or("no initial VcsStatus arrived")?;
        session.handle(RequestId(1), VcsCommand::Stage { paths: vec![file] });
        wait_vcs_status(&mut events).ok_or("no VcsStatus arrived after staging")?;
        Ok((session, events))
    }

    /// Collect every event the commit `request` produces, in order, until it settles:
    /// a success ends with the fresh status that follows it, a failure with the
    /// notification that answers it. A commit that has not settled by the deadline is
    /// an error carrying the events seen, so a slow commit never reads as a wrong one.
    fn drain_commit(events: &mut EventRx, request: RequestId) -> Result<Vec<Event>, String> {
        let mut seen = Vec::new();
        let mut committed = false;
        let settled = await_event(events, EVENT_DEADLINE, |id, ev| {
            let done = id == Some(request)
                && match &ev {
                    Event::Notification { .. } => true,
                    Event::VcsStatus { .. } => committed,
                    _ => false,
                };
            committed |= matches!(ev, Event::Committed { .. } | Event::CommitCancelled);
            seen.push(ev);
            done.then_some(())
        });
        match settled {
            Some(()) => Ok(seen),
            None => Err(format!(
                "the commit did not settle within {EVENT_DEADLINE:?}: {seen:?}"
            )),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_commit_streams_its_hooks_output_before_it_reports_success() -> TestResult {
        let Some((_dir, root, file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        hook(&root, "echo hook says hello")?;
        let (mut session, mut events) = staged_session(&root, file)?;

        session.handle(RequestId(2), VcsCommand::Commit {
            message: "subject".to_string(),
        });
        let seen = drain_commit(&mut events, RequestId(2))?;
        let output: Vec<String> = seen
            .iter()
            .filter_map(|ev| match ev {
                Event::CommitOutput { lines } => Some(lines),
                _ => None,
            })
            .flatten()
            .map(|line| line.text.clone())
            .collect();
        assert!(
            output.iter().any(|line| line.contains("hook says hello")),
            "the hook's console output reached the seam: {seen:?}"
        );

        // Ordering is the contract: every line, then the outcome, then the state.
        let committed = seen
            .iter()
            .position(|ev| matches!(ev, Event::Committed { .. }))
            .unwrap_or(usize::MAX);
        let last_output = seen
            .iter()
            .rposition(|ev| matches!(ev, Event::CommitOutput { .. }))
            .unwrap_or(0);
        assert!(last_output < committed, "output precedes the outcome: {seen:?}");
        assert!(
            seen.iter()
                .skip(committed)
                .any(|ev| matches!(ev, Event::VcsStatus { .. })),
            "a fresh status follows the commit: {seen:?}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_line_reaches_the_client_while_the_hook_that_printed_it_is_quiet() -> TestResult {
        let Some((_dir, root, file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        // The hook prints nothing more until the test releases it, which the test
        // does only once the output has arrived. Its own limit is past the test's
        // deadline, and only there so that a failing run leaves no hook behind.
        // Two lines, because a sender that looks at the clock only when a line
        // arrives still sends the first one if `git` was slow to start.
        hook(
            &root,
            "echo starting\necho running tests\ni=0\n\
             while [ ! -e .git/release ] && [ $i -lt 90 ]; do sleep 1; i=$((i + 1)); done\n\
             touch .git/hook-done",
        )?;
        let (mut session, mut events) = staged_session(&root, file)?;

        session.handle(RequestId(2), VcsCommand::Commit {
            message: "subject".to_string(),
        });
        wait_for(&mut events, |ev| {
            matches!(&ev, Event::CommitOutput { lines }
                if lines.iter().any(|line| line.text.contains("running tests")))
            .then_some(())
        })
        .ok_or("the line never arrived while the hook was quiet")?;
        assert!(
            !root.join(".git/hook-done").exists(),
            "the line arrived before the hook finished"
        );

        std::fs::write(root.join(".git/release"), "")?;
        let seen = drain_commit(&mut events, RequestId(2))?;
        assert!(
            seen.iter().any(|ev| matches!(ev, Event::Committed { .. })),
            "and the commit went through afterwards: {seen:?}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_refused_commit_reports_the_failure_and_keeps_what_the_hook_printed() -> TestResult {
        let Some((_dir, root, file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        // The diagnosis goes to the hook's stdout, which git routes to its stderr.
        hook(&root, "echo why it refused\nexit 1")?;
        let (mut session, mut events) = staged_session(&root, file)?;

        session.handle(RequestId(2), VcsCommand::Commit {
            message: "subject".to_string(),
        });
        let seen = drain_commit(&mut events, RequestId(2))?;
        assert!(
            !seen
                .iter()
                .any(|ev| matches!(ev, Event::Committed { .. })),
            "a refused commit reports no oid: {seen:?}"
        );
        assert!(
            seen.iter().any(|ev| matches!(
                ev,
                Event::Notification {
                    kind: karet_core::NotificationKind::Vcs,
                    ..
                }
            )),
            "and does report the failure: {seen:?}"
        );
        let output: Vec<String> = seen
            .iter()
            .filter_map(|ev| match ev {
                Event::CommitOutput { lines } => Some(lines),
                _ => None,
            })
            .flatten()
            .map(|line| line.text.clone())
            .collect();
        assert!(
            output.iter().any(|line| line.contains("why it refused")),
            "the reason survives the failure: {seen:?}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cancelling_a_running_commit_stops_it_without_creating_one() -> TestResult {
        let Some((_dir, root, file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        // A full batch of output (the worker sends 32 lines at once), so the hook
        // announces itself on the event stream before it settles into its sleep.
        hook(
            &root,
            "i=0\nwhile [ $i -lt 32 ]; do echo working; i=$((i + 1)); done\nsleep 30",
        )?;
        let (mut session, mut events) = staged_session(&root, file)?;

        session.handle(RequestId(2), VcsCommand::Commit {
            message: "subject".to_string(),
        });
        // Cancel only once the hook's output arrives: the worker is then blocked
        // inside git, running the hook, rather than still holding the job queued
        // (which `a_cancel_arriving_before_the_job_starts_is_still_honoured` covers).
        // The actor is not blocked, which is the whole point of routing
        // cancellation through the token's hook.
        let mut seen = Vec::new();
        wait_for(&mut events, |ev| {
            let running = matches!(&ev, Event::CommitOutput { lines }
                if lines.iter().any(|line| line.text.contains("working")));
            seen.push(ev);
            running.then_some(())
        })
        .ok_or("the hook never started")?;
        session.handle(RequestId(3), Command::Cancel {
            request: RequestId(2),
        });

        seen.extend(drain_commit(&mut events, RequestId(2))?);
        assert!(
            seen.iter().any(|ev| matches!(ev, Event::CommitCancelled)),
            "the seam reported the cancellation: {seen:?}"
        );
        assert!(
            !seen
                .iter()
                .any(|ev| matches!(ev, Event::Committed { .. })),
            "and no commit was created: {seen:?}"
        );
        let commits = std::process::Command::new("git")
            .args(["rev-list", "--count", "--all"])
            .current_dir(&root)
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
        assert_eq!(commits.as_deref(), Some("0"), "the repository has no commit");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_cancel_arriving_before_the_job_starts_is_still_honoured() -> TestResult {
        let Some((_dir, root, file)) = init_git_repo()? else {
            // Skip: `git` is not on PATH.
            return Ok(());
        };
        // The hook would leave a trace if the commit ever reached it.
        hook(&root, "touch .git/hook-ran\nsleep 5")?;
        let (mut session, mut events) = staged_session(&root, file)?;

        // Cancel in the same breath as the commit: the job is still queued, so
        // the hook is registered against a token that is already cancelled.
        session.handle(RequestId(2), VcsCommand::Commit {
            message: "subject".to_string(),
        });
        session.handle(RequestId(3), Command::Cancel {
            request: RequestId(2),
        });

        let seen = drain_commit(&mut events, RequestId(2))?;
        assert!(
            seen.iter().any(|ev| matches!(ev, Event::CommitCancelled)),
            "a cancellation that beats the job is not lost: {seen:?}"
        );
        assert!(
            !root.join(".git/hook-ran").exists(),
            "git never ran, so neither did its hooks"
        );
        Ok(())
    }

    /// Config supplied through the environment does not reach a commit the session
    /// makes. Re-runs a test that commits through a hook with each of the two places
    /// Git reads such config from, in a child process because setting a variable in
    /// this one would race the other tests. Falsified by dropping the
    /// `ignore_environment_config` call from [`init_git_repo`].
    #[cfg(unix)]
    #[test]
    fn environment_supplied_config_does_not_reach_the_sessions_commits() -> TestResult {
        const COMMITS: &str =
            "session::tests::a_commit_streams_its_hooks_output_before_it_reports_success";
        let numbered: &[(&str, &str)] = &[
            ("GIT_CONFIG_COUNT", "3"),
            ("GIT_CONFIG_KEY_0", "commit.gpgSign"),
            ("GIT_CONFIG_VALUE_0", "true"),
            ("GIT_CONFIG_KEY_1", "gpg.program"),
            ("GIT_CONFIG_VALUE_1", "/nonexistent"),
            ("GIT_CONFIG_KEY_2", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_2", "/nonexistent"),
        ];
        let parameters: &[(&str, &str)] = &[(
            "GIT_CONFIG_PARAMETERS",
            "'commit.gpgSign'='true' 'gpg.program'='/nonexistent' 'core.hooksPath'='/nonexistent'",
        )];
        for supplied in [numbered, parameters] {
            let output = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", COMMITS])
                .env_remove("GIT_CONFIG_COUNT")
                .env_remove("GIT_CONFIG_PARAMETERS")
                .envs(supplied.iter().copied())
                .output()?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            // The count catches a renamed test, which `--exact` would silently skip.
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "with {supplied:?}: {stdout}"
            );
        }
        Ok(())
    }
