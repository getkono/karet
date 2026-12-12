//! VCS-domain backend-event handlers: status, operations, blame, logs, and
//! the commit family. Called only from the [`App::on_backend_event`] router.

use std::path::Path;

use karet_core::BlameAttribution;
use karet_core::Decoration;
use karet_core::NotificationKind;
use karet_session::ChangeSummary;
use karet_session::DocumentId;
use karet_session::GithubCommand;
use karet_session::GithubPage;
use karet_session::GithubPullRequest;
use karet_session::GithubVerification;
use karet_session::PreparedChange;
use karet_session::RequestId;
use karet_session::VcsAction;
use karet_session::VcsCommand;
use karet_session::VcsOutcome;
use karet_vcs::Commit;
use karet_vcs::CommitDetail;

use crate::app::App;
use crate::app::confirm::ConfirmAction;
use crate::app::notifications::Report;
use crate::app::state::CloseRequest;
use crate::app::state::CommitInput;
use crate::app::state::LiveBlame;
use crate::overlay::Overlay;
use crate::tab::Tab;
use crate::tab::TabKind;

impl App {
    /// Adopt a fresh working-tree status, dropping every cache it invalidates.
    pub(super) fn on_vcs_status(
        &mut self,
        staged: Vec<ChangeSummary>,
        working: Vec<ChangeSummary>,
    ) {
        // Commits and branch switches change every cached repository
        // fact (head, tracked-ness); drop them and re-resolve on demand.
        self.remote_facts.clear();
        // A fresh status is how a write with no outcome event of its own (a
        // discard) reports that it finished. Only the discard tag: this also fires
        // for unrelated worktree changes, and a fetch or a rebase still running
        // must keep its card.
        self.notifications.dismiss_tagged(Self::VCS_DISCARD_TAG);

        self.live_blame = None;
        self.pending_blame = None;
        self.failed_blame = None;
        // A commit, stage, or checkout moves `HEAD` under every open buffer.
        self.request_all_line_changes();
        self.apply_vcs_status(staged, working);
    }

    /// Ask for `doc`'s uncommitted-line gutter markers, keeping at most one
    /// request in flight per document: one asked for while another runs is
    /// re-sent when that answers, so a burst of edits costs two comparisons.
    pub(in crate::app) fn request_line_changes(&mut self, doc: DocumentId) {
        if !self.settings.git.decorations {
            return;
        }
        if self.docs.line_changes_pending.contains_key(&doc) {
            self.docs.line_changes_rerun.insert(doc);
            return;
        }
        if let Some(id) = self.send(VcsCommand::LineChanges { doc }) {
            self.docs.line_changes_pending.insert(doc, id);
        }
    }

    /// Refresh the gutter markers of every open document.
    pub(in crate::app) fn request_all_line_changes(&mut self) {
        let mut docs: Vec<DocumentId> = self.all_tabs().filter_map(Self::tab_doc).collect();
        docs.sort();
        docs.dedup();
        for doc in docs {
            self.request_line_changes(doc);
        }
    }

    /// Adopt the markers answering this document's in-flight request; an answer
    /// to anything else (a closed document, a superseded request) is dropped.
    pub(super) fn on_line_changes(
        &mut self,
        id: Option<RequestId>,
        doc: DocumentId,
        markers: Vec<Decoration>,
    ) {
        if id.is_none() || self.docs.line_changes_pending.get(&doc) != id.as_ref() {
            return;
        }
        self.docs.line_changes_pending.remove(&doc);
        if self.settings.git.decorations {
            self.docs.line_changes.insert(doc, markers);
        }
        if self.docs.line_changes_rerun.remove(&doc) {
            self.request_line_changes(doc);
        }
    }

    /// Drop every held marker and request, after the setting turns them off or
    /// the document closes.
    pub(in crate::app) fn forget_line_changes(&mut self, doc: Option<DocumentId>) {
        match doc {
            Some(doc) => {
                self.docs.line_changes.remove(&doc);
                self.docs.line_changes_pending.remove(&doc);
                self.docs.line_changes_rerun.remove(&doc);
            },
            None => {
                self.docs.line_changes.clear();
                self.docs.line_changes_pending.clear();
                self.docs.line_changes_rerun.clear();
            },
        }
    }

    /// Fill a reserved conflict view's two committed sides.
    pub(super) fn on_merge_conflict_ready(
        &mut self,
        id: Option<RequestId>,
        path: &Path,
        current: String,
        incoming: String,
    ) {
        let destination = id.and_then(|request| self.pending_merge_conflicts.remove(&request));
        if let Some((view, expected)) = destination
            && expected == path
            && let Some(tab) = self.all_tabs_mut().find(|tab| tab.view == view)
            && let Some(conflict) = tab.merge_conflict.as_mut()
        {
            conflict.finish(current, incoming);
        }
    }

    /// Finish a repository mutation: route recoverable failures to their
    /// confirmation prompts, report outcomes, and resume a parked quit.
    pub(super) fn on_vcs_operation_finished(
        &mut self,
        action: VcsAction,
        outcome: Option<VcsOutcome>,
        error: Option<String>,
    ) {
        self.scm.operation = None;
        let resume_quit = self.operation_blocker.take().is_some();
        // The operation is over however it ended, so its progress card goes now.
        // Clearing here rather than in each arm is what keeps a silent outcome
        // (a preview tab, an unhandled variant) from orphaning the card forever.
        self.notifications.dismiss_tagged(Self::VCS_OPERATION_TAG);
        if let Some(error) = error {
            match action {
                VcsAction::SwitchBranch(target)
                    if error.contains("local changes")
                        || error.contains("would be overwritten") =>
                {
                    self.confirm_action(
                        "Switch blocked by local changes",
                        "Git refused the switch because uncommitted changes would \
                         be overwritten. Stashing sets them aside, switches, and \
                         leaves the stash for you to pop.",
                        "Stay here",
                        "Stash and switch",
                        ConfirmAction::StashAndSwitch(target),
                    );
                },
                VcsAction::UndoCommit {
                    allow_upstream: false,
                } if error.contains("already present upstream") => {
                    self.confirm_action(
                        "Undo a commit that is already pushed?",
                        "This commit exists on the remote. Undoing it here rewrites \
                         local history, so the branch will need a force-push and \
                         anyone who pulled it will diverge.",
                        "Keep the commit",
                        "Undo anyway",
                        ConfirmAction::UndoPublishedCommit,
                    );
                },
                _ => self.notify(Report::Failure, NotificationKind::Vcs, error),
            }
        } else if let Some(outcome) = outcome {
            match outcome {
                VcsOutcome::NeedsPublish => {
                    self.publish_current_branch();
                },
                VcsOutcome::PullRequestUpdated => {
                    self.notify(
                        Report::Outcome,
                        NotificationKind::Vcs,
                        "pull request branch updated",
                    );
                },
                VcsOutcome::PullRequestCheckedOut { branch } => {
                    self.notify(
                        Report::Outcome,
                        NotificationKind::Vcs,
                        format!("switched to {branch}"),
                    );
                },
                VcsOutcome::CommitUndone { commit, .. } => {
                    let short: String = commit.chars().take(7).collect();
                    self.notify(
                        Report::Outcome,
                        NotificationKind::Vcs,
                        format!("undid commit {short}"),
                    );
                },
                VcsOutcome::StashCreated(true) => {
                    self.notify(
                        Report::Outcome,
                        NotificationKind::Vcs,
                        "stashed local changes",
                    );
                },
                // Nothing was stashed: the command was understood and declined, so
                // it is a refusal rather than a stash that happened.
                VcsOutcome::StashCreated(false) => {
                    self.notify(Report::Refusal, NotificationKind::Vcs, "no local changes");
                },
                VcsOutcome::StashPreview { reference, patch } => {
                    self.push_tab(Tab::stash_preview(&reference, patch));
                },
                VcsOutcome::Completed => {
                    self.notify(
                        Report::Outcome,
                        NotificationKind::Vcs,
                        "source control operation completed",
                    );
                },
                _ => {},
            }
        }
        if resume_quit {
            self.guarded_close(CloseRequest::Quit);
        }
    }

    /// Adopt a blame answer if it still matches the pending request and the
    /// active document, version, and cursor line.
    pub(super) fn on_blame_result(
        &mut self,
        id: Option<RequestId>,
        doc: DocumentId,
        version: u64,
        line: u32,
        attribution: Result<Option<BlameAttribution>, String>,
    ) {
        let matches = self.pending_blame.as_ref().is_some_and(|pending| {
            Some(pending.0) == id && pending.1 == doc && pending.2 == version && pending.3 == line
        });
        if matches {
            self.pending_blame = None;
            self.failed_blame = None;
            let attribution = match attribution {
                // A line was attributed: the repository reads again.
                Ok(Some(attribution)) => {
                    self.blame_failure.clear();
                    Some(attribution)
                },
                Ok(None) => None,
                // Blame runs on every cursor move, so a failure shows nothing
                // and raises nothing: it is logged once per distinct reason and
                // kept for `Open Blame Details`. This anchor is not retried
                // until the document, version, line or repository status moves.
                Err(reason) => {
                    if self.blame_failure.record(reason.clone()) {
                        tracing::warn!(%reason, "inline blame unavailable");
                    }
                    self.failed_blame = Some((doc, version, line));
                    return;
                },
            };
            let current = self.tabs.get(self.active).is_some_and(|tab| {
                matches!(&tab.kind, TabKind::Code { doc: Some(active), buffer, .. }
                    if *active == doc
                        && buffer.version() == version
                        && tab.editor.cursor().line == line)
            });
            if current {
                self.live_blame = Some(LiveBlame {
                    doc,
                    version,
                    line,
                    attribution,
                });
            }
        }
    }

    /// Whether `id` is the open-pull-request picker's in-flight request.
    pub(super) fn answers_pull_request_picker(&self, id: Option<RequestId>) -> bool {
        id.is_some() && id == self.pending_pull_requests
    }

    /// Accumulate the picker's open-pull-request pages; the last page opens it.
    pub(super) fn on_pull_requests(&mut self, page: GithubPage<GithubPullRequest>) {
        self.pending_pull_requests = None;
        self.pull_request_items.extend(page.items);
        let remote = self.pull_request_remote.clone().unwrap_or_default();
        if let Some(page) = page.next_page {
            self.pending_pull_requests =
                self.send(GithubCommand::ListOpenPullRequests { remote, page });
        } else if self.pull_request_items.is_empty() {
            self.pull_request_remote = None;
            self.notify_tagged(
                Report::Refusal,
                NotificationKind::Vcs,
                format!("{remote}: no open pull requests"),
                Some(Self::PULL_REQUESTS_TAG.to_string()),
            );
        } else {
            // The picker opening is the answer, so the "loading…" card goes
            // with it rather than sitting behind the overlay.
            self.notifications.dismiss_tagged(Self::PULL_REQUESTS_TAG);
            let items = std::mem::take(&mut self.pull_request_items);
            self.pull_request_remote = None;
            self.open_overlay(Overlay::pull_requests(remote, items));
        }
    }

    /// A page requested by the graph browser fills it; anything else is the
    /// sidebar log.
    pub(super) fn on_vcs_log(
        &mut self,
        id: Option<RequestId>,
        skip: usize,
        commits: Vec<Commit>,
        has_more: bool,
        labels: std::collections::HashMap<String, Vec<karet_vcs::RefLabel>>,
    ) {
        self.scm.ref_labels = labels;
        if let Some(view) = id.and_then(|request| self.graph_log_reqs.remove(&request)) {
            self.apply_graph_log(view, skip, commits, has_more);
        } else {
            self.apply_vcs_log(skip, commits, has_more);
        }
    }

    /// File history fills exactly the surface that asked: the graph browser,
    /// or the With Revision diff-target picker.
    pub(super) fn on_file_history(
        &mut self,
        id: Option<RequestId>,
        skip: usize,
        commits: Vec<Commit>,
        has_more: bool,
    ) {
        if let Some(view) = id.and_then(|request| self.graph_log_reqs.remove(&request)) {
            self.apply_graph_log(view, skip, commits, has_more);
        } else if id.is_some() && id == self.pending_history_picker {
            self.pending_history_picker = None;
            self.apply_history_picker(commits);
        }
    }

    /// Reset the commit editor and report a completed commit.
    pub(crate) fn on_committed(&mut self, oid: &str) {
        self.commit_input = CommitInput::default();
        // The commit landed, so the box is empty and the draft that a generated
        // message once replaced belongs to a message that is now history.
        // Leaving the undo armed would let Ctrl+Z resurrect it into the *next*
        // commit's box.
        self.ai_commit.undo = None;
        self.ai_commit.state = crate::app::scm::aicommit::AiCommitState::Idle;
        let short: String = oid.chars().take(7).collect();
        self.commit_console_finished(crate::app::commit_console::ConsoleOutcome::Committed(
            short.clone(),
        ));
        // Tagged to match `commit_submit`'s progress card, so the commit that was
        // running is rewritten into the commit that landed.
        self.notify_tagged(
            Report::Outcome,
            NotificationKind::Vcs,
            format!("committed {short}"),
            Some(Self::VCS_COMMIT_TAG.to_string()),
        );
    }

    /// Route resolved commit metadata to the surface that asked for it.
    pub(super) fn on_commit_detail_ready(
        &mut self,
        id: Option<RequestId>,
        detail: Box<CommitDetail>,
    ) {
        match id.and_then(|i| self.pending_commit_detail.get(&i).copied()) {
            Some(view) => self.fill_commit_metadata(view, detail),
            None if id.is_none() => self.open_commit_metadata_tab(detail),
            None => {},
        }
    }

    /// Route a fully prepared commit to the surface that asked for it.
    pub(super) fn on_commit_ready(
        &mut self,
        id: Option<RequestId>,
        detail: Box<CommitDetail>,
        changes: Vec<PreparedChange>,
    ) {
        let commit_hash = detail.hash.clone();
        match id.and_then(|request| self.pending_commit_detail.remove(&request)) {
            Some(view) => self.fill_commit_tab(view, detail, changes),
            None if id.is_none() => self.open_commit_tab(detail, changes),
            None => {},
        }
        self.apply_review_flags(&commit_hash);
    }

    /// Apply a forge verdict if its owning view still shows the commit.
    pub(super) fn on_commit_verification(
        &mut self,
        id: Option<RequestId>,
        hash: &str,
        status: GithubVerification,
    ) {
        let owner = id.and_then(|request| self.pending_commit_verification.remove(&request));
        if owner.is_some_and(|(view, expected)| {
            expected == hash && self.all_tabs().any(|tab| tab.view == view)
        }) {
            self.apply_commit_verification(hash, status);
        }
    }
}
