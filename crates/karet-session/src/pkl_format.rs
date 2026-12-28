//! Formatting Pkl through the `pkl` the user installed: `pkl format`, fed the
//! buffer on stdin, used when no language server formats a Pkl document.
//!
//! The process runs on a thread of its own and answers the way a language
//! server does, with an [`LspUpdate::Formatting`], so a save waiting on it is
//! timed out, cancelled and fenced by the code that already does that for a
//! server. Whatever goes wrong, the answer still arrives, with no edits.

use std::ffi::OsStr;
use std::ffi::OsString;
use std::io::Read;
use std::io::Seek;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use karet_core::LineCol;
use karet_core::NotificationKind;
use karet_core::Range;
use karet_core::Severity;
use karet_core::TextEdit;
use tokio::sync::mpsc;

use crate::api::DocumentId;
use crate::api::RequestId;
use crate::event_tx::EventTx;
use crate::lsp::FormattingScope;
use crate::lsp::LspUpdate;

/// `pkl format`'s exit status when the input was not formatted yet. The
/// formatted text is on stdout all the same, so it is a success here. A status
/// of 0 means the input was formatted already.
const EXIT_REFORMATTED: i32 = 11;

/// How often a running formatter is checked for having finished.
const POLL: Duration = Duration::from_millis(5);

/// Why `pkl format` produced no formatted text.
#[derive(Debug, thiserror::Error)]
enum PklError {
    #[error(
        "`pkl` is not installed, so Pkl files are not formatted; install it from \
         https://pkl-lang.org, or turn `formatOnSave` off for `[pkl]`"
    )]
    Missing,
    #[error("`pkl format` did not finish within {} ms", .0.as_millis())]
    TimedOut(Duration),
    #[error("`pkl format` printed nothing")]
    NoOutput,
    #[error("`pkl format` failed: {0}")]
    Failed(String),
    #[error("could not run `pkl format`: {0}")]
    Io(#[from] std::io::Error),
}

/// One document to format, and the request its answer belongs to.
pub(crate) struct PklJob {
    pub(crate) request: RequestId,
    pub(crate) doc: DocumentId,
    pub(crate) version: u64,
    pub(crate) scope: FormattingScope,
    pub(crate) text: String,
    /// The end of `text`, in UTF-16 columns like every formatting answer.
    pub(crate) end: LineCol,
    /// Where the document lives, so a per-project version manager's `pkl` picks
    /// the project's version.
    pub(crate) dir: Option<PathBuf>,
    /// How long the process may run before it is killed.
    pub(crate) timeout: Duration,
}

/// Starts `pkl format`, and remembers what it already told the user.
pub(crate) struct PklFormatter {
    /// The executable, looked up on `PATH` when it is a bare name.
    pub(crate) program: OsString,
    /// Whether a save has already said that `pkl` is missing. Said once a
    /// session: a notice on every save would be noise.
    missing_reported: Arc<AtomicBool>,
}

impl Default for PklFormatter {
    fn default() -> Self {
        Self {
            program: "pkl".into(),
            missing_reported: Arc::default(),
        }
    }
}

impl PklFormatter {
    /// Format `job` in the background and send the answer to `updates`, stamped
    /// with `generation`. `false` when no thread could be started, so no answer
    /// will come.
    pub(crate) fn start(
        &self,
        job: PklJob,
        events: EventTx,
        (updates, generation): (mpsc::UnboundedSender<LspUpdate>, u64),
    ) -> bool {
        let program = self.program.clone();
        let missing_reported = Arc::clone(&self.missing_reported);
        std::thread::Builder::new()
            .name("karet-pkl-format".to_owned())
            .spawn(move || {
                let edits = match run(&program, &job) {
                    Ok(Some(new_text)) => vec![TextEdit {
                        range: Range::new(LineCol::new(0, 0), job.end),
                        new_text,
                    }],
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        report(&error, &job, &events, &missing_reported);
                        Vec::new()
                    },
                };
                let _ = updates.send(LspUpdate::Formatting {
                    generation,
                    request: job.request,
                    doc: job.doc,
                    version: job.version,
                    // Nothing is left to fall back on, so a failure counts as
                    // formatted with no edits.
                    formatted: true,
                    edits,
                    scope: job.scope,
                });
            })
            .is_ok()
    }
}

/// Tell the user why nothing was formatted: always for a format asked for by
/// hand, and for a save only the first time `pkl` turns out to be missing. A
/// save's other failures are logged, as a language server's are; a file saved
/// halfway through an edit rarely parses.
fn report(error: &PklError, job: &PklJob, events: &EventTx, missing_reported: &AtomicBool) {
    tracing::warn!(%error, "a Pkl document was left unformatted");
    // A save's own request is answered by the write, so its notice is untagged.
    let request = match job.scope {
        FormattingScope::Document | FormattingScope::Ranges(_) => Some(job.request),
        FormattingScope::Save | FormattingScope::SaveUnformatted => {
            if !matches!(error, PklError::Missing) || missing_reported.swap(true, Ordering::Relaxed)
            {
                return;
            }
            None
        },
    };
    events.notify(
        request,
        Severity::Warning,
        NotificationKind::System,
        format!("format: {error}"),
    );
}

/// Run `program format -` over the job's text. `None` when the text is already
/// formatted, or blank, which `pkl format` would answer with a lone newline.
///
/// The streams are files rather than pipes, so neither side can block on a
/// full one while the other waits.
fn run(program: &OsStr, job: &PklJob) -> Result<Option<String>, PklError> {
    if job.text.trim().is_empty() {
        return Ok(None);
    }
    let mut stdin = tempfile::tempfile()?;
    stdin.write_all(job.text.as_bytes())?;
    stdin.rewind()?;
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut command = Command::new(program);
    command
        .args(["format", "-"])
        .env("NO_COLOR", "1")
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::from(stderr.try_clone()?));
    // Only a directory that exists: a missing one fails the spawn with the
    // same error a missing executable does.
    if let Some(dir) = job.dir.as_deref().filter(|dir| dir.is_dir()) {
        command.current_dir(dir);
    }
    let mut child = command.spawn().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => PklError::Missing,
        _ => PklError::Io(error),
    })?;
    let deadline = Instant::now() + job.timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(PklError::TimedOut(job.timeout));
        }
        std::thread::sleep(POLL);
    };
    if !matches!(status.code(), Some(0 | EXIT_REFORMATTED)) {
        let mut message = Vec::new();
        stderr.rewind()?;
        stderr.read_to_end(&mut message)?;
        let message = String::from_utf8_lossy(&message);
        // The first line names the problem and where it is; what follows only
        // says that formatting failed.
        let line = message.lines().map(str::trim).find(|line| !line.is_empty());
        return Err(PklError::Failed(
            line.map_or_else(|| status.to_string(), str::to_owned),
        ));
    }
    let mut formatted = String::new();
    stdout.rewind()?;
    stdout.read_to_string(&mut formatted)?;
    if formatted.trim().is_empty() {
        // Never replace a document with nothing on a program's say-so.
        return Err(PklError::NoOutput);
    }
    if status.success() {
        return Ok(None);
    }
    // Pkl 0.30.0 and 0.30.1 print a newline after the text, which itself always
    // ends in exactly one.
    if formatted.ends_with("\n\n") {
        formatted.pop();
    }
    Ok((formatted != job.text).then_some(formatted))
}
