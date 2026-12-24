//! The seam-index worker: a dedicated thread that owns the index.
//!
//! Indexing a package parses every file in it, which is blocking, filesystem-bound work
//! that must never run on the actor thread. The index also *stays* here rather than being
//! rebuilt per request: it holds a parser pool and an edge store, an edit re-indexes one
//! file rather than the package, and queries evaluate against the live structure.
//!
//! Jobs coalesce the way the user's intent does. A newer index request supersedes an
//! unstarted older one, and so does a newer query — a reader typing into the filter box
//! means the last thing they typed, not every prefix of it. A re-index is never dropped,
//! because dropping one would leave the index describing text that no longer exists.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;

use karet_seam::CallGraph;
use karet_seam::GraphOptions;
use karet_seam::IndexOptions;
use karet_seam::SeamIndex;
use karet_seam::SeamPath;
use karet_seam::config::Configuration;
use karet_treesitter::ParserPool;

use crate::api::Event;
use crate::api::RequestId;
use crate::api::SeamQueryError;
use crate::api::SeamSync;
use crate::event_tx::EventTx;
use crate::seam_cache::SeamCache;

mod preview;
mod project;
mod sync;

pub(crate) use project::edges_of;
use project::metrics_of;
pub(crate) use project::node_view;
pub(crate) use project::summary_of;

/// One unit of background seam work.
pub(crate) enum SeamJob {
    /// Index a repository, streaming each package as it lands.
    Index {
        /// Correlates the answering events.
        id: RequestId,
        /// The package root to index.
        root: PathBuf,
        /// How much of it to index.
        options: IndexOptions,
        /// Whether the stored index may be trusted.
        mode: SeamSync,
    },
    /// Re-index one edited file in place.
    Reindex {
        /// Correlates the answering event.
        id: RequestId,
        /// The file that changed.
        path: PathBuf,
        /// Its current text, which may be unsaved buffer content.
        text: String,
    },
    /// Evaluate a query and answer with [`Event::SeamQueryResult`].
    Query {
        /// Correlates the answering event.
        id: RequestId,
        /// The query text, exactly as typed.
        text: String,
    },
    /// Fetch one node's edges and answer with [`Event::SeamNodeDetail`].
    Node {
        /// Correlates the answering event.
        id: RequestId,
        /// The node's identity.
        path: String,
    },
    /// Switch the active configuration and re-answer with [`Event::SeamIndexed`].
    SetConfiguration {
        /// Correlates the answering event.
        id: RequestId,
        /// The configuration to activate.
        name: String,
    },
}

/// Start the worker; the session sends [`SeamJob`]s and answers arrive on the shared
/// event stream.
pub(crate) fn spawn(events: EventTx, cache_dir: Option<PathBuf>) -> Sender<SeamJob> {
    let (jobs_tx, jobs_rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("karet-seam".to_owned())
        .spawn(move || run(&jobs_rx, &events, cache_dir));
    jobs_tx
}

/// The worker's own state: the index it owns and what it was built under.
#[derive(Default)]
struct Worker {
    /// Where the stored index lives, or `None` to keep none — the headless and test
    /// default, which never touches a user directory.
    cache_dir: Option<PathBuf>,
    index: Option<SeamIndex>,
    root: Option<PathBuf>,
    configuration: Option<Configuration>,
    available: Vec<Configuration>,
    pool: ParserPool,
    /// The one file kept in memory for source previews.
    preview: Option<preview::PreviewSource>,
    /// The call graph under the active configuration, built on first need.
    ///
    /// Lazily, because most of a session's node requests are for types and modules, and
    /// a large workspace's graph is worth building once rather than on every edit.
    calls: Option<CallGraph>,
}

fn run(jobs: &Receiver<SeamJob>, events: &EventTx, cache_dir: Option<PathBuf>) {
    let mut worker = Worker {
        cache_dir,
        ..Worker::default()
    };
    while let Ok(mut job) = jobs.recv() {
        // Coalesce what the user's intent coalesces: a newer index or query supersedes
        // an unstarted older one. A re-index is never dropped — losing one would leave
        // the index describing text that no longer exists.
        while let Ok(next) = jobs.try_recv() {
            if supersedes(&job, &next) {
                job = next;
            } else {
                worker.execute(job, events);
                job = next;
            }
        }
        worker.execute(job, events);
    }
}

/// Whether `next` makes `current` pointless: the reader's newest intent wins.
///
/// A held arrow key enqueues one node request per row, and every one but the last asks
/// about a node the reader has already moved past — which, now that a node request reads
/// and highlights a file, is a disk read and a parse each. A re-index is never dropped:
/// losing one would leave the index describing text that no longer exists.
///
/// Dropping a job leaves its request id unanswered forever. That is safe only because the
/// client overwrites its single in-flight seam-node slot on every send, so an abandoned id
/// can never be the one it is waiting on, and seam commands register no cancellation
/// entry. Should either stop being true, this rule has to deregister what it drops.
#[must_use]
fn supersedes(current: &SeamJob, next: &SeamJob) -> bool {
    matches!(
        (current, next),
        (SeamJob::Index { .. }, SeamJob::Index { .. })
            | (SeamJob::Query { .. }, SeamJob::Query { .. })
            | (SeamJob::Node { .. }, SeamJob::Node { .. })
    )
}

impl Worker {
    /// Run one job and emit its answer.
    fn execute(&mut self, job: SeamJob, events: &EventTx) {
        match job {
            SeamJob::Index {
                id,
                root,
                options,
                mode,
            } => self.index_workspace(id, &root, options, mode, events),
            SeamJob::Reindex { id, path, text } => self.reindex(id, &path, &text, events),
            SeamJob::Query { id, text } => self.query(id, &text, events),
            SeamJob::Node { id, path } => self.node(id, &path, events),
            SeamJob::SetConfiguration { id, name } => self.set_configuration(id, &name, events),
        }
    }

    /// Build the index for everything under `root`, reporting each package as it lands.
    ///
    /// The configuration is resolved *before* the walk rather than after it, because each
    /// package is sent the moment it is finished and has to be right on arrival.
    fn index_workspace(
        &mut self,
        id: RequestId,
        root: &std::path::Path,
        options: IndexOptions,
        mode: SeamSync,
        events: &EventTx,
    ) {
        if mode == SeamSync::Forced {
            // Deleted before the walk, not merely ignored: this is the recourse when the
            // stored index is itself the problem, so it must not survive the run.
            SeamCache::remove(self.cache_dir.as_deref(), root);
        }
        let cache = match mode {
            SeamSync::Incremental => SeamCache::load(self.cache_dir.as_deref(), root),
            SeamSync::Forced => SeamCache::empty(),
        };

        self.available = project::configurations_for(root);
        self.configuration = self.available.first().cloned();
        // Measured under the configuration just replaced, whatever the walk returns.
        self.calls = None;

        let observer = sync::Observer::new(id, &cache, self.configuration.clone(), events);
        let built = karet_seam::index_workspace_with(root, options, &observer);
        let parsed = observer.parsed();
        let walked = observer.walked();

        match built {
            Ok(index) => {
                self.index = Some(index);
                self.root = Some(root.to_path_buf());
                // A rebuilt index may describe entirely different files.
                self.preview = None;
                self.apply_configuration();

                let summary = self.summary();
                events.emit(
                    Some(id),
                    Event::SeamIndexFinished {
                        summary,
                        parsed,
                        files: walked,
                    },
                );
                SeamCache::save(
                    self.cache_dir.as_deref(),
                    root,
                    observer.into_contributions(),
                );
            },
            Err(error) => {
                events.emit(
                    Some(id),
                    Event::SeamIndexFailed {
                        message: error.to_string(),
                    },
                );
            },
        }
    }

    /// What the index currently amounts to.
    fn summary(&self) -> crate::api::SeamSummary {
        let Some(index) = self.index.as_ref() else {
            return project::summary_of(
                &SeamIndex::new(),
                self.root.as_deref(),
                self.configuration.as_ref(),
                &self.available,
            );
        };
        project::summary_of(
            index,
            self.root.as_deref(),
            self.configuration.as_ref(),
            &self.available,
        )
    }

    /// Re-index one file, then re-answer with the whole tree.
    ///
    /// The re-index itself is incremental — only this file's nodes are rebuilt — but the
    /// answer carries the full tree, because the presentation layer holds a copy and a
    /// partial update would leave it inconsistent for no saving worth having.
    fn reindex(&mut self, id: RequestId, path: &std::path::Path, text: &str, events: &EventTx) {
        let Some(index) = self.index.as_mut() else {
            // Unreachable from the editor, which only re-indexes a file the index is
            // known to hold. Nothing to rebuild, but the request still answers.
            self.emit_index(Some(id), events);
            return;
        };
        // Adopted rather than dropped: `Reindex` carries the caller's text, which may be
        // an unsaved buffer, and the pane must quote what the index actually read.
        self.preview = Some(preview::PreviewSource::adopt(path, text));
        // A file that will not parse leaves the previous tree standing rather than
        // emptying the view mid-edit -- and that standing tree is the answer.
        // `reindex_file` detects every failure before it removes the file's old
        // nodes, so on `Err` the tree really is the one that stood before.
        if karet_seam::reindex_file(index, &mut self.pool, path, text).is_ok() {
            self.apply_configuration();
        }
        self.emit_index(Some(id), events);
    }

    /// Evaluate a query against the live index.
    fn query(&mut self, id: RequestId, text: &str, events: &EventTx) {
        let Some(index) = self.index.as_ref() else {
            // Answer anyway. An unanswered request leaves its id outstanding forever, and
            // the view goes on believing a filter is still running that never was. Not an
            // `error`, because nothing was wrong with the query — there is simply nothing
            // to evaluate it against, which the view is already saying.
            events.emit(
                Some(id),
                Event::SeamQueryResult {
                    nodes: Vec::new(),
                    configuration: None,
                    error: None,
                },
            );
            return;
        };
        match karet_seam::query::parse(text) {
            Ok(query) => {
                // A `config:` directive in the query switches the evaluation context, so
                // the same string means the same thing whether typed or sent by an agent.
                let result = karet_seam::query::evaluate(&query, index);
                let nodes = result
                    .nodes
                    .into_iter()
                    .filter_map(|node| index.path(node).map(ToString::to_string))
                    .collect();
                events.emit(
                    Some(id),
                    Event::SeamQueryResult {
                        nodes,
                        configuration: result.configuration,
                        error: None,
                    },
                );
            },
            Err(error) => {
                events.emit(
                    Some(id),
                    Event::SeamQueryResult {
                        nodes: Vec::new(),
                        configuration: None,
                        error: Some(SeamQueryError {
                            message: error.describe(),
                            start: error.span.start,
                            end: error.span.end,
                            suggestions: error.suggestions,
                        }),
                    },
                );
            },
        }
    }

    /// Answer with one node's edges and the source behind it.
    ///
    /// Both in one answer rather than two: they describe the same node, they are
    /// invalidated by the same keypress, and splitting them would let the pane show one
    /// node's source beneath another node's relations.
    fn node(&mut self, id: RequestId, path: &str, events: &EventTx) {
        // Only a node with calls to show needs the graph: a type or a module answers
        // without one, so selecting them never pays for a build.
        let involves_calls = |index: &SeamIndex| {
            path.parse::<SeamPath>()
                .ok()
                .and_then(|parsed| index.resolve(&parsed))
                .is_some_and(|node| {
                    index.calls().callable(node).is_some()
                        || index
                            .edges()
                            .to_of_kind(node, karet_seam::EdgeKind::Calls)
                            .next()
                            .is_some()
                })
        };
        if self.calls.is_none()
            && let Some(index) = self.index.as_ref()
            && involves_calls(index)
        {
            self.calls = Some(CallGraph::build(
                index,
                &GraphOptions {
                    configuration: self
                        .configuration
                        .clone()
                        .unwrap_or_else(Configuration::unconfigured),
                    ..GraphOptions::default()
                },
            ));
        }
        let Some(index) = self.index.as_ref() else {
            // Empty rather than silent, matching what an unknown node already answers.
            events.emit(
                Some(id),
                Event::SeamNodeDetail {
                    node: path.to_owned(),
                    edges: Vec::new(),
                    metrics: None,
                    preview: Err(preview::no_index()),
                },
            );
            return;
        };
        let target = path
            .parse::<SeamPath>()
            .ok()
            .and_then(|parsed| index.resolve(&parsed));
        let located = target.and_then(|id| index.node(id)).and_then(|node| {
            index
                .file_path(node.location.file)
                .map(|file| (file.to_path_buf(), node.location))
        });
        let graph = self.calls.as_ref();
        let edges = target
            .map(|node| edges_of(index, graph, node))
            .unwrap_or_default();
        let metrics = target
            .zip(graph)
            .and_then(|(node, graph)| metrics_of(graph, node));
        let preview = match located {
            Some((file, at)) => preview::preview_for(&mut self.preview, &file, at.range, at.header),
            None => Err(preview::no_index()),
        };
        events.emit(
            Some(id),
            Event::SeamNodeDetail {
                node: path.to_owned(),
                edges,
                metrics,
                preview,
            },
        );
    }

    /// Switch configuration and re-evaluate every node's membership.
    fn set_configuration(&mut self, id: RequestId, name: &str, events: &EventTx) {
        if let Some(found) = self
            .available
            .iter()
            .find(|candidate| candidate.name == name)
            .cloned()
        {
            self.configuration = Some(found);
        }
        self.apply_configuration();
        self.emit_index(Some(id), events);
    }

    /// Re-evaluate membership and rollups under the active configuration.
    ///
    /// Every change to the index or the configuration comes through here, so this is
    /// also where the call graph measured from them is dropped, to be rebuilt on the
    /// next node request that needs it.
    fn apply_configuration(&mut self) {
        self.calls = None;
        let (Some(index), Some(configuration)) = (self.index.as_mut(), self.configuration.as_ref())
        else {
            return;
        };
        karet_seam::config::apply(index, configuration);
    }

    /// Emit the whole tree plus its summary, or -- with no index built yet -- say so,
    /// so a request that expected a tree is still answered.
    fn emit_index(&self, id: Option<RequestId>, events: &EventTx) {
        let Some(index) = self.index.as_ref() else {
            events.emit(
                id,
                Event::SeamIndexFailed {
                    message: "no seam index has been built".to_owned(),
                },
            );
            return;
        };
        // Walked from the roots rather than iterated out of the arena's map: the order
        // nodes cross the wire in is the order the view lists them in, and a map's order
        // is not stable between runs. Roots first in index order, then each subtree in
        // source order.
        let nodes = index
            .roots()
            .iter()
            .flat_map(|root| index.subtree(*root))
            .filter_map(|id| index.node(id))
            .filter_map(|node| node_view(index, node))
            .collect();
        let summary = summary_of(
            index,
            self.root.as_deref(),
            self.configuration.as_ref(),
            &self.available,
        );
        events.emit(id, Event::SeamIndexed { summary, nodes });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node_job(path: &str) -> SeamJob {
        SeamJob::Node {
            id: RequestId(1),
            path: path.to_owned(),
        }
    }

    fn query_job(text: &str) -> SeamJob {
        SeamJob::Query {
            id: RequestId(1),
            text: text.to_owned(),
        }
    }

    fn reindex_job() -> SeamJob {
        SeamJob::Reindex {
            id: RequestId(1),
            path: PathBuf::from("src/lib.rs"),
            text: String::new(),
        }
    }

    #[test]
    fn a_newer_node_request_supersedes_an_unstarted_older_one() {
        // A held arrow key would otherwise read and parse one file per row travelled.
        assert!(supersedes(&node_job("a"), &node_job("b")));
    }

    #[test]
    fn a_reindex_is_never_superseded() {
        // Dropping one would leave the index describing text that no longer exists.
        assert!(!supersedes(&reindex_job(), &reindex_job()));
    }

    #[test]
    fn superseding_is_per_kind_rather_than_newest_wins() {
        assert!(!supersedes(&node_job("a"), &query_job("lens:api")));
        assert!(!supersedes(&query_job("lens:api"), &node_job("a")));
    }

    /// The kind `path` resolves to in the worker's index, so a test can prove the node it
    /// asks about exists and is the kind it means, not an unknown path answered empty.
    fn kind_of(worker: &Worker, path: &str) -> Option<karet_seam::NodeKind> {
        let index = worker.index.as_ref()?;
        let id = index.resolve(&path.parse::<SeamPath>().ok()?)?;
        index.node(id).map(|node| node.kind)
    }

    #[test]
    fn selecting_a_type_or_a_module_never_builds_the_call_graph() {
        if karet_treesitter::languages::RUST.is_none() {
            return;
        }
        let Ok(dir) = tempfile::tempdir() else {
            return;
        };
        let src = dir.path().join("src");
        let written = std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"calls\"\nversion = \"0.1.0\"\n",
        )
        .and_then(|()| std::fs::create_dir_all(&src))
        .and_then(|()| {
            std::fs::write(
                src.join("lib.rs"),
                "pub fn top() { leaf(); }\nfn leaf() {}\npub struct Shape;\n\
                 pub mod geometry {\n    pub struct Point;\n}\n",
            )
        });
        assert!(written.is_ok(), "{written:?}");
        let (events, mut rx) = EventTx::channel();
        let mut worker = Worker::default();
        worker.execute(
            SeamJob::Index {
                id: RequestId(1),
                root: dir.path().to_path_buf(),
                options: IndexOptions::default(),
                mode: SeamSync::Forced,
            },
            &events,
        );
        assert!(worker.index.is_some(), "the package must index");
        assert_eq!(
            kind_of(&worker, "calls::Shape"),
            Some(karet_seam::NodeKind::Type)
        );
        assert_eq!(
            kind_of(&worker, "calls::geometry"),
            Some(karet_seam::NodeKind::Module)
        );

        for path in ["calls::Shape", "calls::geometry"] {
            worker.execute(node_job(path), &events);
            assert!(
                worker.calls.is_none(),
                "selecting {path} built the call graph"
            );
        }
        // Each request was still answered, with the detail of the node it asked about.
        let mut answered = Vec::new();
        while let Ok((_, event)) = rx.try_recv() {
            if let Event::SeamNodeDetail { node, .. } = event {
                answered.push(node);
            }
        }
        assert_eq!(answered, ["calls::Shape", "calls::geometry"]);

        // The control: a function does need the graph, so the guard is what kept it unbuilt.
        assert_eq!(
            kind_of(&worker, "calls::top"),
            Some(karet_seam::NodeKind::Function)
        );
        worker.execute(node_job("calls::top"), &events);
        assert!(
            worker.calls.is_some(),
            "a function's detail builds the graph"
        );
    }
}
