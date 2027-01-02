use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

use crossterm::event::KeyModifiers;
use karet_core::LineCol;
use karet_core::NotificationKind;
use karet_filetype::FileKind;
use karet_filetype::IconStyle;
use karet_fileview::image::GraphicsProtocol;
use karet_session::ChangeSummary;
#[cfg(test)]
use karet_session::ConfigDiagnostic;
use karet_session::LoadedConfig;
use karet_session::Settings;
use karet_session::VcsCommand;
use karet_theme::Theme;
use karet_widgets::FileTreeState;
use karet_widgets::ListSelection;
use karet_widgets::PaneLayout;
use karet_widgets::SplitDir;

use crate::app::App;
use crate::app::DEFAULT_SIDEBAR_WIDTH;
use crate::app::code_actions;
use crate::app::code_lens;
use crate::app::completion;
use crate::app::debugging;
use crate::app::diffs;
use crate::app::editor;
use crate::app::focus::KeyboardOwner;
use crate::app::github;
use crate::app::hierarchy;
use crate::app::hit::FrameHits;
use crate::app::inlay;
use crate::app::inline_completion;
use crate::app::language_servers;
use crate::app::link_color;
use crate::app::notifications::Report;
use crate::app::occurrences;
use crate::app::on_type;
use crate::app::problems::ProblemsChrome;
use crate::app::problems::ProblemsPanel;
use crate::app::quick_open;
use crate::app::review;
use crate::app::seam;
use crate::app::search::SearchPanel;
use crate::app::signature;
use crate::app::spelling::SpellingPanel;
use crate::app::state::CommitInput;
use crate::app::state::DocState;
use crate::app::state::OutlinePanel;
use crate::app::state::Scm;
use crate::app::state::ScmChrome;
use crate::app::state::ScreenModes;
use crate::app::state::SearchChrome;
use crate::app::state::SpellingChrome;
use crate::app::state::StoredPane;
use crate::app::state::TerminalCaps;
use crate::app::state::TodosChrome;
use crate::app::syntax_select;
use crate::app::theme_picker;
use crate::app::todos::TodosPanel;
use crate::app::vi;
use crate::clipboard::Clipboard;
use crate::command::Command;
use crate::keymap::EditorTab;
use crate::keymap::Focus;
use crate::keymap::FocusTarget;
use crate::keymap::SidebarPanel;
use crate::notify::NotificationCenter;
use crate::tab::ChangedFile;
use crate::tab::Section;
use crate::tab::Tab;
use crate::tab::TabKind;
use crate::tab::ViewMode;
use crate::view::View;
use crate::workspace;

impl App {
    /// Build the shell rooted at `root`, with the staged/working change groups for
    /// the Source-Control panel.
    #[must_use]
    pub fn new(
        root: PathBuf,
        staged: Vec<ChangeSummary>,
        working: Vec<ChangeSummary>,
        syntax: bool,
    ) -> Self {
        let staged_count = staged.len();
        let mut changes = staged;
        changes.extend(working);
        Self {
            file_index: workspace::FileIndex::new(root.clone()),
            workspace_symbols: quick_open::WorkspaceSymbolSearch::default(),
            recent: workspace::RecentStore::in_memory(),
            relaunch: None,
            keymap_files: crate::keymap::user::paths(std::slice::from_ref(&root)),
            root,
            settings: Settings::default(),
            loaded_config: LoadedConfig::default(),
            config_diagnostics: Vec::new(),
            theme: Theme::dark(),
            syntax,
            icon_style: IconStyle::default(),
            icon_override: None,
            caps: TerminalCaps::detect(),
            view: View::default(),
            github: github::GithubSurface::default(),
            keyboard: KeyboardOwner::default(),
            sidebar_panel: SidebarPanel::Explorer,
            sidebar_visible: true,
            explorer: FileTreeState::new(),
            explorer_clipboard: None,
            context_menu: None,
            scm: Scm {
                selection: ListSelection::new(changes.len()),
                changes,
                staged_count,
                log: Vec::new(),
                ref_labels: HashMap::new(),
                log_has_more: false,
                log_loading: false,
                log_loading_since: None,
                repository: None,
                repository_loading_since: None,
                repository_request: None,
                operation: None,
            },
            live_blame: None,
            remote_facts: HashMap::new(),
            remote_facts_pending: HashSet::new(),
            pending_remote_actions: Vec::new(),
            pending_history_picker: None,
            pending_blame: None,
            failed_blame: None,
            blame_failure: crate::app::BlameFailure::default(),
            pending_pull_requests: None,
            pull_request_items: Vec::new(),
            pull_request_remote: None,
            vcs_after_save: None,
            tabs: vec![Tab::welcome()],
            active: 0,
            layout: PaneLayout::new(),
            stored: HashMap::new(),
            closed: Vec::new(),
            view_history: Vec::new(),
            find_open: false,
            commit_input: CommitInput::default(),
            commit_console: crate::app::commit_console::CommitConsole::default(),
            ai_commit: crate::app::scm::aicommit::AiCommitUi::default(),
            rev_input: None,
            confirm: None,
            pending_close: None,
            operation_blocker: None,
            saving_close: None,
            pending_swaps: None,
            pending: Vec::new(),
            vi: vi::ViState::default(),
            search: SearchPanel::default(),
            spelling: SpellingPanel::default(),
            todos: TodosPanel::default(),
            wakatime_status: None,
            review: review::ReviewStore::default(),
            todos_ui: TodosChrome::default(),
            problems: ProblemsPanel::default(),
            problems_ui: ProblemsChrome::default(),
            hierarchy: hierarchy::HierarchyPanel::default(),
            hierarchy_ui: hierarchy::HierarchyChrome::default(),
            notifications: NotificationCenter::default(),
            last_frame: FrameHits::default(),
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_resizing: false,
            diff_layout: ViewMode::Unified,
            pane_divider_hover: None,
            pane_resize: None,
            scroll_drag: None,
            tab_drag: None,
            hover: None,
            pane_action_hover: None,
            sidebar_header_hover: None,
            outline: OutlinePanel::default(),
            modes: ScreenModes::default(),
            nested_repository_status: HashMap::new(),
            nested_repository_pending: HashMap::new(),
            scm_ui: ScmChrome::default(),
            text_field_drag: None,
            search_ui: SearchChrome::default(),
            spelling_ui: SpellingChrome::default(),
            pending_definition: None,
            rename: None,
            pending_rename: None,
            code_actions: code_actions::CodeActions::default(),
            inline_completion: inline_completion::InlineCompletions::default(),
            occurrences: occurrences::Occurrences::default(),
            nav_history: HashMap::new(),
            definition_hover: None,
            markdown_link_hover: None,
            editor_drag: None,
            column_select: None,
            surface_selection: None,
            surface_selecting: None,
            last_click: None,
            click_streak: 0,
            click_origin: (editor::ClickSurface::Other, KeyModifiers::NONE),
            clipboard: Clipboard::new(),
            preview_images: crate::preview_images::PreviewImages::default(),
            #[cfg(feature = "svg")]
            svg_rasters: super::svg_preview::SvgRasters::default(),
            #[cfg(feature = "terminal")]
            terminals: crate::terminal::TerminalHost::default(),
            #[cfg(feature = "terminal")]
            terminal_frame: super::terminal::TerminalFrame::default(),
            #[cfg(feature = "terminal")]
            tasks: super::tasks::TaskRuns::default(),
            #[cfg(any(feature = "images", feature = "pdf"))]
            shown_image: None,
            shown_graphics_caret: None,
            graphics_caret_blink_epoch: Instant::now(),
            should_quit: false,
            farewell: Vec::new(),
            backend: None,
            pending_open: HashMap::new(),
            abandoned_open: HashSet::new(),
            pending_saves: HashMap::new(),
            docs: DocState::default(),
            lsp_runtime: language_servers::LanguageServerRuntimeModel::default(),
            auto_save_pending: HashMap::new(),
            auto_closers: None,
            completion: completion::Completion::default(),
            pending_hover: None,
            pending_expand: None,
            pending_linked: None,
            on_type: on_type::OnTypeState::default(),
            theme_ui: theme_picker::ThemeUi::default(),
            hover_ui: None,
            signature: signature::SignatureState::default(),
            inlay_ui: inlay::InlayUi::default(),
            code_lenses: code_lens::CodeLensState::default(),
            links_colors: link_color::LinkColorState::default(),
            diagnostic_view: None,
            debugger: debugging::Debugger::default(),
            breakpoints: std::collections::HashMap::new(),
            startup_commands: Vec::new(),
            layered_trees: syntax_select::LayeredTreeCache::default(),
            pending_commit_detail: HashMap::new(),
            pending_compare: HashMap::new(),
            latex_previews: HashMap::new(),
            pending_prepared_diffs: HashMap::new(),
            pending_conversions: HashMap::new(),
            pending_classify: HashMap::new(),
            pending_existing: HashMap::new(),
            pending_bytes: HashMap::new(),
            file_list_req: None,
            pending_listings: HashMap::new(),
            presentation: None,
            reported_viewports: HashMap::new(),
            workspace_remote: false,
            pending_reveal: None,
            pending_mutations: HashMap::new(),
            explorer_delete_done: 0,
            explorer_paste_done: 0,
            pending_startup_diffs: Vec::new(),
            startup_surface_requested: false,
            pending_commit_verification: HashMap::new(),
            pending_merge_conflicts: HashMap::new(),
            graph_log_reqs: HashMap::new(),
            seam_index_req: None,
            seam_query_req: None,
            seam_node_req: None,
            seam_discovery: seam::roots::RootDiscovery::default(),
            cancelled_requests: HashSet::new(),
            open_docs: HashSet::new(),
            next_view: 1,
        }
    }

    /// Set the icon style (builder-style; chains off [`App::new`]).
    #[must_use]
    pub fn with_icons(mut self, style: IconStyle) -> Self {
        self.icon_style = style;
        self.icon_override = Some(style);
        self
    }

    /// Apply the loaded configuration to the UI shell (builder-style). Stores the
    /// settings (later handed to the session backend) and any load diagnostics (shown
    /// as startup notifications), and applies the `workbench.*` slice: colour theme,
    /// icon style, and the startup sidebar panel.
    #[cfg(test)]
    #[must_use]
    pub fn with_settings(mut self, settings: Settings, diagnostics: Vec<ConfigDiagnostic>) -> Self {
        let mut loaded = LoadedConfig::from_settings(settings);
        loaded.diagnostics = diagnostics;
        self = self.with_loaded_config(loaded);
        self
    }

    /// Apply a loaded configuration report to the UI shell (builder-style).
    #[must_use]
    pub fn with_loaded_config(mut self, loaded: LoadedConfig) -> Self {
        self.apply_loaded_config(loaded, true);
        self
    }

    /// Keep this machine's presentation settings across a backend's configuration.
    ///
    /// Called when the workspace is somewhere else. A local session never needs
    /// it: there is one configuration and nothing to arbitrate.
    pub(crate) fn adopt_local_presentation(&mut self) {
        self.presentation = Some(crate::app::PresentationSettings {
            color_theme: self.settings.workbench.color_theme.clone(),
            icon_style: self.settings.workbench.icon_style,
        });
    }

    /// Run against a workspace at the other end of a connection: quick-open
    /// walks through the backend (a walk of a local path would list this
    /// machine), preview images are read through it, and views report their
    /// viewports so highlights cross the connection a screenful at a time.
    pub(crate) fn mark_workspace_remote(&mut self) {
        self.workspace_remote = true;
        self.file_index.walk_through_backend();
        self.preview_images.read_through_backend();
    }

    /// Apply a configuration snapshot. Live reload deliberately leaves the startup
    /// panel alone; it is a startup action rather than persistent UI state.
    pub(super) fn apply_loaded_config(&mut self, loaded: LoadedConfig, apply_startup_panel: bool) {
        use karet_session::config::schema::StartupPanel;

        let mut loaded = loaded;
        // Presentation belongs to the machine doing the presenting. A backend's
        // configuration describes the code — its indentation, its linters, its
        // language servers — but it has no standing to say which theme suits the
        // terminal the user is looking at, or whether that terminal has a patched
        // font. Those keys stay with the client that resolved them.
        if let Some(presentation) = self.presentation.clone() {
            loaded.settings.workbench.color_theme = presentation.color_theme;
            loaded.settings.workbench.icon_style = presentation.icon_style;
        }
        let settings = loaded.settings.clone();
        self.config_diagnostics = loaded.diagnostics.clone();
        self.loaded_config = loaded;

        // Theme: the built-in "dark", or a path to a VS Code .json theme —
        // unless the theme picker chose one this session.
        self.apply_configured_theme(&settings.workbench.color_theme);

        if self.icon_override.is_none() {
            self.icon_style = settings.workbench.icon_style.into();
        }

        if apply_startup_panel {
            match settings.workbench.startup_panel {
                StartupPanel::Explorer => {
                    self.sidebar_panel = SidebarPanel::Explorer;
                    self.sidebar_visible = true;
                },
                StartupPanel::Search => {
                    self.sidebar_panel = SidebarPanel::Search;
                    self.sidebar_visible = true;
                },
                StartupPanel::SourceControl => {
                    self.sidebar_panel = SidebarPanel::SourceControl;
                    self.sidebar_visible = true;
                },
                StartupPanel::None => self.sidebar_visible = false,
            }
        }

        // A changed hint setting is the user's latest word: it ends any flip
        // the toggle key made against the old one.
        let inlay_changed = settings.editor.inlay_hints != self.settings.editor.inlay_hints;
        let decorations_turned_on = settings.git.decorations && !self.settings.git.decorations;
        if !settings.git.decorations {
            self.forget_line_changes(None);
        }
        // Changed `lsp` settings reconfigure the language servers, so what a
        // document's old server said it formats on no longer holds.
        if settings.lsp != self.settings.lsp {
            self.forget_on_type_triggers();
        }
        self.file_index.set_excludes(&settings.search.exclude);
        self.settings = settings;
        #[cfg(feature = "terminal")]
        self.forget_removed_tasks();
        if inlay_changed {
            self.inlay_ui.flipped = false;
        }
        self.apply_inlay_visibility();
        self.apply_code_lens_visibility();
        if decorations_turned_on {
            self.request_all_line_changes();
        }
        self.reconcile_auto_save_settings(Instant::now());
    }

    /// Open `path` as the initial tab at startup (used when `karet <file>` is run).
    pub fn open_initial(&mut self, path: &Path) {
        self.open_path(path);
    }

    /// Open `path` as a startup preview without stealing focus from the configured
    /// startup panel.
    pub fn open_initial_preview(&mut self, path: &Path) {
        self.open_path_preview(path, false);
    }

    /// Open `path` at startup and place the caret at 1-based `line`/`col` (from the
    /// `--goto` flag), then focus the editor. The file opens as a permanent tab (or
    /// re-focuses an already-open one); the target is converted to the editor's
    /// 0-based coordinates and clamped into the buffer. A non-text target (image,
    /// binary, …) simply opens with no caret to place.
    pub fn open_startup_goto(&mut self, path: &Path, line: u32, col: u32) {
        // `line`/`col` are 1-based with a minimum of 1; `saturating_sub` maps them to
        // the editor's 0-based coordinates, and `goto` clamps into the buffer.
        let pos = LineCol::new(line.saturating_sub(1), col.saturating_sub(1));
        self.focus_by_file_line(path, pos, true);
    }

    /// Open `path` in a new right split at startup (from the `--split` flag): the
    /// file becomes the sole tab of a fresh pane to the right of the focused pane,
    /// which then takes focus, so repeated calls chain panes left-to-right. When the
    /// layout has no room for another pane (per `can_split` against
    /// [`Self::main_rect`], which the caller seeds with the terminal size before the
    /// first draw), the file opens as a tab in the current pane instead and a
    /// warning notification says so — automation gets its file either way.
    pub fn open_startup_split(&mut self, path: &Path) {
        let from = self.focus_pane();
        if !self
            .layout
            .can_split(from, SplitDir::Right, self.last_frame.main_rect)
        {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            self.notify(
                Report::Refusal,
                NotificationKind::System,
                format!("--split: no room for another pane; opened {name} in the current pane"),
            );
            self.open_path(path);
            return;
        }
        let mut tab = self.open_tab(path);
        tab.view = self.alloc_view();
        self.stash_focused();
        let new_pane = self.layout.split(from, SplitDir::Right);
        self.stored.insert(
            new_pane,
            StoredPane {
                tabs: vec![tab],
                active: 0,
            },
        );
        // `split` already focuses the pane it created; make that explicit, then pull
        // the new pane's tabs live and register its document with the backend.
        self.layout.set_focus(new_pane);
        self.load_focused();
        self.keyboard.focus_editor();
        self.register_doc(self.active);
    }

    /// Open a diff of two arbitrary files as a startup tab (from the `--diff`
    /// flag): `old` renders as the "before" side and `new` as the "after".
    /// `old_text`/`new_text` carry each file's content, already read by the caller
    /// (which fails fast on an unreadable file), with `None` marking non-UTF-8
    /// bytes — either side non-text flags the change binary, rendering the standard
    /// binary-change placeholder. Text diffs are prepared by the backend: the tab
    /// is reserved immediately and the `PrepareDiff` command is sent once the
    /// backend attaches (see [`App::request_pending_startup_diffs`]).
    pub fn open_startup_diff(
        &mut self,
        old: &Path,
        new: &Path,
        old_text: Option<String>,
        new_text: Option<String>,
    ) {
        let name = |p: &Path| {
            p.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("diff")
                .to_string()
        };
        let (old_name, new_name) = (name(old), name(new));
        let title = if old_name == new_name {
            new_name
        } else {
            format!("{old_name} ↔ {new_name}")
        };
        // A binary pair needs no backend round-trip: the placeholder diff is
        // trivially constructible here.
        let file = match (old_text, new_text) {
            (Some(old_text), Some(new_text)) => {
                self.push_tab(Tab::diff(
                    title,
                    new.to_path_buf(),
                    Section::Working,
                    None,
                    self.diff_layout,
                ));
                let view = self.tabs[self.active].view;
                self.pending_startup_diffs
                    .push((view, new.to_path_buf(), old_text, new_text));
                return;
            },
            _ => Box::new(ChangedFile::new(diffs::binary_prepared_change(new))),
        };
        self.push_tab(Tab::diff(
            title,
            new.to_path_buf(),
            Section::Working,
            Some(file),
            self.diff_layout,
        ));
    }

    /// Send the `PrepareDiff` commands for startup two-file diffs. Called once,
    /// right after the backend attaches (the tabs were reserved at CLI time).
    pub(super) fn request_pending_startup_diffs(&mut self) {
        for (view, path, old, new) in std::mem::take(&mut self.pending_startup_diffs) {
            match self.send(VcsCommand::PrepareDiff { path, old, new }) {
                Some(request) => {
                    self.pending_prepared_diffs.insert(request, (view, None));
                },
                None => self.fail_diff_tab(view, "diff backend is unavailable"),
            }
        }
    }

    /// Dispatch a palette command at startup (from the `--command` flag), after
    /// every other startup flag is applied. Runs through the same
    /// [`dispatch`](Self::dispatch) path a key binding or the palette uses, so CLI
    /// automation and interactive use cannot drift.
    pub fn apply_startup_command(&mut self, command: Command) {
        self.dispatch(command);
    }

    /// Run the queued `--command` palette commands, once the backend can serve
    /// them.
    ///
    /// They wait for the active tab's document id and for the first snapshot
    /// that fills it with the document's text. A command that queries or
    /// edits a document — Show Hover, Trigger Suggest, the markdown edits —
    /// returns early without one, so running them while the tab is still
    /// pending silently dropped them. A session whose active tab is not a
    /// pending code tab has nothing to wait for and runs them at once.
    pub(super) fn run_startup_commands_when_ready(&mut self) {
        if self.startup_commands.is_empty() {
            return;
        }
        // Waiting on the document id, or on the text it fills the tab with: a
        // command run against the empty placeholder would act on nothing, at
        // the top of the file.
        let pending = self.tabs.get(self.active).is_some_and(|tab| {
            matches!(&tab.kind, TabKind::Code { doc, .. } if doc.is_none() || tab.fill_caret.is_some())
        });
        if pending {
            return;
        }
        for command in std::mem::take(&mut self.startup_commands) {
            self.apply_startup_command(command);
        }
    }

    /// Apply the CLI's startup focus override after startup tabs are opened.
    /// Show the `--view` surface at startup, before `--focus` is applied so an
    /// explicit focus request still has the last word.
    pub fn apply_startup_view(&mut self, view: crate::cli::ViewChoice) {
        self.select_view(view.into());
        self.startup_surface_requested = true;
    }

    pub fn apply_startup_focus(&mut self, focus: crate::cli::FocusChoice) {
        let focus = match focus {
            crate::cli::FocusChoice::Sidebar if self.sidebar_visible => Focus::Sidebar,
            crate::cli::FocusChoice::Sidebar | crate::cli::FocusChoice::Editor => Focus::Editor,
        };
        self.keyboard.focus_on(focus);
        self.startup_surface_requested = true;
    }

    /// Whether the active tab is a diff (enables diff-specific keys).
    pub(super) fn active_is_diff(&self) -> bool {
        self.tabs.get(self.active).is_some_and(Tab::is_diff)
    }

    /// Whether the active tab's Markdown, SVG or TSV preview fills its pane, hiding the source.
    /// An open merge conflict draws its editor in place of the preview, so it takes
    /// precedence: the keys, scrolling and paste then reach the visible conflict.
    pub(super) fn full_pane_preview_active(&self) -> bool {
        self.tabs.get(self.active).is_some_and(|tab| {
            let full_pane = tab
                .markdown_preview
                .as_ref()
                .is_some_and(|preview| preview.full_pane)
                || tab
                    .table_preview
                    .as_ref()
                    .is_some_and(|preview| preview.full_pane);
            #[cfg(feature = "svg")]
            let full_pane = full_pane
                || tab
                    .svg_preview
                    .as_ref()
                    .is_some_and(|preview| preview.full_pane);
            full_pane && tab.merge_conflict.is_none()
        })
    }

    /// The content kind of the active editor tab, mapping the shell's tab model
    /// down to the coarse [`EditorTab`] the keymap layers on. Read-only scrollable
    /// views ([`EditorTab::Pager`]) scroll on the arrows; a too-large placeholder
    /// gets its own "open anyway" layer; a diff its layout/next-change keys; every
    /// other tab is [`EditorTab::Plain`]. A code tab whose preview fills the
    /// pane is a pager too: its source is hidden, so typing must not edit it.
    pub(super) fn active_editor_tab(&self) -> EditorTab {
        if self.full_pane_preview_active() {
            return EditorTab::Pager;
        }
        match self.tabs.get(self.active).map(|t| &t.kind) {
            Some(TabKind::Diff { .. }) => EditorTab::Diff,
            Some(
                TabKind::CommitLoading { .. }
                | TabKind::Commit { .. }
                | TabKind::Compare { .. }
                | TabKind::StashPreview { .. }
                | TabKind::ServerLog { .. }
                | TabKind::Graph { .. }
                | TabKind::LoadedConfig { .. }
                | TabKind::MarkdownPreview { .. }
                | TabKind::LatexPreview { .. }
                | TabKind::Hex { .. },
            ) => EditorTab::Pager,
            Some(TabKind::LanguageServers(_)) => EditorTab::LanguageServers,
            Some(TabKind::CommitGraph { .. }) => EditorTab::CommitGraph,
            Some(TabKind::Seam(_)) => EditorTab::Seam,
            #[cfg(feature = "terminal")]
            Some(TabKind::Terminal(_)) => EditorTab::Terminal,
            Some(TabKind::Placeholder {
                kind: FileKind::TooLarge { .. },
                ..
            }) => EditorTab::Oversize,
            None | Some(TabKind::Welcome | TabKind::Code { .. } | TabKind::Placeholder { .. }) => {
                EditorTab::Plain
            },
            #[cfg(feature = "images")]
            Some(TabKind::Image { .. }) => EditorTab::Plain,
            #[cfg(feature = "pdf")]
            Some(TabKind::Document { .. }) => EditorTab::Plain,
        }
    }

    /// The pane that currently holds keyboard focus — the single value that
    /// determines which keybinding layer is live.
    pub(crate) fn focus_target(&self) -> FocusTarget {
        FocusTarget::from(
            self.keyboard.focus(),
            self.sidebar_panel,
            self.active_editor_tab(),
            self.view,
        )
    }

    /// Whether the active frame should suppress the editor's cell caret because the
    /// app will draw the Kitty graphics caret after ratatui flushes the frame.
    pub(crate) fn graphical_cursor_enabled(&self) -> bool {
        // A modal preset's Normal mode puts the cursor *on* a character, which
        // the cell caret's block shows and the graphical bar would not.
        if matches!(
            self.vi_editing(),
            crate::keymap::Editing::VimNormal | crate::keymap::Editing::HelixNormal
        ) {
            return false;
        }
        let configured =
            self.tabs
                .get(self.active)
                .map_or(self.settings.editor.graphical_cursor, |tab| {
                    self.settings
                        .editor
                        .for_language(tab.config_file_type())
                        .graphical_cursor()
                });
        match configured {
            Some(false) => false,
            Some(true) => self.graphical_cursor_compatible(),
            None => self.graphical_cursor_compatible(),
        }
    }

    pub(super) fn graphical_cursor_compatible(&self) -> bool {
        self.caps.kitty_keyboard
            && self.caps.kitty_graphics
            && self.caps.graphics == GraphicsProtocol::Kitty
    }
}

#[cfg(test)]
mod tests {
    use crate::app::tests::support::app;
    use crate::cli::FocusChoice;
    use crate::keymap::Focus;

    /// `--focus sidebar` lands on the sidebar only when it is showing; a hidden
    /// sidebar, or `--focus editor`, leaves the editor focused whatever had focus.
    #[test]
    fn startup_focus_honours_a_visible_sidebar_only() {
        let rows = [
            (FocusChoice::Sidebar, true, Focus::Editor, Focus::Sidebar),
            (FocusChoice::Sidebar, false, Focus::Sidebar, Focus::Editor),
            (FocusChoice::Editor, true, Focus::Sidebar, Focus::Editor),
            (FocusChoice::Editor, false, Focus::Editor, Focus::Editor),
        ];
        for (choice, visible, before, expect) in rows {
            let mut app = app();
            app.sidebar_visible = visible;
            app.keyboard.focus_on(before);
            app.apply_startup_focus(choice);
            assert_eq!(
                app.keyboard.focus(),
                expect,
                "{choice:?} with sidebar visible={visible}"
            );
        }
    }
}
