//! Shell/workspace backend-event handlers: filesystem changes, configuration
//! reloads, and the notification funnel. Called only from the
//! [`App::on_backend_event`] router.

use std::path::Path;
use std::path::PathBuf;

use karet_core::NotificationKind;
use karet_core::Severity;
use karet_session::GithubCommand;
use karet_session::LoadedConfig;
use karet_session::RequestId;

use crate::app::App;
use crate::app::notifications::Report;
use crate::tab::TabKind;

impl App {
    /// Keep live surfaces current after filesystem changes: nested-repository
    /// badges, a running workspace search, and the GitHub availability probe
    /// when git metadata changed.
    pub(super) fn on_fs_changed(&mut self, paths: &[PathBuf]) {
        // No extra debouncing needed here — the watcher already debounces at
        // the source, and the result cap keeps a search re-run cheap.
        self.invalidate_nested_repository_statuses(paths);
        // The explorer holds listings rather than reading the disk each build,
        // so a change made outside the editor shows only once it is asked again.
        self.refresh_changed_listings(paths);
        self.file_index_fs_changed(paths);
        if !self.search.query.is_empty() {
            self.run_global_search();
        }
        if paths.iter().any(|path| {
            path.file_name().is_some_and(|name| name == "config")
                && path
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|name| name == ".git")
        }) {
            self.send_command(GithubCommand::Refresh);
        }
    }

    /// Adopt a reloaded configuration: apply it, refresh open inspectors,
    /// surface load diagnostics, and revalidate terminal-dependent settings.
    pub(super) fn on_config_changed(&mut self, report: LoadedConfig) {
        // The Spelling panel's results are a function of these settings, so a
        // change to them (a dictionary word, a scope toggle, the locale) makes
        // the list wrong. Compare before `apply_loaded_config` overwrites them,
        // and only for `spellcheck` — an unrelated edit must not cost a walk.
        let spellcheck_changed = report.settings.spellcheck != self.settings.spellcheck;
        // The backend leaves `files.exclude` matches out of every listing, so the
        // ones the explorer holds were read under the old globs.
        let files_exclude_changed = report.settings.files.exclude != self.settings.files.exclude;
        self.apply_loaded_config(report.clone(), false);
        if files_exclude_changed {
            self.refresh_listings();
        }
        if spellcheck_changed {
            // Turning the checker off retires the panel; otherwise the list it is
            // showing is now wrong and has to be walked again.
            self.sync_spelling_availability();
            self.sync_todos_availability();
            self.invalidate_spelling();
        }
        for tab in self.all_tabs_mut() {
            if let TabKind::LoadedConfig {
                report: open_report,
                ..
            } = &mut tab.kind
            {
                *open_report = report.clone();
            }
        }
        for diag in std::mem::take(&mut self.config_diagnostics) {
            self.notify(
                Report::from_severity(diag.severity),
                NotificationKind::System,
                format!("config: {}", diag.message),
            );
        }
        let graphical_cursor_requested = self.tabs.get(self.active).is_some_and(|tab| {
            self.settings
                .editor
                .for_language(tab.config_file_type())
                .graphical_cursor()
                == Some(true)
        });
        if graphical_cursor_requested && !self.graphical_cursor_compatible() {
            self.notify(
                Report::Failure,
                NotificationKind::System,
                "graphical cursor is not compatible with this terminal",
            );
        }
        let completion_enabled = self.tabs.get(self.active).is_some_and(|tab| {
            self.settings
                .editor
                .for_language(tab.config_file_type())
                .completion()
                .enabled()
        });
        if !completion_enabled {
            self.dismiss_completion();
        }
    }

    /// The backend-condition funnel: clear whichever pending state the failed
    /// request owned, then surface the message as a notification (unless a
    /// language-server surface already presented it).
    pub(super) fn on_notification(
        &mut self,
        id: Option<RequestId>,
        severity: Severity,
        kind: NotificationKind,
        message: String,
    ) {
        let language_server_operation_failed =
            id.is_some_and(|request| self.fail_language_server_operation(request, &message));
        // A discard is the one repository write that answers with a reason instead
        // of an outcome event: the message below carries it, so the card has done
        // its job. Every other write ends at `on_vcs_operation_finished`, which
        // retires its own card.
        self.notifications.dismiss_tagged(Self::VCS_DISCARD_TAG);
        if id.is_some() && id == self.commit_input.pending {
            self.commit_input.pending = None;
            self.notifications.dismiss_tagged(Self::VCS_COMMIT_TAG);
            // A refusal always shows its log: the reason is the whole point, and
            // a toast is too small to carry a hook's output.
            self.commit_console_finished(crate::app::commit_console::ConsoleOutcome::Failed(
                crate::app::scm::aicommit::one_line(&message),
            ));
        }
        if id.is_some() && id == self.scm.repository_request {
            self.scm.repository_request = None;
            self.scm.repository_loading_since = None;
        }
        if id.is_some() && id == self.pending_pull_requests {
            self.pending_pull_requests = None;
            self.notifications.dismiss_tagged(Self::PULL_REQUESTS_TAG);
            self.pull_request_items.clear();
            self.pull_request_remote = None;
        }
        if let Some(pending) = self.pending_blame.filter(|pending| Some(pending.0) == id) {
            self.pending_blame = None;
            self.failed_blame = Some((pending.1, pending.2, pending.3));
        }
        let mut tag = None;
        if let Some(req) = id {
            // An open fails with an error notification and nothing else; its
            // warnings (a bad `.editorconfig`) still end in `Opened`.
            if severity == Severity::Error {
                tag = self.on_open_failed(req, &message);
            }
            self.fail_pending_commit_detail(req, &message);
            self.fail_hierarchy_request(req);
            // A range diff has no failure event of its own: it answers with this
            // notification, which carries its request id.
            self.fail_pending_compare(req, &message);
            if let Some((view, _)) = self.pending_merge_conflicts.remove(&req)
                && let Some(tab) = self.all_tabs_mut().find(|tab| tab.view == view)
                && let Some(conflict) = tab.merge_conflict.as_mut()
            {
                conflict.error = Some(message.clone());
            }
        }
        for tab in self.all_tabs_mut() {
            if let TabKind::LanguageServers(view) = &mut tab.kind
                && id.is_some()
                && view.inventory_request == id
            {
                if view.inventory_request == id {
                    view.inventory_request = None;
                }
                view.loading_since = None;
                view.error = Some(message.clone());
            }
        }
        if !language_server_operation_failed {
            self.notify_tagged(Report::from_severity(severity), kind, message, tag);
        }
    }
}

/// [`App::on_config_changed`]'s side effects beyond applying the settings.
#[cfg(test)]
mod tests {
    use crossterm::event::KeyCode;
    use crossterm::event::KeyEvent;
    use crossterm::event::KeyModifiers;
    use karet_core::LineCol;
    use karet_core::Severity;
    use karet_fileview::image::GraphicsProtocol;
    use karet_session::Event as SessionEvent;

    use crate::app::tests::support::app;
    use crate::app::tests::support::app_at;
    use crate::app::tests::support::build_explorer_from_disk;
    use crate::app::tests::support::text_tab;
    use crate::app::*;
    use crate::completion::PendingCompletion;
    use crate::tab::TabKind;

    const INCOMPATIBLE: &str = "graphical cursor is not compatible with this terminal";

    /// Deliver `settings` as the watcher's reload would.
    fn reload(app: &mut App, settings: Settings) {
        reload_report(app, LoadedConfig::from_settings(settings));
    }

    /// Deliver `report` as the watcher's reload would.
    fn reload_report(app: &mut App, report: LoadedConfig) {
        app.on_backend_event(
            None,
            SessionEvent::ConfigChanged {
                report: Box::new(report),
            },
        );
    }

    /// The active notifications' severities and titles, newest first.
    fn notes(app: &App) -> Vec<(Severity, String)> {
        app.notifications
            .active()
            .into_iter()
            .map(|note| (note.severity, note.title.clone()))
            .collect()
    }

    /// Quick-open hides what `search.exclude` names, and a reload that changes it
    /// reaches a list already walked.
    #[test]
    fn a_reloaded_search_exclude_refreshes_quick_open() {
        let dir = tempfile::tempdir().expect("temp dir");
        for file in [".gitattributes", "a.rs"] {
            std::fs::write(dir.path().join(file), "x").expect("write");
        }
        let mut app = App::new(dir.path().to_path_buf(), Vec::new(), Vec::new(), false);
        let mut scans = app.file_index.take_receiver().expect("receiver");
        let mut listed = |app: &mut App| -> Vec<String> {
            app.on_file_index(scans.blocking_recv().expect("a walk lands"));
            let files = app.file_index.ranked(&[]);
            files.into_iter().map(|(display, _)| display).collect()
        };
        app.file_index.ensure_started();
        assert_eq!(listed(&mut app), [".gitattributes", "a.rs"]);

        let mut settings = Settings::default();
        settings.search.exclude = vec![".*".to_string()];
        reload(&mut app, settings);
        assert_eq!(listed(&mut app), ["a.rs"]);
    }

    /// Listings are filtered by the backend, so a changed `files.exclude` reads
    /// the ones the explorer holds again, and any other reload does not.
    #[test]
    fn a_reloaded_files_exclude_reads_the_explorers_listings_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("a.rs"), "x").expect("write");
        let mut app = app_at(dir.path().to_path_buf());
        build_explorer_from_disk(&mut app);
        assert!(app.pending_listings.is_empty());

        let mut settings = Settings::default();
        settings.editor.tab_size = 7;
        reload(&mut app, settings.clone());
        assert!(app.pending_listings.is_empty());

        settings.files.exclude = vec!["*.rs".to_string()];
        reload(&mut app, settings);
        let asked: Vec<&PathBuf> = app.pending_listings.values().collect();
        assert_eq!(asked, [dir.path()]);
    }

    /// An app whose active tab is a code tab, so per-language settings apply.
    fn code_app() -> App {
        let mut app = app();
        app.push_tab(text_tab("t.rs", "x"));
        app
    }

    /// Every open Loaded Settings tab shows the reloaded report, not the one it
    /// was opened with.
    #[test]
    fn open_loaded_settings_tabs_show_the_reloaded_report() {
        let mut app = app();
        app.push_tab(Tab::loaded_config(LoadedConfig::from_settings(
            Settings::default(),
        )));
        app.push_tab(Tab::loaded_config(LoadedConfig::from_settings(
            Settings::default(),
        )));
        let mut settings = Settings::default();
        settings.editor.tab_size = 7;
        reload(&mut app, settings);
        let sizes: Vec<_> = app
            .tabs
            .iter()
            .filter_map(|tab| match &tab.kind {
                TabKind::LoadedConfig { report, .. } => Some(report.settings.editor.tab_size),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, vec![7, 7]);
    }

    /// Each load problem the reload carries becomes one `config:` notification
    /// at its own severity, and is reported once rather than on every reload.
    #[test]
    fn reload_diagnostics_are_notified_once() {
        let mut app = app();
        let mut report = LoadedConfig::from_settings(Settings::default());
        report.diagnostics = vec![
            ConfigDiagnostic {
                path: PathBuf::from("/c/setting.jsonc"),
                message: "bad section".into(),
                severity: Severity::Warning,
            },
            ConfigDiagnostic {
                path: PathBuf::from("/c/setting.jsonc"),
                message: "unreadable".into(),
                severity: Severity::Error,
            },
        ];
        reload_report(&mut app, report);
        assert_eq!(
            notes(&app),
            vec![
                (Severity::Error, "config: unreadable".into()),
                (Severity::Warning, "config: bad section".into()),
            ]
        );
        assert!(
            app.config_diagnostics.is_empty(),
            "they are taken, not kept"
        );
    }

    /// Asking for the graphical cursor on a terminal that cannot draw it warns;
    /// a terminal that can, or a setting left unset, stays quiet.
    #[test]
    fn a_graphical_cursor_the_terminal_cannot_draw_is_reported() {
        let rows = [
            ("requested, incompatible", Some(true), false, true),
            ("requested, compatible", Some(true), true, false),
            ("unset, incompatible", None, false, false),
            ("declined, incompatible", Some(false), false, false),
        ];
        for (name, requested, compatible, warns) in rows {
            let mut app = code_app();
            app.caps.kitty_keyboard = compatible;
            app.caps.kitty_graphics = compatible;
            app.caps.graphics = if compatible {
                GraphicsProtocol::Kitty
            } else {
                GraphicsProtocol::Halfblocks
            };
            let mut settings = Settings::default();
            settings.editor.graphical_cursor = requested;
            reload(&mut app, settings);
            let warned = notes(&app).contains(&(Severity::Error, INCOMPATIBLE.into()));
            assert_eq!(warned, warns, "{name}");
        }
    }

    /// Turning completion off closes a waiting completion request; leaving it on
    /// keeps it.
    #[test]
    fn disabling_completion_closes_a_pending_request() {
        for (enabled, kept) in [(false, false), (true, true)] {
            let mut app = code_app();
            app.completion.pending = Some(PendingCompletion {
                id: RequestId(1),
                doc: DocumentId(9),
                anchor: LineCol::new(0, 0),
                position: LineCol::new(0, 0),
            });
            let mut settings = Settings::default();
            settings.editor.completion.enabled = enabled;
            reload(&mut app, settings);
            assert_eq!(app.completion.pending.is_some(), kept, "enabled={enabled}");
        }
    }

    /// An app whose only keymap file is `text`, written into `dir`, so a reload
    /// reads nothing from the developer's own configuration. Either text below
    /// merges to the compiled-in defaults, so the process-wide keymap other
    /// tests read never changes.
    fn keymap_app(dir: &std::path::Path, text: &str) -> std::io::Result<App> {
        let path = dir.join("keymap.jsonc");
        std::fs::write(&path, text)?;
        let mut app = app();
        app.keymap_files = vec![(crate::keymap::user::Source::Project, path)];
        app.pending
            .push(crate::keymap::KeyChord::from_event(KeyEvent::new(
                KeyCode::Char('k'),
                KeyModifiers::CONTROL,
            )));
        Ok(app)
    }

    /// The session's `KeymapChanged` re-reads the keymap files and installs the
    /// result: a half-typed chord is dropped and the reload is announced.
    /// Falsified by not routing `KeymapChanged` to `reload_keymap`.
    #[test]
    fn keymap_changed_reloads_the_keymap() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut app = keymap_app(dir.path(), r#"{ "bindings": [] }"#)?;
        app.on_backend_event(
            None,
            SessionEvent::KeymapChanged {
                paths: vec![dir.path().join("keymap.jsonc")],
            },
        );
        assert!(
            app.pending.is_empty(),
            "the old chord was resolved against the old table"
        );
        assert_eq!(
            notes(&app),
            vec![(Severity::Hint, "keymap reloaded".into())]
        );
        Ok(())
    }

    /// The reload reads the files on disk now, not a cached copy: a file that
    /// became invalid is reported against its own path.
    #[test]
    fn keymap_changed_reports_a_file_that_no_longer_parses() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("keymap.jsonc");
        let mut app = keymap_app(dir.path(), "{ not a keymap")?;
        app.on_backend_event(
            None,
            SessionEvent::KeymapChanged {
                paths: vec![path.clone()],
            },
        );
        let notes = notes(&app);
        assert!(
            notes
                .iter()
                .any(|(severity, title)| *severity == Severity::Warning
                    && title.starts_with(&format!("config: {}", path.display()))),
            "{notes:?}"
        );
        assert!(
            !notes.iter().any(|(_, title)| title == "keymap reloaded"),
            "{notes:?}"
        );
        Ok(())
    }
}
