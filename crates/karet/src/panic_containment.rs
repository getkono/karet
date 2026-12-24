//! Running work that may panic without the panic resetting the terminal.

use std::cell::Cell;
use std::sync::Once;

thread_local! {
    /// The log label of the work [`contain`] is running on this thread, if any: a panic
    /// here is logged under it rather than handed to the host's hook.
    static CONTAINED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// Run `work`, returning `None` when it panics, without the panic reaching the host's
/// panic hook. The panic is logged as "`label` panicked".
///
/// `catch_unwind` alone is not enough: the process-wide hook runs before unwinding
/// starts, and the hook `ratatui::init` installs restores the terminal, so a panic would
/// leave the editor running on a reset screen. The hook installed here wraps whatever
/// hook is current, so a panic on any other thread still reaches it unchanged.
pub(crate) fn contain<T>(label: &'static str, work: impl FnOnce() -> T) -> Option<T> {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(wrap_panic_hook);
    let mark = |contained: Option<&'static str>| {
        // Unavailable only while the thread is being torn down, when no work runs.
        let _ = CONTAINED.try_with(|slot| slot.set(contained));
    };
    mark(Some(label));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok();
    mark(None);
    result
}

/// Wrap the current panic hook so a panic inside [`contain`] is logged instead of passed
/// on.
fn wrap_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(label) = CONTAINED.try_with(Cell::get).unwrap_or(None) {
            tracing::error!(%info, "{label} panicked");
        } else {
            previous(info);
        }
    }));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn a_contained_panic_is_logged_and_only_others_reach_the_host_hook() {
        // The host hook stands in for the one `ratatui::init` installs. It counts only
        // this test's panics, so another test panicking meanwhile is passed through.
        const CONTAINED_PANIC: &str = "containment-contained-panic";
        const OTHER_PANIC: &str = "containment-other-thread-panic";
        // Spend the one-time install before swapping hooks: another test's first
        // `contain` would otherwise replace the hook midway and drop the counting one.
        assert!(contain("test: install the hook", || ()).is_some());
        let contained_seen = Arc::new(AtomicUsize::new(0));
        let other_seen = Arc::new(AtomicUsize::new(0));
        let original: Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync> =
            Arc::from(std::panic::take_hook());
        {
            let (original, contained_seen, other_seen) =
                (original.clone(), contained_seen.clone(), other_seen.clone());
            std::panic::set_hook(Box::new(move |info| {
                match info.payload().downcast_ref::<&str>() {
                    Some(&CONTAINED_PANIC) => contained_seen.fetch_add(1, Ordering::SeqCst),
                    Some(&OTHER_PANIC) => other_seen.fetch_add(1, Ordering::SeqCst),
                    _ => {
                        original(info);
                        0
                    },
                };
            }));
        }
        wrap_panic_hook();

        let log = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(log.reopen().unwrap())
            .finish();
        let contained: Option<()> = tracing::subscriber::with_default(subscriber, || {
            contain("test: the work", || std::panic::panic_any(CONTAINED_PANIC))
        });
        let elsewhere = std::thread::spawn(|| std::panic::panic_any(OTHER_PANIC)).join();

        // Restore before asserting, so a failure here leaves the next test a sane hook.
        let _ = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| original(info)));

        assert!(contained.is_none(), "panicked work must give no result");
        assert_eq!(
            contained_seen.load(Ordering::SeqCst),
            0,
            "the host hook ran"
        );
        let log = std::fs::read_to_string(log.path()).unwrap();
        assert!(log.contains("test: the work panicked"), "got {log:?}");
        assert!(elsewhere.is_err());
        assert_eq!(
            other_seen.load(Ordering::SeqCst),
            1,
            "a panic on another thread must still reach the host hook"
        );
        // The marker is cleared on the way out: this thread's later panics are not hidden.
        assert!(CONTAINED.get().is_none());
    }
}
