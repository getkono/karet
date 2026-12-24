//! Opening a file that has to be there already.
//!
//! A link, the file behind a diff, a reopened tab and a step through the
//! navigation history all name a file that should exist: when it does not, the
//! answer is a refusal, never a new empty document. Beside the workspace a stat
//! settles that before anything opens. For a remote workspace this machine's
//! disk says nothing, so the tab is reserved like any remote open and the
//! backend's classification settles it: a failure takes the reserved tab away
//! again and refuses.

use std::path::Path;
use std::path::PathBuf;

use karet_core::NotificationKind;
use karet_session::api::RequestId;

use crate::app::App;
use crate::app::notifications::Report;
use crate::tab::Tab;

impl App {
    /// Open the existing file `path` through `open`, or refuse with `missing`.
    pub(super) fn open_existing(
        &mut self,
        path: &Path,
        missing: String,
        open: impl FnOnce(&mut Self),
    ) {
        if !self.workspace_remote && !path.is_file() {
            self.notify(Report::Refusal, NotificationKind::Io, missing);
            return;
        }
        open(self);
        if !self.workspace_remote {
            return;
        }
        // No classification in flight means a tab already shows the file.
        if let Some(id) = self.classification_in_flight(path) {
            self.pending_existing.insert(id, missing);
        }
    }

    /// The classification `id` of `path` failed with `error`: when it answered an
    /// [`open_existing`](Self::open_existing), take the tabs reserved for the
    /// path away again and refuse. Returns whether it did.
    pub(super) fn refuse_missing(&mut self, id: RequestId, path: &Path, error: &str) -> bool {
        let Some(missing) = self.pending_existing.remove(&id) else {
            return false;
        };
        let waiting = |tab: &Tab| super::open::awaits_content(tab, path);
        while let Some(index) = self.tabs.iter().position(waiting) {
            self.close_tab_at(index);
        }
        for stored in self.stored.values_mut() {
            while let Some(index) = stored.tabs.iter().position(waiting) {
                if stored.tabs.len() == 1 {
                    stored.tabs = vec![Tab::welcome()];
                    stored.active = 0;
                    break;
                }
                stored.tabs.remove(index);
                if index < stored.active || stored.active == stored.tabs.len() {
                    stored.active -= 1;
                }
            }
        }
        // Closing remembers a tab for Reopen Closed Tab, which would only offer
        // the missing file again, ahead of the ones that can be reopened.
        self.closed.retain(|closed| closed != path);
        self.forget_navigation(path);
        self.notify(
            Report::Refusal,
            NotificationKind::Io,
            format!("{missing} ({error})"),
        );
        true
    }

    /// How a link's path is resolved before it is judged against the workspace:
    /// through this machine's symlinks beside the workspace, and as written for a
    /// remote one, whose directories this machine's links do not describe.
    pub(super) fn link_canonical(&self) -> fn(&Path) -> PathBuf {
        if self.workspace_remote {
            Path::to_path_buf
        } else {
            crate::paths::canonical_nearest
        }
    }
}
