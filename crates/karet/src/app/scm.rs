pub(crate) mod aicommit;
mod branches;
pub(crate) mod commit_box;

use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;

use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use karet_core::NotificationKind;
use karet_session::ChangeSummary;
use karet_session::Command as SessionCommand;
use karet_session::DocumentId;
use karet_session::RangeSpec;
use karet_session::RequestId;
use karet_session::SaveCause;
use karet_session::VcsAction;
use karet_session::VcsCommand;
use karet_vcs::Commit;

use crate::app::App;
use crate::app::GRAPH_LOG_PAGE;
use crate::app::SCM_LOG_PAGE;
use crate::app::confirm::ConfirmAction;
use crate::app::confirm::describe_paths;
use crate::app::notifications::Report;
use crate::app::state::CommitInput;
use crate::app::state::LiveBlame;
use crate::command::Command;
use crate::keymap::SidebarPanel;
use crate::overlay::Overlay;
use crate::paths::canonical_nearest as canonical;
use crate::pending::Pending;
use crate::tab::Section;
use crate::tab::Tab;
use crate::tab::TabKind;

impl App {
    /// Refresh branch, remote, recovery, and stash facts without blocking the UI.
    pub(super) fn request_repository_snapshot(&mut self) {
        if self.scm.repository_loading_since.is_some() {
            return;
        }
        self.scm.repository_loading_since = Some(Pending::start());
        self.scm.repository_request = self.send(VcsCommand::RepositorySnapshot);
    }

    /// Submit one ordered repository action.
    pub(super) fn run_vcs_action(&mut self, action: VcsAction) {
        if self
            .send(VcsCommand::Action {
                action: action.clone(),
            })
            .is_some()
        {
            self.scm.operation = Some(action);
        }
    }

    /// Refuse to change the worktree while any editor has unsaved content, offering
    /// the explicit save-all path instead.
    pub(super) fn guard_branch_switch(&mut self, target: karet_vcs::BranchTarget) {
        let dirty = self.all_tabs().filter(|tab| tab.dirty).count();
        if dirty > 0 {
            self.confirm_action(
                format!("Switch branch with {dirty} unsaved editor(s)?"),
                "Switching moves the worktree under your unsaved edits. Saving \
                 first writes every dirty editor to disk, then switches.",
                "Stay here",
                "Save all and switch",
                ConfirmAction::SaveAndSwitch(target),
            );
        } else {
            self.run_vcs_action(VcsAction::SwitchBranch(target));
        }
    }

    /// Save every distinct dirty document and park the switch until all answers arrive.
    pub(super) fn save_then_switch(&mut self, target: karet_vcs::BranchTarget) {
        let mut docs: Vec<DocumentId> = self
            .all_tabs()
            .filter(|tab| tab.dirty)
            .filter_map(Self::tab_doc)
            .collect();
        docs.sort();
        docs.dedup();
        let action = VcsAction::SwitchBranch(target);
        if self.save_docs(&docs, SaveCause::Manual) == 0 {
            self.run_vcs_action(action);
        } else {
            self.vcs_after_save = Some(action);
            self.notify_progress(
                NotificationKind::Vcs,
                Self::SAVE_BATCH_TAG.to_string(),
                format!("saving {} editor(s) before switching…", docs.len()),
                None,
            );
        }
    }

    /// Open the discoverable overflow menu for repository workflows.
    pub(super) fn open_scm_menu(&mut self) {
        let mut commands = vec![
            Command::ScmSync,
            Command::ScmSwitchBranch,
            Command::ScmCreateBranch,
            Command::ScmPickPullRequest,
            Command::ScmUndoCommit,
            Command::ScmStash,
            Command::ScmManageStashes,
            Command::ScmPublish,
            Command::ScmRenameBranch,
            Command::ScmDeleteBranch,
            Command::ScmDeleteRemoteBranch,
            Command::ScmRefresh,
            Command::ScmFetch,
        ];
        if let Some(operation) = self
            .scm
            .repository
            .as_ref()
            .and_then(|snapshot| snapshot.state.operation)
        {
            commands.insert(0, Command::ScmAbort);
            commands.insert(0, Command::ScmContinue);
            if !matches!(operation, karet_vcs::RepositoryOperation::Merge) {
                commands.insert(2, Command::ScmSkip);
            }
        }
        self.open_overlay(Overlay::commands("Source Control", commands));
    }

    /// Request live blame when its document/version/cursor anchor changed.
    pub(super) fn request_live_blame(&mut self) {
        if !self.settings.git.blame {
            self.live_blame = None;
            self.pending_blame = None;
            self.failed_blame = None;
            return;
        }
        let target = self.tabs.get(self.active).and_then(|tab| match &tab.kind {
            TabKind::Code {
                doc: Some(doc),
                buffer,
                ..
            } => Some((*doc, buffer.version(), tab.editor.cursor().line)),
            _ => None,
        });
        let Some((doc, version, line)) = target else {
            self.live_blame = None;
            self.pending_blame = None;
            self.failed_blame = None;
            return;
        };
        if self.failed_blame == Some((doc, version, line)) {
            return;
        }
        self.failed_blame = None;
        if self
            .live_blame
            .as_ref()
            .is_some_and(|blame| blame.doc == doc && blame.version == version && blame.line == line)
        {
            return;
        }
        self.live_blame = None;
        // Let the one in-flight computation finish instead of queueing a full blame
        // for every intermediate cursor row. Its result handler immediately requests
        // the latest anchor when the cursor has moved in the meantime.
        if self.pending_blame.is_some() {
            return;
        }
        if let Some(id) = self.send(VcsCommand::Blame { doc, version, line }) {
            self.pending_blame = Some((id, doc, version, line));
        }
    }

    /// Toggle current-line blame and persist the user setting.
    pub(super) fn toggle_live_blame(&mut self) {
        self.apply_blame_setting(!self.settings.git.blame);
    }

    /// Open the attributed commit for the current line in the standard commit tab.
    ///
    /// With no attributed commit, state why when blame failed: inline blame
    /// raises nothing on failure, so this is where the reason surfaces.
    pub(super) fn open_live_blame_detail(&mut self) {
        let hash = self
            .live_blame
            .as_ref()
            .and_then(LiveBlame::commit_hash)
            .map(str::to_string);
        if let Some(hash) = hash {
            self.open_commit(hash);
        } else if let Some(reason) = self.blame_failure.reason.clone() {
            self.notify(
                Report::Refusal,
                NotificationKind::Vcs,
                format!("no blame: {reason}"),
            );
        }
    }

    fn apply_blame_setting(&mut self, enabled: bool) {
        self.settings.git.blame = enabled;
        self.loaded_config.settings.git.blame = enabled;
        // The persistent write runs on the backend; a failure comes back as an
        // ordinary notification event.
        self.send_command(VcsCommand::SetBlameEnabled { enabled });
        self.pending_blame = None;
        self.failed_blame = None;
        self.live_blame = None;
        self.request_live_blame();
        let label = if enabled { "on" } else { "off" };
        self.notify(
            Report::Outcome,
            NotificationKind::Vcs,
            format!("inline blame: {label}"),
        );
    }

    // --- source control ---------------------------------------------------

    /// Request one page of the commit log starting at `skip`, unless one is already
    /// in flight. The result arrives as [`SessionEvent::VcsLog`].
    pub(super) fn request_scm_log(&mut self, skip: usize) {
        if self.scm.log_loading {
            return;
        }
        self.scm.log_loading = true;
        self.scm.log_loading_since = Some(Pending::start());
        self.send_command(VcsCommand::Log {
            skip,
            limit: SCM_LOG_PAGE,
        });
    }

    /// Fetch the next page of the commit log (from the end of what is loaded).
    pub(super) fn load_more_scm_log(&mut self) {
        if self.scm.log_has_more {
            let skip = self.scm.log.len();
            self.request_scm_log(skip);
        }
    }

    /// Open the commit view for `rev` (a hash or ref) immediately, fill metadata when
    /// [`SessionEvent::CommitDetailReady`] arrives, then fill changed files when
    /// [`SessionEvent::CommitReady`] arrives.
    pub(super) fn open_commit(&mut self, rev: String) {
        self.push_tab(Tab::commit_loading(rev.clone()));
        let view = self.tabs[self.active].view;
        if let Some(id) = self.send(VcsCommand::CommitDetail { rev }) {
            self.pending_commit_detail.insert(id, view);
        }
    }

    /// Open the full-screen commit graph browser and request its first history page.
    pub(super) fn open_commit_graph(&mut self) {
        self.push_tab(Tab::commit_graph(None, "Commits"));
        let view = self.tabs[self.active].view;
        if let Some(id) = self.send(VcsCommand::Log {
            skip: 0,
            limit: GRAPH_LOG_PAGE,
        }) {
            self.graph_log_reqs.insert(id, view);
        }
        // The header reads branch/upstream/divergence from the repository snapshot.
        self.request_repository_snapshot();
    }

    /// Open the graph browser scoped to the active file's history (`git log -- file`).
    pub(super) fn open_file_history(&mut self) {
        let Some(path) = self
            .tabs
            .get(self.active)
            .and_then(Tab::path)
            .map(Path::to_path_buf)
        else {
            self.notify(
                Report::Refusal,
                NotificationKind::Vcs,
                "file history: open a file first",
            );
            return;
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("history")
            .to_string();
        self.push_tab(Tab::commit_graph(Some(path.clone()), format!("⌥ {name}")));
        let view = self.tabs[self.active].view;
        if let Some(id) = self.send(VcsCommand::FileHistory {
            path,
            skip: 0,
            limit: GRAPH_LOG_PAGE,
        }) {
            self.graph_log_reqs.insert(id, view);
        }
        self.request_repository_snapshot();
    }

    /// Open the go-to-commit input; the typed revision resolves via [`open_commit`].
    pub(super) fn open_rev_input(&mut self) {
        self.rev_input = Some(String::new());
    }

    /// Cancel the go-to-commit input.
    pub(super) fn rev_cancel(&mut self) {
        self.rev_input = None;
        self.notify(
            Report::Outcome,
            NotificationKind::Vcs,
            "go to commit cancelled",
        );
    }

    /// Submit the typed revision: open a range when it contains `..`/`...`, otherwise the
    /// single commit; re-prompt when empty.
    pub(super) fn rev_submit(&mut self) {
        let rev = self.rev_input.take().unwrap_or_default().trim().to_string();
        if rev.is_empty() {
            self.rev_input = Some(String::new());
            self.notify(
                Report::Refusal,
                NotificationKind::Vcs,
                "go to commit: enter a hash, ref, or range (a..b, a...b)",
            );
        } else if let Some((base, head, merge_base)) = parse_rev_range(&rev) {
            self.open_range(RangeSpec::Between {
                base,
                head,
                merge_base,
            });
        } else {
            self.open_commit(rev);
        }
    }

    /// Edit the go-to-commit revision with an unbound key (backspace / printable).
    pub(super) fn rev_edit(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Backspace => {
                if let Some(rev) = self.rev_input.as_mut() {
                    rev.pop();
                }
            },
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(rev) = self.rev_input.as_mut() {
                    rev.push(c);
                }
            },
            _ => {},
        }
    }
    /// Submit a fire-and-forget backend command (the answering event, if any, is
    /// Submit a backend command and return its [`RequestId`], so the answering
    /// event can be correlated — the one submission primitive (a failed or
    /// backend-less submission notifies and returns `None`).
    pub(super) fn send(&mut self, command: impl Into<SessionCommand>) -> Option<RequestId> {
        let (id, result) = {
            let backend = self.backend.as_ref()?;
            let id = backend.next_id();
            (id, backend.send(id, command.into()))
        };
        match result {
            Ok(()) => Some(id),
            Err(e) => {
                self.notify_backend_error(e);
                None
            },
        }
    }

    /// Submit a backend command whose answer needs no correlation.
    pub(super) fn send_command(&mut self, command: impl Into<SessionCommand>) {
        let _ = self.send(command);
    }

    /// Send a path-scoped Source-Control command for the current selection.
    pub(super) fn scm_send_paths(&mut self, make: impl FnOnce(Vec<PathBuf>) -> VcsCommand) {
        let paths = self.scm.selected_paths();
        if paths.is_empty() {
            return;
        }
        self.send_command(make(paths));
    }

    /// Toggle staging for the selection. A multi-file selection may span both
    /// groups, so partition it by section: staged rows are unstaged, working rows
    /// are staged.
    pub(super) fn scm_toggle_stage(&mut self) {
        let mut to_stage = Vec::new();
        let mut to_unstage = Vec::new();
        for i in self.scm.selection.selected_indices() {
            let Some(change) = self.scm.changes.get(i) else {
                continue;
            };
            match self.scm.section(i) {
                Section::Staged => to_unstage.push(change.path.clone()),
                Section::Working => to_stage.push(change.path.clone()),
            }
        }
        if !to_unstage.is_empty() {
            self.send_command(VcsCommand::Unstage { paths: to_unstage });
        }
        if !to_stage.is_empty() {
            self.send_command(VcsCommand::Stage { paths: to_stage });
        }
    }

    /// Extend the focused list panel's range selection by `delta` rows.
    pub(super) fn sidebar_select_extend(&mut self, delta: i32) {
        match self.sidebar_panel {
            SidebarPanel::Explorer => {
                self.explorer.ensure_built(&self.root);
                self.explorer.select_extend(delta);
            },
            SidebarPanel::SourceControl => self.scm.selection.extend_by(delta),
            SidebarPanel::Search
            | SidebarPanel::Spelling
            | SidebarPanel::Todos
            | SidebarPanel::Debug
            | SidebarPanel::Problems
            | SidebarPanel::Hierarchy => {},
        }
    }

    /// Toggle the cursor row in the focused list panel's selection.
    pub(super) fn sidebar_select_toggle(&mut self) {
        match self.sidebar_panel {
            SidebarPanel::Explorer => {
                self.explorer.ensure_built(&self.root);
                self.explorer.mark_toggle();
            },
            SidebarPanel::SourceControl => self.scm.selection.toggle_cursor(),
            SidebarPanel::Search
            | SidebarPanel::Spelling
            | SidebarPanel::Todos
            | SidebarPanel::Debug
            | SidebarPanel::Problems
            | SidebarPanel::Hierarchy => {},
        }
    }

    /// Select every row in the focused list panel.
    pub(super) fn sidebar_select_all(&mut self) {
        match self.sidebar_panel {
            SidebarPanel::Explorer => {
                self.explorer.ensure_built(&self.root);
                self.explorer.select_all();
            },
            SidebarPanel::SourceControl => self.scm.selection.select_all(),
            SidebarPanel::Search
            | SidebarPanel::Spelling
            | SidebarPanel::Todos
            | SidebarPanel::Debug
            | SidebarPanel::Problems
            | SidebarPanel::Hierarchy => {},
        }
    }

    /// Focus the permanent commit-message editor.
    pub(super) fn scm_open_commit_input(&mut self) {
        self.sidebar_visible = true;
        self.sidebar_panel = SidebarPanel::SourceControl;
        self.keyboard.focus_commit_box();
    }

    /// Ask before throwing away the working-tree changes to the selection.
    pub(super) fn scm_arm_discard(&mut self) {
        let paths = self.scm.selected_paths();
        if paths.is_empty() {
            return;
        }
        let body = format!(
            "Throws away every uncommitted change to {}. This cannot be undone.",
            describe_paths(&paths, &self.root)
        );
        let title = format!("Discard changes to {} file(s)?", paths.len());
        self.confirm_action(
            title,
            body,
            "Keep changes",
            "Discard",
            ConfirmAction::DiscardPaths(paths),
        );
    }

    /// Blur the commit editor while preserving its draft.
    pub(super) fn commit_cancel(&mut self) {
        // Esc stops a running generation before it blurs the field: while an
        // agent is working, "stop that" is what the key is reaching for, and the
        // draft is not going anywhere.
        if self.commit_generate_cancel() {
            return;
        }
        self.keyboard.release_commit_box();
        self.notify(
            Report::Outcome,
            NotificationKind::Vcs,
            "commit message kept as a draft",
        );
    }

    /// Submit the commit message (or report that one is required).
    pub(super) fn commit_submit(&mut self) {
        if self.commit_input.pending.is_some() {
            self.notify(
                Report::Refusal,
                NotificationKind::Vcs,
                "commit already in progress",
            );
            return;
        }
        if self.scm.staged_count == 0 {
            self.notify(
                Report::Refusal,
                NotificationKind::Vcs,
                "commit: stage changes first",
            );
            return;
        }
        let message = self.commit_input.text.trim().to_string();
        if message.is_empty() {
            self.notify(
                Report::Refusal,
                NotificationKind::Vcs,
                "commit: message required",
            );
            return;
        }
        if let Some(id) = self.send(VcsCommand::Commit { message }) {
            self.commit_input.pending = Some(id);
            self.notify_progress(
                NotificationKind::Vcs,
                Self::VCS_COMMIT_TAG.to_string(),
                "committing…",
                None,
            );
            // A fresh log per commit. The console itself stays shut until there
            // is something in it — see `app::commit_console`.
            self.commit_console_reset();
        }
    }

    /// Edit the multiline commit message with an unbound text-field key.
    pub(super) fn commit_edit(&mut self, key: KeyEvent) {
        if matches!(key.code, KeyCode::Enter) && key.modifiers.contains(KeyModifiers::SUPER) {
            self.commit_submit();
            return;
        }
        // Any key that moves the caret re-engages caret-following, ending a
        // deliberate scroll away from it.
        self.commit_input.scrolled_away = false;
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let command = key.modifiers.contains(KeyModifiers::SUPER);
        match key.code {
            KeyCode::Backspace => self.commit_input.backspace(alt || ctrl),
            KeyCode::Delete => self.commit_input.delete(alt || ctrl),
            KeyCode::Left if command => self.commit_input.move_home(shift),
            KeyCode::Right if command => self.commit_input.move_end(shift),
            KeyCode::Up if command => self.commit_input.move_document_start(shift),
            KeyCode::Down if command => self.commit_input.move_document_end(shift),
            KeyCode::Left if alt || ctrl => self.commit_input.move_word_left(shift),
            KeyCode::Right if alt || ctrl => self.commit_input.move_word_right(shift),
            KeyCode::Left => self.commit_input.move_left(shift),
            KeyCode::Right => self.commit_input.move_right(shift),
            KeyCode::Home if ctrl => self.commit_input.move_document_start(shift),
            KeyCode::End if ctrl => self.commit_input.move_document_end(shift),
            KeyCode::Home => self.commit_input.move_home(shift),
            KeyCode::End => self.commit_input.move_end(shift),
            KeyCode::Up => self.commit_input.move_vertical(-1, shift),
            KeyCode::Down => self.commit_input.move_vertical(1, shift),
            KeyCode::Enter => self.commit_input.insert_char('\n'),
            KeyCode::Char('a' | 'A') if ctrl || command => self.commit_input.select_all(),
            KeyCode::Char(c)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                self.commit_input.insert_char(c);
            },
            _ => {},
        }
    }

    /// Insert pasted text at the commit editor's caret, normalizing line endings.
    pub(super) fn commit_paste(&mut self, text: &str) {
        self.commit_input.scrolled_away = false;
        self.commit_input
            .insert_text(&text.replace("\r\n", "\n").replace('\r', "\n"));
    }

    /// Discard the working-tree changes to `paths`, once confirmed.
    pub(super) fn discard_paths(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.send_command(VcsCommand::Discard { paths });
        // Its own tag, not the shared operation one: a discard answers with a
        // status refresh rather than an operation-finished event, so it is retired
        // from `on_vcs_status` — and that fires for unrelated worktree changes too,
        // which must not take a running fetch's card with it.
        self.notify_progress(
            NotificationKind::Vcs,
            Self::VCS_DISCARD_TAG.to_string(),
            format!("discarding changes to {count} file(s)…"),
            None,
        );
    }

    /// Replace the Source-Control panel state from a fresh backend status,
    /// reconciling the existing selection against the new row count.
    pub(super) fn apply_vcs_status(
        &mut self,
        staged: Vec<ChangeSummary>,
        working: Vec<ChangeSummary>,
    ) {
        let conflicted: HashSet<PathBuf> = working
            .iter()
            .filter(|change| change.status == karet_vcs::StatusKind::Conflicted)
            .map(|change| {
                if change.path.is_absolute() {
                    canonical(&change.path)
                } else {
                    canonical(&self.root.join(&change.path))
                }
            })
            .collect();
        let staged_count = staged.len();
        let mut changes = staged;
        changes.extend(working);
        self.scm.changes = changes;
        self.scm.staged_count = staged_count;
        self.scm.selection.set_len(self.scm.changes.len());
        for tab in self.all_tabs_mut() {
            let resolved = tab.merge_conflict.is_some()
                && tab
                    .path()
                    .is_none_or(|path| !conflicted.contains(&canonical(path)));
            if resolved {
                tab.merge_conflict = None;
                if let Some(title) = tab.title.strip_prefix("⚠ ") {
                    tab.title = title.to_string();
                }
            }
        }
    }

    /// Apply a fetched commit-log page: the first page (`skip == 0`) replaces the
    /// log; a later page appends. Guards against duplicate appends if a page is
    /// re-delivered.
    pub(super) fn apply_vcs_log(&mut self, skip: usize, commits: Vec<Commit>, has_more: bool) {
        self.scm.log_loading = false;
        self.scm.log_loading_since = None;
        self.scm.log_has_more = has_more;
        if skip == 0 {
            // A fresh first page (initial load or a reconciliation reset) replaces the
            // log; scroll back to the top so the newest commits are in view.
            self.scm.log = commits;
            self.scm_ui.commits_offset = 0;
        } else if skip == self.scm.log.len() {
            self.scm.log.extend(commits);
        }
    }

    /// Prepend newly-observed commits reported by the backend (an external commit
    /// picked up via file-watching). Duplicates are dropped, and the viewport is
    /// nudged so the user's position in the older history is preserved.
    pub(super) fn apply_vcs_commits_prepended(&mut self, mut commits: Vec<Commit>) {
        let known: HashSet<&str> = self.scm.log.iter().map(|c| c.hash.as_str()).collect();
        commits.retain(|c| !known.contains(c.hash.as_str()));
        let inserted = commits.len();
        if inserted == 0 {
            return;
        }
        let fresh = commits.clone();
        commits.append(&mut self.scm.log);
        self.scm.log = commits;
        // If the user had scrolled into the log, shift down so the same commits stay
        // put; at the top (offset 0) keep them at the newest.
        if self.scm_ui.commits_offset > 0 {
            self.scm_ui.commits_offset += inserted;
        }
        self.prepend_graph_commits(&fresh);
    }

    /// Mirror newly-observed commits into every open whole-repository graph view, so a
    /// commit made elsewhere shows up without reopening the view.
    ///
    /// File-history views are left alone: their log is `git log -- <path>`, and a new
    /// tip only belongs there if it touched that file — which this event doesn't say.
    fn prepend_graph_commits(&mut self, fresh: &[Commit]) {
        for tab in self.all_tabs_mut() {
            let TabKind::CommitGraph {
                history_path: None,
                commits,
                rails,
                selected,
                list_offset,
                ..
            } = &mut tab.kind
            else {
                continue;
            };
            let known: HashSet<&str> = commits.iter().map(|c| c.hash.as_str()).collect();
            let add: Vec<Commit> = fresh
                .iter()
                .filter(|c| !known.contains(c.hash.as_str()))
                .cloned()
                .collect();
            if add.is_empty() {
                continue;
            }
            let inserted = add.len();
            let mut merged = add;
            merged.append(commits);
            *commits = merged;
            // The lane layout is sequential from the tip, so a new tip invalidates it.
            *rails = crate::tab::commit_rails(commits);
            // Keep the viewport and the selection on the same commits they were on.
            if *list_offset > 0 {
                *list_offset = list_offset.saturating_add(u16::try_from(inserted).unwrap_or(0));
            }
            *selected = selected.saturating_add(inserted);
        }
    }
}

impl CommitInput {
    fn insert_char(&mut self, character: char) {
        self.edit.insert(&mut self.text, &character.to_string());
    }

    fn insert_text(&mut self, text: &str) {
        self.edit.insert(&mut self.text, text);
    }

    fn backspace(&mut self, word: bool) {
        self.edit.backspace(&mut self.text, word);
    }

    fn delete(&mut self, word: bool) {
        self.edit.delete(&mut self.text, word);
    }

    fn move_left(&mut self, extend: bool) {
        self.edit.move_left(&self.text, extend);
    }

    fn move_right(&mut self, extend: bool) {
        self.edit.move_right(&self.text, extend);
    }

    fn move_word_left(&mut self, extend: bool) {
        self.edit.move_word_left(&self.text, extend);
    }

    fn move_word_right(&mut self, extend: bool) {
        self.edit.move_word_right(&self.text, extend);
    }

    fn move_home(&mut self, extend: bool) {
        self.edit.move_start(&self.text, false, extend);
    }

    fn move_end(&mut self, extend: bool) {
        self.edit.move_end(&self.text, false, extend);
    }

    fn move_document_start(&mut self, extend: bool) {
        self.edit.move_start(&self.text, true, extend);
    }

    fn move_document_end(&mut self, extend: bool) {
        self.edit.move_end(&self.text, true, extend);
    }

    fn move_vertical(&mut self, delta: i8, extend: bool) {
        self.edit.move_vertical(&self.text, delta, extend);
    }

    fn select_all(&mut self) {
        self.edit.select_all(&self.text);
    }

    pub(super) fn place_cursor(&mut self, column: u16, row: u16, width: u16, extend: bool) {
        self.scrolled_away = false;
        self.edit
            .place_cursor(&self.text, column, row, width, extend);
    }
}

/// Parse a revision-range spec typed into the go-to-commit input into
/// `(base, head, merge_base)`, or `None` when it is a single revision.
///
/// A three-dot `a...b` selects the merge-base range; a two-dot `a..b` the raw tips. An
/// omitted side defaults to `HEAD` (matching git: `..b`, `a..`). Whitespace is trimmed.
pub(super) fn parse_rev_range(input: &str) -> Option<(String, String, bool)> {
    // Three-dot first: "..." also contains "..".
    let (sep, merge_base) = if input.contains("...") {
        ("...", true)
    } else if input.contains("..") {
        ("..", false)
    } else {
        return None;
    };
    let (base, head) = input.split_once(sep)?;
    let side = |s: &str| {
        let s = s.trim();
        if s.is_empty() { "HEAD" } else { s }.to_string()
    };
    Some((side(base), side(head), merge_base))
}
