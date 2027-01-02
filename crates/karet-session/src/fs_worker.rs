//! The workspace-filesystem worker: a dedicated thread for path I/O.
//!
//! Listing a directory, walking a workspace, reading a PDF and copying a tree are
//! all blocking, filesystem-bound work. Running any of them on the session actor
//! would stall every other document, so they get their own thread and answer on
//! the shared [`Event`] stream — the same shape [`search_worker`](crate::search_worker)
//! and [`vcs_worker`](crate::vcs_worker) already use.
//!
//! These operations exist as commands because the presentation layer may not
//! share a machine with the workspace. A local client pays one channel hop; a
//! remote one gets the only path it could have had.

use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;

use crate::api::Event;
use crate::api::FileChunk;
use crate::api::PathClass;
use crate::api::PathMutation;
use crate::api::RequestId;
use crate::event_tx::EventTx;

mod listing;
mod mutate;

#[cfg(test)]
mod tests;

/// How many leading bytes classification samples.
///
/// Matches the window [`karet_filetype::classify`] documents: enough for every
/// magic number it recognizes, small enough that classifying a huge file is still
/// one short read.
const HEAD_BYTES: usize = 8 * 1024;

/// The largest chunk a single [`FsJob::ReadBytes`] answers with.
///
/// Media is delivered in pieces so a large PDF cannot monopolize the event stream
/// (or, in remote mode, the connection) ahead of an interactive edit.
const MAX_CHUNK: u64 = 1024 * 1024;

/// One unit of background filesystem work.
pub(crate) enum FsJob {
    /// Classify a path and answer with [`Event::PathClassified`].
    Classify {
        /// Correlates the answering event.
        id: RequestId,
        /// The path to classify.
        path: PathBuf,
        /// Bypass the size guard.
        ignore_size: bool,
    },
    /// Read a byte range and answer with [`Event::FileBytes`].
    ReadBytes {
        /// Correlates the answering event.
        id: RequestId,
        /// The file to read.
        path: PathBuf,
        /// Where to start.
        offset: u64,
        /// How much to read, capped at [`MAX_CHUNK`].
        len: u64,
    },
    /// Read a byte range of an image a preview embeds, if the workspace holds it,
    /// and answer with [`Event::FileBytes`].
    ReadPreviewImage {
        /// Correlates the answering event.
        id: RequestId,
        /// The workspace roots the image must be inside one of.
        roots: Vec<PathBuf>,
        /// The image to read.
        path: PathBuf,
        /// Where to start.
        offset: u64,
        /// How much to read, capped at [`MAX_CHUNK`].
        len: u64,
    },
    /// Walk the workspace and answer with [`Event::FilesListed`].
    ListFiles {
        /// Correlates the answering event.
        id: RequestId,
        /// The workspace root to walk.
        root: PathBuf,
        /// The `search.exclude` globs to leave out.
        excludes: Vec<String>,
        /// Stop after this many paths.
        limit: usize,
    },
    /// List one directory and answer with [`Event::DirectoryListed`].
    ReadDirectory {
        /// Correlates the answering event.
        id: RequestId,
        /// The workspace root `excludes` are relative to.
        root: PathBuf,
        /// The directory to list.
        path: PathBuf,
        /// The `files.exclude` globs to leave out.
        excludes: Vec<String>,
        /// Include dotfiles.
        show_hidden: bool,
        /// Flag gitignored entries rather than listing them plainly.
        respect_gitignore: bool,
    },
    /// Mutate a path and answer with [`Event::PathMutated`].
    Mutate {
        /// Correlates the answering event.
        id: RequestId,
        /// What to do.
        mutation: PathMutation,
    },
}

/// Start the worker; the session sends [`FsJob`]s and answers arrive on the
/// shared event stream.
pub(crate) fn spawn(events: EventTx) -> Sender<FsJob> {
    let (jobs_tx, jobs_rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("karet-fs".to_owned())
        .spawn(move || run(&jobs_rx, &events));
    jobs_tx
}

fn run(jobs: &Receiver<FsJob>, events: &EventTx) {
    while let Ok(job) = jobs.recv() {
        let (id, event) = answer(job);
        if events.try_emit(Some(id), event).is_break() {
            break; // the session shut down
        }
    }
}

/// Run one job to its answering event.
///
/// Split from [`run`] so every job is testable without a thread or a channel.
fn answer(job: FsJob) -> (RequestId, Event) {
    match job {
        FsJob::Classify {
            id,
            path,
            ignore_size,
        } => {
            let result = classify(&path, ignore_size);
            (id, Event::PathClassified { path, result })
        },
        FsJob::ReadBytes {
            id,
            path,
            offset,
            len,
        } => {
            let result = read_chunk(&path, offset, len);
            (id, Event::FileBytes { path, result })
        },
        FsJob::ReadPreviewImage {
            id,
            roots,
            path,
            offset,
            len,
        } => {
            let result = read_preview_image(&roots, &path, offset, len);
            (id, Event::FileBytes { path, result })
        },
        FsJob::ListFiles {
            id,
            root,
            excludes,
            limit,
        } => {
            let (files, truncated) = listing::workspace_files(&root, &excludes, limit);
            (id, Event::FilesListed { files, truncated })
        },
        FsJob::ReadDirectory {
            id,
            root,
            path,
            excludes,
            show_hidden,
            respect_gitignore,
        } => {
            let excludes = listing::exclude_globs(&root, &excludes);
            let result = listing::directory(&path, &excludes, show_hidden, respect_gitignore);
            (id, Event::DirectoryListed { path, result })
        },
        FsJob::Mutate { id, mutation } => {
            let result = mutate::run(&mutation);
            (id, Event::PathMutated { mutation, result })
        },
    }
}

/// Classify `path` from its leading bytes and length.
fn classify(path: &Path, ignore_size: bool) -> Result<PathClass, String> {
    let len = regular_file(path)?.len();
    let head = read_head(path)?;
    let kind = if ignore_size {
        karet_filetype::classify_ignoring_size(path, &head)
    } else {
        karet_filetype::classify(path, &head, len)
    };
    let is_symlink =
        std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink());
    Ok(PathClass {
        kind,
        len,
        head,
        is_symlink,
    })
}

/// The metadata of `path`, refusing anything but a regular file (through links).
///
/// Opening a FIFO blocks until a writer appears, and a device can stream for
/// ever; either would hold the one serial worker, stalling every listing, walk
/// and mutation queued behind it. Neither has bytes a view could show.
fn regular_file(path: &Path) -> Result<std::fs::Metadata, String> {
    let metadata = std::fs::metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    Ok(metadata)
}

/// Read at most [`HEAD_BYTES`] from the start of `path`.
///
/// A short read is not an error: classification is defined over whatever leading
/// bytes exist, and an empty file is legitimately empty.
fn read_head(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;

    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut head = Vec::new();
    file.by_ref()
        .take(HEAD_BYTES as u64)
        .read_to_end(&mut head)
        .map_err(|error| error.to_string())?;
    Ok(head)
}

/// Read `len` bytes of `path` from `offset`, capped at [`MAX_CHUNK`].
fn read_chunk(path: &Path, offset: u64, len: u64) -> Result<FileChunk, String> {
    use std::io::Read;
    use std::io::Seek;

    let metadata = regular_file(path)?;
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    // Seeking past the end is legal and yields no bytes, which reads as a final
    // chunk — the right answer for a client that asked one range too many.
    file.seek(std::io::SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(len.min(MAX_CHUNK))
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(FileChunk {
        offset,
        bytes,
        total_len: metadata.len(),
        modified_nanos: modified_nanos(&metadata),
    })
}

/// When a file was last modified, in nanoseconds since the Unix epoch; `None`
/// where the filesystem does not say, or says a time outside that range.
fn modified_nanos(metadata: &std::fs::Metadata) -> Option<u64> {
    let since_epoch = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    u64::try_from(since_epoch.as_nanos()).ok()
}

/// [`read_chunk`] for an image a document's preview embeds, refused unless it is
/// a file inside one of `roots` and within the size guard.
///
/// Whoever wrote the document chose `path`, so containment is judged with every
/// link followed, and the file read is the one that was judged: a link out of the
/// workspace names a file outside it, however it is spelled.
fn read_preview_image(
    roots: &[PathBuf],
    path: &Path,
    offset: u64,
    len: u64,
) -> Result<FileChunk, String> {
    let resolved = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    let contained = roots
        .iter()
        .filter_map(|root| std::fs::canonicalize(root).ok())
        .any(|root| resolved.starts_with(root));
    if !contained {
        return Err(format!("{} is outside the workspace", path.display()));
    }
    if regular_file(&resolved)?.len() > karet_filetype::SIZE_GUARD {
        return Err(format!("{} is too large to preview", path.display()));
    }
    read_chunk(&resolved, offset, len)
}
