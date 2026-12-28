//! Bringing a session up: construction and the deferred start.
//!
//! [`Session::new`] builds the actor's state and spawns its background workers
//! (file watcher, VCS, search, seam index, spell and TODO scans, highlighting,
//! LaTeX, the managed-LSP registry); each worker's own module owns its loop.
//! `start` runs what must not block construction -- the first VCS status, the
//! commit-message agent probe, and the GitHub forge -- from the actor task.

use super::*;

impl Session {
    /// Create a session and its paired event and snapshot receivers.
    #[must_use]
    pub fn new(config: SessionConfig) -> (Self, EventRx, SnapshotRx) {
        let (events, erx) = EventTx::channel();
        let (snapshots, srx) = crate::local::snapshot_channel();
        // Discover the source-control repository (from the first root) before the
        // watcher, so its git-metadata directories can be watched for index/HEAD/refs
        // changes — that is what keeps the status fresh after external `git` commands.
        let vcs = config
            .roots
            .first()
            .and_then(|root| Repository::discover(root).ok());
        let git_dirs = vcs
            .as_ref()
            .map(Repository::metadata_dirs)
            .unwrap_or_default();
        let config_manager = ConfigManager::from_loaded(&config.loaded_config);
        // The settings layers plus the client's keymap files: one watcher serves
        // every configuration file, so the client runs none of its own.
        let mut config_paths = config_manager
            .as_ref()
            .map(ConfigManager::paths)
            .unwrap_or_default();
        config_paths.extend(config.keymap_paths.iter().cloned());
        // Best-effort: a watcher failure (or no roots) just disables external-change
        // detection; editing still works.
        let (watcher, fs_rx) = if config.roots.is_empty() && config_paths.is_empty() {
            (None, None)
        } else {
            match Watcher::spawn_with_paths(&config.roots, &git_dirs, &config_paths) {
                Ok((w, rx)) => (Some(w), Some(rx)),
                Err(_) => (None, None),
            }
        };
        // Seed the tip so the first ref change reconciles against a known baseline.
        let last_head = vcs.as_ref().and_then(|r| r.head_hash().ok().flatten());
        let cancellations = crate::cancellation::CancellationHub::default();
        #[cfg(feature = "github")]
        let github_repository = github::eligible_repository(&config.roots, vcs.as_ref());
        let vcs_worker = crate::vcs_worker::spawn(config.roots.first().cloned(), events.clone());
        let search_worker = crate::search_worker::spawn(events.clone());
        let fs_worker = crate::fs_worker::spawn(events.clone());
        let seam_worker = crate::seam_worker::spawn(events.clone(), config.seam_cache_dir.clone());
        let spell_scan_worker = crate::spell_scan::spawn(events.clone());
        let todo_scan_worker = crate::todo_scan::spawn(events.clone());
        let latex_worker = crate::latex::spawn(events.clone());
        // Open this session's swap store and scan for swaps a previous run left behind
        // (a crash, or a save that failed). They are offered to the UI for recovery.
        let session_id = u64::from(std::process::id());
        let swaps = config
            .swap_dir
            .clone()
            .map(|dir| SwapStore::with_dir(dir, session_id));
        let pending_swaps = if config.settings().files.backup {
            swaps
                .as_ref()
                .map(|store| scan(store.dir()))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Layered highlighting runs on its own thread; the actor only sends it text and
        // applies the spans it sends back. Each request carries the document's resolved
        // semantic-comment settings, so language overrides can update live.
        let (highlight_tx, highlight_rx) = crate::highlight::spawn();
        let (spell_tx, spell_rx) = crate::spell::spawn();
        #[cfg(feature = "mdlint")]
        let lint_config = super::mdlint::discover_config(&config.roots);
        // Language servers spawn lazily, one per provider at a repository root, on
        // the first matching open.
        let debug = crate::dap::DebugManager::new(
            config.settings().debug.clone(),
            config.roots.first().cloned(),
            config.process_supervisor.clone(),
            events.clone(),
        );
        #[cfg(feature = "notebook-kernel")]
        let notebooks = crate::notebook_kernel::NotebookKernels::new(
            config.process_supervisor.clone(),
            events.clone(),
        );
        let (mut lsp, lsp_rx) = LspManager::new(
            config.settings().lsp.clone(),
            config.roots.first().cloned(),
            config.process_supervisor.clone(),
            config.lsp_registry_dir.clone(),
        );
        lsp.set_semantic_highlighting(config.settings().editor.semantic_highlighting.enabled);
        let (lsp_registry, lsp_registry_rx) = crate::lsp_registry::spawn(
            config.lsp_registry_dir.clone(),
            config.process_supervisor.clone(),
        );
        let diff_syntax = config.diff_syntax;
        let mut session = Self {
            config,
            config_manager,
            events,
            snapshots,
            store: DocumentStore {
                next: 1,
                ..DocumentStore::default()
            },
            highlight_tx,
            highlight_rx: Some(highlight_rx),
            spell_tx,
            #[cfg(feature = "mdlint")]
            lint_config,
            spell_rx: Some(spell_rx),
            spell_errors: HashMap::new(),
            clock: Instant::now(),
            watcher,
            fs_rx,
            vcs,
            #[cfg(feature = "aicommit")]
            ai_commit_request: None,
            vcs_worker,
            search_worker,
            fs_worker,
            viewports: HashMap::new(),
            highlight_windows: std::sync::Mutex::default(),
            view_state: Vec::new(),
            seam_worker,
            spell_scan_worker,
            todo_scan_worker,
            wakatime_worker: None,
            wakatime_last: None,
            wakatime_clock: std::time::Instant::now(),
            #[cfg(feature = "deps")]
            manifest_hints_worker: None,
            cancellations,
            latex_worker,
            diff_syntax,
            last_head,
            swaps,
            pending_swaps,
            debug,
            #[cfg(feature = "notebook-kernel")]
            notebooks,
            lsp,
            lsp_inventory_stale: false,
            lsp_rx: Some(lsp_rx),
            lsp_registry,
            lsp_registry_rx: Some(lsp_registry_rx),
            pending_format_saves: HashMap::new(),
            pkl_formatter: crate::pkl_format::PklFormatter::default(),
            #[cfg(feature = "github")]
            github_repository,
            #[cfg(feature = "github")]
            github_tx: None,
        };
        // Announce any recoverable swaps so the UI can prompt on the first frame.
        session.announce_pending_swaps();
        (session, EventRx(erx), srx)
    }

    /// Kick off the work deferred until the session is actually being driven: the
    /// initial VCS status. Computing it eagerly in [`Session::new`] would run a full
    /// `git status` on the construction thread — for a huge repository that can stall
    /// the caller before the UI ever renders. Call this once, from the actor task that
    /// drives [`Session::handle`]/[`Session::handle_fs_event`], so it runs
    /// concurrently with the first frame instead of blocking it.
    pub(crate) fn start(&mut self) {
        self.warn_unreadable_repository();
        // Seed the client with the initial status; it buffers until the UI reads it.
        self.emit_vcs_status(None);
        // Probe the commit-message agent now, so the client can show a resolved,
        // verified configuration before anyone asks for a generation.
        self.emit_ai_commit_availability(None);
        #[cfg(feature = "github")]
        self.start_github();
        #[cfg(not(feature = "github"))]
        self.emit(
            None,
            Event::GithubAvailability {
                repository: None,
                auth: crate::api::GithubAuth {
                    source: crate::api::GithubAuthSource::Anonymous,
                    can_write: false,
                    viewer_id: None,
                    viewer_login: None,
                },
            },
        );
    }

    /// Say once, at start, why source control is missing when the first root
    /// lies in a repository that could not be read.
    ///
    /// [`Session::new`] treats any discovery failure as "no repository", which
    /// is right for a directory outside one but silent for a repository gix
    /// cannot open (an unsupported object format, unreadable configuration):
    /// Source Control, gutter markers, history and blame would all be missing
    /// with nothing saying why. Discovery is not retried during the session,
    /// so this is the one place the reason surfaces.
    fn warn_unreadable_repository(&self) {
        if self.vcs.is_some() {
            return;
        }
        let Some(root) = self.config.roots.first() else {
            return;
        };
        match Repository::discover(root) {
            Ok(_) | Err(VcsError::NotARepository) => {},
            Err(error) => self.emit(
                None,
                Event::Notification {
                    severity: Severity::Warning,
                    kind: NotificationKind::Vcs,
                    message: format!("source control is unavailable: {error}"),
                },
            ),
        }
    }
}
