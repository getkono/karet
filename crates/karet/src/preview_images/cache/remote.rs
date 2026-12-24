//! Reading the preview's images through the backend of a workspace on another
//! machine.
//!
//! The cache behaves as it does over a local disk, with each disk access replaced by
//! a read the backend answers later: a [`Probe`](Purpose::Probe) for the header that
//! sizes the image, a [`Body`](Purpose::Body) for the rest once it is painted, and a
//! [`Check`](Purpose::Check), costing no bytes, for the `stat` that notices a changed
//! file. The draw path only queues them; the app sends them after the frame.

use std::collections::VecDeque;
use std::time::UNIX_EPOCH;

use karet_session::api::FileChunk;
use karet_session::api::RequestId;

use super::*;

/// The most bytes one read asks for: the backend's own chunk cap.
const CHUNK: u64 = 1024 * 1024;

/// How many reads may be unanswered at once, so a document full of images does not
/// queue megabytes on the connection ahead of the user's next edit.
const MAX_IN_FLIGHT: usize = 4;

/// A read of a workspace image for the app to send as
/// `WorkspaceCommand::ReadPreviewImage`.
#[derive(Debug)]
pub(crate) struct ImageRead {
    /// The image, as the document names it: resolved without following links.
    pub(crate) path: PathBuf,
    /// Where to start.
    pub(crate) offset: u64,
    /// How many bytes to ask for.
    pub(crate) len: u64,
    purpose: Purpose,
}

/// What a read is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    /// The header, which sizes the image.
    Probe,
    /// Nothing but whether the file is still the one the cache holds.
    Check,
    /// The bytes after those already here, to decode.
    Body,
}

/// The reads of a remote workspace's images.
#[derive(Debug, Default)]
pub(super) struct Remote {
    /// The reads wanted and not sent yet.
    waiting: VecDeque<(PathBuf, Purpose)>,
    in_flight: HashMap<RequestId, ImageRead>,
    /// The start of each file read so far, all of it under its entry's stamp.
    partial: HashMap<PathBuf, Vec<u8>>,
}

impl Remote {
    /// Whether a read of `path` that `matches` is waiting or unanswered.
    fn asked(&self, path: &Path, matches: impl Fn(Purpose) -> bool) -> bool {
        self.waiting
            .iter()
            .any(|(asked, purpose)| asked == path && matches(*purpose))
            || self
                .in_flight
                .values()
                .any(|read| read.path == path && matches(read.purpose))
    }

    /// Want `purpose` of `path`, unless a read already on its way will tell as much.
    fn want(&mut self, path: &Path, purpose: Purpose) {
        let answered = match purpose {
            Purpose::Check => self.asked(path, |_| true),
            Purpose::Probe | Purpose::Body => self.asked(path, |asked| asked == purpose),
        };
        if !answered {
            self.waiting.push_back((path.to_path_buf(), purpose));
        }
    }
}

/// The file `src` names in the document at `source`, or `None` for a target that is
/// not a relative file at all.
///
/// Nothing here says whether it is inside the workspace: links on the way to it are
/// on the other machine, whose backend judges what they lead to.
pub(super) fn resolve(src: &str, source: &Path, root: &Path) -> Option<PathBuf> {
    match crate::links::resolve_with(src, source, root, crate::paths::lexically_normalize) {
        Ok(LinkTarget::WorkspaceFile { path, .. } | LinkTarget::OutsideWorkspaceFile(path)) => {
            Some(path)
        },
        _ => None,
    }
}

/// The identity of the contents `chunk` was read from.
fn stamp_of(chunk: &FileChunk) -> Stamp {
    Stamp {
        modified: chunk
            .modified_nanos
            .and_then(|nanos| UNIX_EPOCH.checked_add(Duration::from_nanos(nanos))),
        len: chunk.total_len,
    }
}

fn len_of(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

impl PreviewImages {
    /// Read every image through the backend from now on: the workspace is on another
    /// machine, and this one's disk says nothing about it.
    pub(crate) fn read_through_backend(&self) {
        self.state.borrow_mut().remote = Some(Remote::default());
    }

    pub(super) fn is_remote(&self) -> bool {
        self.state.borrow().remote.is_some()
    }

    /// The next read to send, or `None` when there is none, or enough are unanswered.
    /// The app reports back with [`Self::read_sent`] or [`Self::read_failed`].
    pub(crate) fn next_read(&self) -> Option<ImageRead> {
        let mut state = self.state.borrow_mut();
        let remote = state.remote.as_mut()?;
        if remote.in_flight.len() >= MAX_IN_FLIGHT {
            return None;
        }
        let (path, purpose) = remote.waiting.pop_front()?;
        let (offset, len) = match purpose {
            Purpose::Probe => (0, PROBE_BYTES),
            Purpose::Check => (0, 0),
            Purpose::Body => (
                remote.partial.get(&path).map_or(0, |bytes| len_of(bytes)),
                CHUNK,
            ),
        };
        Some(ImageRead {
            path,
            offset,
            len,
            purpose,
        })
    }

    /// `read` went out as request `id`.
    pub(crate) fn read_sent(&self, id: RequestId, read: ImageRead) {
        if let Some(remote) = &mut self.state.borrow_mut().remote {
            remote.in_flight.insert(id, read);
        }
    }

    /// `read` could not be sent.
    pub(crate) fn read_failed(&self, read: &ImageRead) {
        self.withdraw(&read.path);
    }

    /// Whether `id` is one of the preview's reads.
    pub(crate) fn awaits_read(&self, id: RequestId) -> bool {
        let state = self.state.borrow();
        let remote = state.remote.as_ref();
        remote.is_some_and(|remote| remote.in_flight.contains_key(&id))
    }

    /// Take the backend's answer to read `id`.
    ///
    /// Reads of one file can overlap a change to it, so every chunk is held to the
    /// stamp of the entry it is for: bytes of two versions are never joined, and a
    /// changed file is sized again from its new header.
    pub(crate) fn accept_read(&self, id: RequestId, result: Result<FileChunk, String>) {
        let read = self
            .state
            .borrow_mut()
            .remote
            .as_mut()
            .and_then(|remote| remote.in_flight.remove(&id));
        let Some(read) = read else {
            return;
        };
        // The backend refuses a file over the guard; no other answer is trusted to
        // fill this machine's memory either.
        let Some(chunk) = result
            .ok()
            .filter(|chunk| chunk.total_len <= MAX_FILE_BYTES && chunk.offset == read.offset)
        else {
            self.withdraw(&read.path);
            return;
        };
        let stamp = stamp_of(&chunk);
        if read.purpose == Purpose::Probe {
            self.accept_header(read.path, stamp, chunk.bytes);
            return;
        }
        let known = self
            .state
            .borrow()
            .entries
            .get(&read.path)
            .map(|entry| (entry.stamp, entry.id, matches!(entry.load, Load::Queued(_))));
        let Some((held, id, queued)) = known else {
            return;
        };
        if held != stamp {
            self.want(&read.path, Purpose::Probe);
        } else if read.purpose == Purpose::Body && queued {
            self.accept_body(&read.path, stamp, id, &chunk);
        }
    }

    /// The size of the remote image at `path`, last checked long enough ago (or
    /// never) to be asked about again. What is known stands until the answer.
    pub(super) fn check_remote(&self, path: &Path, checked: Instant) -> Option<(u32, u32)> {
        let known = self.state.borrow_mut().entries.get_mut(path).map(|entry| {
            entry.checked = checked;
            entry.dims
        });
        match known {
            Some(dims) => {
                self.want(path, Purpose::Check);
                dims
            },
            None => {
                self.want(path, Purpose::Probe);
                None
            },
        }
    }

    /// Load the rest of the image at `path`, or decode it at once when its header's
    /// read already brought the whole file.
    pub(super) fn fetch_body(&self, path: &Path, stamp: Stamp, id: u32) {
        let whole = self.state.borrow_mut().remote.as_mut().and_then(|remote| {
            match remote.partial.get(path) {
                Some(bytes) if len_of(bytes) >= stamp.len => remote.partial.remove(path),
                _ => None,
            }
        });
        match whole {
            Some(bytes) => self.decode(path.to_path_buf(), stamp, id, Some(bytes)),
            None => self.want(path, Purpose::Body),
        }
    }

    fn want(&self, path: &Path, purpose: Purpose) {
        if let Some(remote) = &mut self.state.borrow_mut().remote {
            remote.want(path, purpose);
        }
    }

    /// Size the image at `path` from its header, re-wrapping every preview when that
    /// changes the rows it takes.
    fn accept_header(&self, path: PathBuf, stamp: Stamp, head: Vec<u8>) {
        let reserved = {
            let mut state = self.state.borrow_mut();
            let reserved = state.entries.get(&path).and_then(|entry| entry.dims);
            if let Some(remote) = &mut state.remote {
                remote.partial.insert(path.clone(), head.clone());
            }
            reserved
        };
        let dims = self.admit(path.clone(), stamp, &head, Instant::now());
        {
            let mut state = self.state.borrow_mut();
            let State {
                entries, remote, ..
            } = &mut *state;
            let failed = entries
                .get(&path)
                .is_some_and(|entry| matches!(entry.load, Load::Failed));
            if failed && let Some(remote) = remote {
                remote.partial.remove(&path);
            }
        }
        if dims != reserved {
            self.generation.set(self.generation.get().wrapping_add(1));
        }
    }

    /// Add `chunk` to what is here of the image at `path`, and decode it once whole.
    fn accept_body(&self, path: &Path, stamp: Stamp, id: u32, chunk: &FileChunk) {
        let mut state = self.state.borrow_mut();
        let Some(remote) = &mut state.remote else {
            return;
        };
        let bytes = remote.partial.entry(path.to_path_buf()).or_default();
        // A header read in between may have started the file over; the bytes after
        // the ones here are then still to be asked for.
        let follows = len_of(bytes) == chunk.offset;
        if follows {
            bytes.extend_from_slice(&chunk.bytes);
        }
        if len_of(bytes) >= stamp.len {
            let whole = remote.partial.remove(path);
            drop(state);
            self.decode(path.to_path_buf(), stamp, id, whole);
        } else if follows && chunk.bytes.is_empty() {
            drop(state);
            self.withdraw(path); // short of its own length, and never going to end
        } else {
            remote.want(path, Purpose::Body);
        }
    }

    /// Stop showing the image at `path`, which the backend will not (or can no
    /// longer) read, releasing any rows it held.
    fn withdraw(&self, path: &Path) {
        let reserved = {
            let mut state = self.state.borrow_mut();
            if let Some(remote) = &mut state.remote {
                remote.partial.remove(path);
            }
            state.entries.get(path).and_then(|entry| entry.dims)
        };
        self.refuse(path, Instant::now());
        if reserved.is_some() {
            self.generation.set(self.generation.get().wrapping_add(1));
        }
    }
}
