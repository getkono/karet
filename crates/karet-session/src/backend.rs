//! The [`Backend`] seam: the single interface the presentation layer talks to,
//! identical in local mode today and (additively) in a future remote mode.

use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::sync::mpsc;

/// How often the actor sweeps for buffers due to be backed up. The per-document
/// dirty threshold is `files.backupInterval`; this only bounds detection latency.
const BACKUP_TICK: Duration = Duration::from_secs(2);

use crate::api::Command;
use crate::api::RequestId;
use crate::local::SnapshotRx;
use crate::session::EventRx;
use crate::session::Session;
use crate::session::SessionConfig;

/// Errors produced when submitting to a [`Backend`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BackendError {
    /// The backend connection has been closed.
    #[error("the backend connection is closed")]
    Closed,
    /// A transport-level failure (remote mode).
    #[error("transport error: {0}")]
    Transport(String),
}

/// The mode-agnostic seam the UI is written against.
///
/// It is deliberately *not* `async fn`-in-trait (so it stays `dyn`-compatible):
/// submission is synchronous and fallible, while results arrive asynchronously on
/// the session's [`EventRx`](crate::session::EventRx). The same UI code drives an
/// in-process [`LocalBackend`] today and a remote client later.
///
/// # Answer latency
///
/// Do not assume a command is answered promptly. In particular, a
/// [`DocumentCommand::Save`](crate::api::DocumentCommand::Save) with format-on-save enabled waits for the language
/// server's formatting answer before it writes, so its
/// [`Event::Saved`](crate::api::Event::Saved) can arrive seconds after the
/// command, bounded by the format-on-save deadline. A consumer that needs to
/// act after a save (close, quit, reload) must hold that action until the
/// event answering the save's [`RequestId`] arrives (`Saved`, an error, or a
/// `save cancelled` notification), not assume the write is done once `send`
/// returns. While it waits on the formatter, such a save
/// can be withdrawn with [`Command::Cancel`](crate::api::Command::Cancel).
///
/// # Which commands answer
///
/// A command that asks for something — a result, a read, or a change whose
/// outcome the client waits on — is answered by at least one event tagged with
/// its [`RequestId`]: the result, an empty result, or an error. That holds when
/// the session has no workspace root or no repository too. For example, with no
/// root [`SeamCommand::Index`](crate::api::SeamCommand::Index) answers
/// [`Event::SeamIndexFailed`](crate::api::Event::SeamIndexFailed) and
/// [`WorkspaceCommand::DependencyGraph`](crate::api::WorkspaceCommand::DependencyGraph)
/// answers an error notification. With no repository the index writes
/// ([`VcsCommand::Stage`](crate::api::VcsCommand::Stage) and its siblings) answer an
/// error notification, and [`VcsCommand::Refresh`](crate::api::VcsCommand::Refresh)
/// answers an empty [`Event::VcsStatus`](crate::api::Event::VcsStatus).
///
/// The exceptions are deliberate:
///
/// - **Fire-and-forget**, never answered: `Cancel`, `SetCursor`,
///   `DiscardSwaps`, `RefreshManifestHints`, `RestartLanguageServer`,
///   `CancelLanguageServerWork`, `AnswerLanguageServerMessage`, `DebugStart`,
///   `DebugStop`, the debugger's run controls and `DebugSetBreakpoints`, and
///   the notebook execution commands. These report through untagged state
///   events, if at all.
/// - **Answered only on failure**: `SetBlameEnabled`, `DeclineLanguageServer`
///   and `UndeclineLanguageServer`.
/// - **Answered only when there is something to say**: `RecoverSwaps` answers
///   through the documents it reopens, and `FetchCommitVerification` only with
///   a fetched verdict. `Undo` and `Redo` answer nothing when the history has
///   nothing to undo or redo or the document is unknown, and `CloseDocument`
///   answers [`Event::Closed`](crate::api::Event::Closed) only when it drops
///   the last reference: closing a document still open elsewhere, or one that
///   is unknown, answers nothing.
/// - **Withdrawn**: a request cancelled with `Cancel`, and one superseded by a
///   newer request of the same kind (a seam index, query or node; an AI commit
///   message), answer nothing. A cancelled save is the one cancellation that
///   still answers, with the `save cancelled` notification described above.
///   A `Blame` is never withdrawn: one for an unknown document or a buffer
///   version that has since moved on answers
///   [`Event::BlameResult`](crate::api::Event::BlameResult) with no
///   attribution, and a failure answers it with the reason rather than a
///   notification.
pub trait Backend: Send + Sync {
    /// Submit `command`, tagged with `id` so its answering event can be correlated.
    ///
    /// # Errors
    /// Returns [`BackendError::Closed`] if the backend is no longer accepting input.
    fn send(&self, id: RequestId, command: Command) -> Result<(), BackendError>;

    /// The next monotonic [`RequestId`] for this connection.
    #[must_use]
    fn next_id(&self) -> RequestId;

    /// Take this connection's [`Event`] stream.
    ///
    /// The stream is single-consumer: the first call yields `Some`, every later
    /// call `None`. Having the stream on the trait — not on a concrete
    /// constructor — is what lets a remote implementation slot in without the
    /// composition root changing.
    #[must_use]
    fn take_events(&self) -> Option<EventRx>;
}

/// An in-process backend that drives a session on a background task.
///
/// `send` pushes onto an unbounded command channel (an unbounded send is the only
/// non-`async` send, which the synchronous [`Backend::send`] requires); the actor
/// task drains it in order and the session emits results on its event/snapshot
/// streams.
pub struct LocalBackend {
    commands: mpsc::UnboundedSender<(RequestId, Command)>,
    next: AtomicU64,
    events: std::sync::Mutex<Option<EventRx>>,
}

impl Backend for LocalBackend {
    fn send(&self, id: RequestId, command: Command) -> Result<(), BackendError> {
        self.commands
            .send((id, command))
            .map_err(|_| BackendError::Closed)
    }

    fn next_id(&self) -> RequestId {
        RequestId(self.next.fetch_add(1, Ordering::Relaxed))
    }

    fn take_events(&self) -> Option<EventRx> {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

/// Build a session from `config` and drive it in-process on a spawned task,
/// returning the [`LocalBackend`] to submit commands to plus the local-only
/// [`SnapshotRx`] render stream.
///
/// Must be called within a Tokio runtime context (the app enters one before
/// constructing the backend). The [`Event`](crate::api::Event) stream is obtained
/// from the backend itself ([`Backend::take_events`]); the snapshot stream is
/// returned directly because it is deliberately in-process-only. The actor ends
/// when the returned backend is dropped.
#[must_use]
pub fn local(config: SessionConfig) -> (LocalBackend, SnapshotRx) {
    let (session, events, snaps) = Session::new(config);
    (local_session(session, Some(events)), snaps)
}

/// Drive an already-constructed `session` (whose event/snapshot streams the
/// caller holds) — the lower-level seam used by in-crate tests.
pub(crate) fn local_session(mut session: Session, events: Option<EventRx>) -> LocalBackend {
    let (commands, mut rx) = mpsc::unbounded_channel::<(RequestId, Command)>();
    let (watcher, mut fs_rx) = session.take_watch();
    let mut highlights = session.take_highlights();
    let mut spell_results = session.take_spell_results();
    let mut lsp_updates = session.take_lsp_updates();
    let mut registry_updates = session.take_lsp_registry_updates();
    tokio::spawn(async move {
        // Hold the watcher alive for exactly as long as the actor consumes events.
        let _watcher = watcher;
        // Compute the initial VCS status here, on the actor task, rather than on the
        // construction thread — a large repository's `git status` then runs
        // concurrently with the first frame instead of blocking it.
        session.start();
        // A steady tick drives the session's periodic sweeps: the crash-recovery
        // backup (which decides per-document whether the configured dirty
        // interval has elapsed) and the format-on-save deadline.
        let mut backup = tokio::time::interval(BACKUP_TICK);
        backup.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                command = rx.recv() => match command {
                    Some((id, command)) => session.handle(id, command),
                    None => break, // the backend was dropped
                },
                fs_event = recv_opt(&mut fs_rx) => match fs_event {
                    Some(event) => session.handle_fs_event(event),
                    None => fs_rx = None, // the watcher stopped; stop selecting it
                },
                // Layered highlights computed off-actor; applied (and published) here.
                result = recv_opt(&mut highlights) => match result {
                    Some(result) => session.apply_highlights(result),
                    None => highlights = None, // the worker stopped; stop selecting it
                },
                result = recv_opt(&mut spell_results) => match result {
                    Some(result) => session.apply_spell_result(result),
                    None => spell_results = None,
                },
                // LSP answers computed on the server tasks; converted and emitted here.
                update = recv_opt(&mut lsp_updates) => match update {
                    Some(update) => session.apply_lsp_update(update),
                    None => lsp_updates = None, // no LSP; stop selecting it
                },
                update = recv_opt(&mut registry_updates) => match update {
                    Some(update) => session.apply_lsp_registry_update(update),
                    None => registry_updates = None,
                },
                _ = backup.tick() => session.tick(),
            }
            // One drain, here, for whichever arm just ran. A retirement is
            // routinely the first half of an operation -- `restart` retires a
            // provider and then starts its replacement -- so the client is told
            // its inventory is stale once the whole unit of work is done rather
            // than partway through it.
            //
            // At the loop rather than inside the arms that can retire, because
            // that list is not something a reader can be asked to maintain: an
            // arm added later that retires a slot and forgets to drain would
            // silently stop telling the client, which is the defect #278 was
            // filed over. Here every arm is covered by construction, and the
            // arms that cannot retire pay one bool test.
            session.settle_lsp_inventory();
        }
    });
    LocalBackend {
        commands,
        next: AtomicU64::new(1),
        events: std::sync::Mutex::new(events),
    }
}

/// Await the next message on an optional worker stream, or never resolve when
/// the worker is absent/stopped — so the actor's `select!` simply ignores that
/// arm. The one receiver shape shared by every worker the actor drains.
async fn recv_opt<T>(rx: &mut Option<mpsc::UnboundedReceiver<T>>) -> Option<T> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod line_changes_tests;

#[cfg(test)]
mod merge_conflict_tests;

#[cfg(test)]
mod retarget_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod workspace_tests;
