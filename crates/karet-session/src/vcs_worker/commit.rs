//! The commit job of the VCS worker.
//!
//! Split from `vcs_worker.rs` to keep it under the file-size ceiling, and
//! because a commit is the one job here that owns a live child process.

use std::time::Duration;
use std::time::Instant;

use karet_vcs::CommitOutputLine;

use super::*;

/// Lines to gather before sending a batch.
const BATCH: usize = 32;
/// Longest a line waits for its batch to fill.
const LINGER: Duration = Duration::from_millis(50);

/// Commit, streaming the hooks' output, then republish the repository's state.
///
/// This thread is blocked inside git for as long as the commit runs, and hears
/// about output only when there is some. So a second thread owns the batches:
/// it can send one because time has passed, while the hook or the signer that
/// `git` waits on prints nothing.
pub(super) fn run_commit(
    root: &Option<PathBuf>,
    events: &EventTx,
    last_status: &mut Option<Status>,
    id: RequestId,
    message: &str,
    cancel: &Cancellation,
) {
    let repo = match repository(root) {
        Ok(repo) => repo,
        Err(error) => return events.emit(Some(id), vcs_failure(error)),
    };
    // Cancelling this job means stopping a process tree, not dropping an answer.
    // Registering the token's action is what carries the request across the
    // thread boundary: the actor calls it, this thread is blocked inside git.
    let stop = karet_vcs::CommitCancel::new();
    cancel.on_cancel({
        let stop = stop.clone();
        move || stop.cancel()
    });

    // Leaving the scope joins the forwarder, so every line is sent before the
    // outcome is.
    let result = std::thread::scope(|scope| {
        let (sender, lines) = mpsc::channel();
        scope.spawn(move || {
            forward_output(&lines, |lines| {
                events.emit(Some(id), Event::CommitOutput { lines });
            });
        });
        repo.commit_with_output(message, &stop, &mut |line| {
            let _ = sender.send(line);
        })
    });
    match result {
        Ok(karet_vcs::CommitOutcome::Created(oid)) => {
            events.emit(Some(id), Event::Committed { oid })
        },
        // No commit, but the working tree may still have moved: a formatter hook
        // that rewrote files before it was killed leaves those edits behind, and
        // a stale status panel would hide them.
        Ok(karet_vcs::CommitOutcome::Cancelled) => events.emit(Some(id), Event::CommitCancelled),
        Err(error) => return events.emit(Some(id), vcs_failure(error.to_string())),
    }
    // The same republication `VcsJob::Action` does, including updating the cached
    // status: without it the next spontaneous refresh re-emits what just changed.
    if let Ok(snapshot) = snapshot(&repo) {
        events.emit(
            Some(id),
            Event::RepositorySnapshot {
                snapshot: Box::new(snapshot),
            },
        );
    }
    let (staged, working) = compute_status(&repo);
    *last_status = Some((staged.clone(), working.clone()));
    events.emit(Some(id), Event::VcsStatus { staged, working });
}

/// Hand `lines` to `send` in batches until the sending half is dropped.
///
/// Output is batched rather than emitted per line: a hook that prints thousands
/// of lines would otherwise cost thousands of events, and the client collapses
/// them into one frame anyway. A batch goes out when it holds [`BATCH`] lines or
/// when its first line has waited [`LINGER`], whichever comes first.
fn forward_output(
    lines: &mpsc::Receiver<CommitOutputLine>,
    mut send: impl FnMut(Vec<CommitOutputLine>),
) {
    while let Ok(first) = lines.recv() {
        let due = Instant::now() + LINGER;
        let mut batch = vec![first];
        while batch.len() < BATCH {
            // Out of time, or out of output: either way this batch is complete,
            // and the outer `recv` tells the two apart.
            let Ok(line) = lines.recv_timeout(due.saturating_duration_since(Instant::now())) else {
                break;
            };
            batch.push(line);
        }
        send(batch);
    }
}

#[cfg(test)]
mod tests {
    use karet_vcs::OutputStream;

    use super::*;

    #[test]
    fn a_flood_of_output_is_sent_in_full_batches_and_in_order() {
        let (sender, lines) = mpsc::channel();
        let printed: Vec<CommitOutputLine> = (0..BATCH * 2 + 6)
            .map(|n| CommitOutputLine {
                stream: OutputStream::Stderr,
                text: n.to_string(),
            })
            .collect();
        for line in &printed {
            let _ = sender.send(line.clone());
        }
        drop(sender);

        let mut batches = Vec::new();
        forward_output(&lines, |batch| batches.push(batch));

        let sizes: Vec<usize> = batches.iter().map(Vec::len).collect();
        assert_eq!(sizes, [BATCH, BATCH, 6]);
        assert_eq!(batches.concat(), printed);
    }
}
