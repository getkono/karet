//! Asking a terminal multiplexer to host the client half.
//!
//! When karet runs in a [kmux](https://github.com/getkono/kmux) pane, the pane's
//! program is on the workspace host and the person looking at it may be somewhere
//! else entirely. kmux normally forwards that pane's screen. A *split-app pane*
//! forwards a data channel instead and runs `karet --client` on the machine with
//! the display, so the editor redraws at local speed.
//!
//! # Talking to kmux without linking kmux
//!
//! Everything here goes through the `kmux` command-line tool and the documented
//! `KMUX_*` environment variables. That is deliberate and not negotiable: kmux is
//! `AGPL-3.0-only OR LicenseRef-Commercial` with every crate unpublished, karet is
//! `MIT OR Apache-2.0`, and `xtask publish-closure` gates releases on the
//! difference. Shelling out also decouples the two release cadences — kmux pins an
//! exact protocol version between its own halves, and karet should not inherit
//! that.
//!
//! # Asking only when kmux has said what it implements
//!
//! The split is offered only to a kmux that *declares* a split-app contract this
//! karet speaks, by exporting [`SPLIT_APP`] with a revision matching
//! [`SPLIT_APP_REVISION`]. Nothing infers support — not from a version number,
//! and not from what `kmux help` happens to print, which would engage a guessed
//! calling convention against whatever ships and fail in a way the fallback is
//! designed never to be: visible.
//!
//! So this is **inert until kmux#201 lands**. No kmux exports the variable today,
//! so nothing here runs, nothing is spawned on the startup path, and karet runs
//! locally. When the contract is settled, kmux declares its revision and the two
//! sides agree on a number rather than on a guess.
//!
//! # Degrading
//!
//! Every failure here means "run locally": no kmux, a kmux that declares nothing
//! or declares a revision this build does not speak, one that declined, a
//! malformed answer. None of them are errors a user should have to read about,
//! because the fallback is exactly the editor they would have got anyway.
//!
//! The kmux side of this is tracked at
//! <https://github.com/getkono/kmux/issues/201>.

use std::process::Command;
use std::process::Stdio;

/// The environment variable kmux exports into every pane it spawns.
const PANE: &str = "KMUX_PANE";

/// The environment variable through which kmux declares which revision of the
/// split-app contract it implements.
const SPLIT_APP: &str = "KMUX_SPLIT_APP";

/// The split-app contract revision this karet speaks.
///
/// An exact match, not a floor: the contract covers how the client half is
/// spawned and how it is handed its endpoint, and a kmux implementing a
/// different revision of that is one to run locally beside, not to guess at.
const SPLIT_APP_REVISION: u32 = 1;

/// The protocol identifier karet declares. kmux does not interpret it; it is
/// echoed to the client half so the two ends can refuse a mismatch themselves.
const PROTOCOL: &str = "karet/1";

/// How long to wait for kmux to answer before giving up and running locally.
///
/// Short on purpose: this is on the startup path, and the fallback is a perfectly
/// good editor. Waiting seconds to find out a multiplexer cannot help would be a
/// worse outcome than not asking.
const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

/// A forwarded channel to a client the multiplexer is hosting.
pub(crate) struct Channel {
    /// The socket kmux is forwarding, to be connected by the backend half.
    pub(crate) endpoint: std::path::PathBuf,
}

/// Ask kmux to host `karet --client` on the user's machine and forward a channel.
///
/// The command ends at `--client` with no value: `--client` takes the socket the
/// client connects to, and only kmux knows the client-side end of the channel
/// it forwards, so revision 1 of the contract has kmux append that path as the
/// final argument. The workspace is not passed at all; the backend announces
/// its root when the client attaches.
///
/// `None` whenever a split is not available, which is the common case today and
/// always a fine one.
pub(crate) fn request_split() -> Option<Channel> {
    let pane = std::env::var(PANE).ok()?;
    if !declares_split_app(std::env::var(SPLIT_APP).ok().as_deref()) {
        tracing::debug!("kmux declares no split-app contract this build speaks; running locally");
        return None;
    }
    let endpoint = run_kmux(&split_app_args(&pane))?;
    let endpoint = std::path::PathBuf::from(endpoint.trim());
    if endpoint.as_os_str().is_empty() {
        return None;
    }
    Some(Channel { endpoint })
}

/// The `kmux split-app` arguments for `pane`, ending at the `--client` flag
/// whose socket kmux appends.
fn split_app_args(pane: &str) -> Vec<&str> {
    vec![
        "split-app",
        "--pane",
        pane,
        "--protocol",
        PROTOCOL,
        "--",
        "karet",
        "--client",
    ]
}

/// Whether `declared` names a split-app contract revision this build speaks.
///
/// A parameter rather than an ambient lookup so the decision is testable without
/// mutating the process environment — which `#[test]` functions share.
fn declares_split_app(declared: Option<&str>) -> bool {
    declared.is_some_and(|revision| {
        revision
            .trim()
            .parse::<u32>()
            .is_ok_and(|revision| revision == SPLIT_APP_REVISION)
    })
}

/// How long to wait for the rest of an exited command's output. It is already in
/// the pipe, unless something the command left running still holds the pipe open.
const DRAIN: std::time::Duration = std::time::Duration::from_millis(500);

/// Run `kmux` with `args`, returning its stdout when it succeeds.
///
/// Any failure — missing binary, non-zero exit, timeout — is `None`. A
/// multiplexer that cannot answer is indistinguishable from one that is not
/// there, and both mean the same thing here.
fn run_kmux(args: &[&str]) -> Option<String> {
    run(Command::new("kmux").args(args), TIMEOUT)
}

/// Run `command`, returning its stdout when it succeeds within `timeout`.
///
/// Its output is read on a thread of its own while this one waits, so a command
/// that writes more than the pipe holds is not left blocked until the timeout.
/// Every path reaps the child.
fn run(command: &mut Command, timeout: std::time::Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (sender, output) = std::sync::mpsc::channel();
    let stdout = child.stdout.take();
    std::thread::spawn(move || {
        use std::io::Read;

        let mut bytes = Vec::new();
        if stdout.is_some_and(|mut stdout| stdout.read_to_end(&mut bytes).is_ok()) {
            let _ = sender.send(bytes);
        }
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            },
            // A multiplexer that will not answer promptly is one we run without.
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            },
        }
    };
    if !status.success() {
        return None;
    }
    String::from_utf8(output.recv_timeout(DRAIN).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The state of the world today, and the one that matters most: no kmux has
    /// declared a split-app contract, so karet must not act on a guess about how
    /// one would be spawned. Running locally is exactly the editor the user would
    /// have had.
    #[test]
    fn a_multiplexer_that_declares_nothing_gets_no_split() {
        assert!(!declares_split_app(None));
        assert!(!declares_split_app(Some("")));
    }

    /// A revision this build does not implement is a kmux to run beside, not to
    /// negotiate with: the contract covers how the client half is spawned, and
    /// half-speaking it would fail after the editor had already given up its
    /// local session.
    #[test]
    fn a_contract_revision_this_build_does_not_speak_gets_no_split() {
        assert!(!declares_split_app(Some(
            &(SPLIT_APP_REVISION + 1).to_string()
        )));
        assert!(!declares_split_app(Some("yes")));
        assert!(!declares_split_app(Some("1.0")));
    }

    /// The matching revision, including the whitespace a shell export picks up.
    #[test]
    fn the_declared_revision_this_build_speaks_is_accepted() {
        let declared = SPLIT_APP_REVISION.to_string();

        assert!(declares_split_app(Some(&declared)));
        assert!(declares_split_app(Some(&format!(" {declared}\n"))));
    }

    /// Outside a pane there is no multiplexer to ask, and karet must not spend
    /// startup time discovering that. Read through the real environment because
    /// that lookup — not the revision check — is the first gate.
    #[test]
    fn no_pane_means_no_split() {
        if std::env::var_os(PANE).is_some() {
            return; // running inside a real kmux pane; nothing to assert
        }

        assert!(request_split().is_none());
    }

    /// `--client` takes a socket path. The hosted command must leave its value
    /// to kmux, which alone knows the client-side end of the channel; a
    /// workspace path there would have the client connect to a directory.
    #[test]
    fn the_hosted_client_command_leaves_its_socket_to_kmux() {
        let args = split_app_args("pane-1");

        assert_eq!(args.last(), Some(&"--client"));
        assert_eq!(args.iter().filter(|arg| **arg == "--client").count(), 1);
    }

    /// A shell running `script`, standing in for `kmux`.
    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    /// Long enough that no test here reaches it by being slow.
    #[cfg(unix)]
    const PATIENT: std::time::Duration = std::time::Duration::from_secs(30);

    #[cfg(unix)]
    #[test]
    fn a_command_that_succeeds_answers_with_its_output() {
        let answer = run(&mut sh("echo /run/karet.sock"), PATIENT);

        assert_eq!(answer.as_deref(), Some("/run/karet.sock\n"));
    }

    /// Output from a command that then failed is not an answer.
    #[cfg(unix)]
    #[test]
    fn a_command_that_fails_answers_nothing() {
        assert_eq!(run(&mut sh("echo /run/karet.sock; exit 3"), PATIENT), None);
        assert_eq!(
            run(&mut Command::new("karet-no-such-program"), PATIENT),
            None
        );
    }

    /// Far more than a pipe holds. Read only after the exit, the command would
    /// block writing it and never exit.
    #[cfg(unix)]
    #[test]
    fn output_larger_than_the_pipe_is_drained_while_waiting() {
        let answer = run(&mut sh("head -c 1000000 /dev/zero | tr '\\0' x"), PATIENT);

        assert_eq!(answer.map(|answer| answer.len()), Some(1_000_000));
    }

    /// A command that never answers is given up on, and not left as a zombie:
    /// signal 0 reaches an unreaped process and not a reaped one.
    #[cfg(unix)]
    #[test]
    fn a_command_that_never_answers_is_killed_and_reaped() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let pid = dir.path().join("pid");
        let script = format!("echo $$ > '{}'; exec sleep 60", pid.display());
        let started = std::time::Instant::now();

        let answer = run(&mut sh(&script), std::time::Duration::from_secs(1));

        assert_eq!(answer, None);
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
        let pid = std::fs::read_to_string(pid)?;
        let alive = sh(&format!("kill -0 {} 2>/dev/null", pid.trim())).status()?;
        assert!(!alive.success(), "process {} was not reaped", pid.trim());
        Ok(())
    }
}
