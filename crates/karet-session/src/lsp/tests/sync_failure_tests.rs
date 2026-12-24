//! How often a server whose command queue is full is reported as behind.
//!
//! The report is a persistent card, so it is raised once per outage. These pin
//! what counts as the *end* of an outage: not the first command a nearly full
//! queue accepts, but a queue that is at least half free again.

use super::*;

/// A manager with one open Rust document whose slot's inbox is a stand-in the
/// test drains by hand, already filled to [`SERVER_COMMAND_CAPACITY`].
struct Saturated {
    manager: LspManager,
    updates: mpsc::UnboundedReceiver<LspUpdate>,
    inbox: mpsc::Receiver<ServerCmd>,
    path: PathBuf,
}

impl Saturated {
    /// Must run inside a Tokio runtime: opening the document spawns its task.
    fn new() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let (mut manager, updates) = LspManager::new(LspSettings::default(), None, None, None);
        manager.set_connector(test_connector(
            Behavior::Normal,
            None,
            Arc::new(AtomicUsize::new(0)),
        ));
        let path = crate::lsp::absolute_path(Path::new("/tmp/behind.rs"));
        let _ = manager.document_opened(Some("rust"), Some("rust"), &path, 1, || {
            "fn main() {}".into()
        });
        let key = manager
            .servers
            .keys()
            .next()
            .cloned()
            .ok_or("the document started no server")?;
        // The real capacity, so the recovery threshold is the one production uses.
        let (tx, inbox) = mpsc::channel(SERVER_COMMAND_CAPACITY);
        let slot = manager
            .servers
            .get_mut(&key)
            .ok_or("the slot went away before it could be saturated")?;
        slot.tx = tx;
        let mut saturated = Self {
            manager,
            updates,
            inbox,
            path,
        };
        saturated.fill()?;
        Ok(saturated)
    }

    /// Fill the stand-in inbox until it refuses another command.
    fn fill(&mut self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let slot = self
            .manager
            .servers
            .values()
            .next()
            .ok_or("the slot went away")?;
        while slot
            .tx
            .try_send(ServerCmd::DidClose {
                path: self.path.clone(),
            })
            .is_ok()
        {}
        Ok(())
    }

    /// Take `count` commands off the inbox, as a task that resumed draining would.
    fn drain(&mut self, count: usize) {
        for _ in 0..count {
            let _ = self.inbox.try_recv();
        }
    }

    /// Forward one edit to the document.
    fn edit(&mut self) {
        let buffer = karet_text::TextBuffer::from_text("fn edited() {}");
        let _ = self
            .manager
            .document_changed(Some("rust"), &self.path, &buffer, None);
    }

    /// Open another Rust document beside the saturated one, routed to its slot.
    fn open(&mut self, name: &str) {
        let path = crate::lsp::absolute_path(&Path::new("/tmp").join(name));
        let _ = self
            .manager
            .document_opened(Some("rust"), Some("rust"), &path, 1, || {
                "fn opened() {}".into()
            });
    }

    /// How many "behind on this file" reports have been raised since last asked.
    fn reports(&mut self) -> usize {
        let mut count = 0;
        while let Ok(update) = self.updates.try_recv() {
            if matches!(update, LspUpdate::SyncFailed { .. }) {
                count += 1;
            }
        }
        count
    }
}

/// A queue that stays nearly full is reported once, however many sends slip
/// through between refusals.
///
/// Falsified by: clearing `sync_failure_reported` on every successful send in
/// `LspManager::document_changed`, as it did before. Each freed slot then
/// re-arms the report and the next refusal raises it again.
#[tokio::test]
async fn a_queue_that_stays_nearly_full_is_reported_once() -> TestResult {
    let mut queue = Saturated::new()?;
    queue.edit();
    assert_eq!(queue.reports(), 1, "a full queue was not reported");

    for _ in 0..8 {
        // The task frees one slot: the next edit lands, the one after is refused.
        queue.drain(1);
        queue.edit();
        queue.edit();
    }
    assert_eq!(
        queue.reports(),
        0,
        "the same outage was reported again after a single slot freed"
    );
    Ok(())
}

/// An outage after a real recovery is a new outage, and is reported again.
///
/// Falsified by: never clearing `sync_failure_reported` on delivery, or
/// demanding more than half the queue be free: the second outage is then
/// silenced by the first.
#[tokio::test]
async fn an_outage_after_the_queue_recovers_is_reported_again() -> TestResult {
    let mut queue = Saturated::new()?;
    queue.edit();
    assert_eq!(queue.reports(), 1, "a full queue was not reported");

    // Drain far enough that half the queue is still free after the next send.
    queue.drain(SERVER_COMMAND_CAPACITY / 2 + 1);
    queue.edit();
    assert_eq!(queue.reports(), 0, "a delivered edit raised a report");

    queue.fill()?;
    queue.edit();
    assert_eq!(
        queue.reports(),
        1,
        "an outage after the queue recovered was not reported"
    );
    Ok(())
}

/// Opening documents against a queue that stays nearly full is reported once,
/// just as editing them is: `didOpen` shares the recovery rule.
///
/// Falsified by: clearing `sync_failure_reported` on every successful send in
/// `LspManager::document_opened`. The open that slips through after one slot
/// frees then re-arms the report, and the next refused open raises it again.
#[tokio::test]
async fn opening_documents_against_a_nearly_full_queue_is_reported_once() -> TestResult {
    let mut queue = Saturated::new()?;
    queue.open("refused.rs");
    assert_eq!(queue.reports(), 1, "a refused didOpen was not reported");

    for round in 0..8 {
        // The task frees one slot: the next open lands, the one after is refused.
        queue.drain(1);
        queue.open(&format!("landed_{round}.rs"));
        queue.open(&format!("refused_{round}.rs"));
    }
    assert_eq!(
        queue.reports(),
        0,
        "the same outage was reported again after a didOpen slipped through"
    );
    Ok(())
}
