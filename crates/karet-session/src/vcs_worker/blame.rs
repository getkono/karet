//! Buffer blame on the VCS worker: per-version cached line attribution via
//! `blameline`, mapped onto the current buffer's line positions.

use std::collections::HashMap;
use std::path::PathBuf;

use karet_core::BlameAttribution;

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct BlameCacheKey {
    doc: DocumentId,
    version: u64,
    path: PathBuf,
    head: String,
}

pub(super) type BlameCache = HashMap<BlameCacheKey, Vec<BlameAttribution>>;

pub(super) fn blame(
    cache: &mut BlameCache,
    root: &Option<PathBuf>,
    doc: DocumentId,
    version: u64,
    path: &Path,
    text: &str,
    line: u32,
) -> Result<Option<BlameAttribution>, String> {
    let Some(root) = root.as_ref() else {
        return Ok(None);
    };
    let repo = match Repository::discover(root) {
        Ok(repo) => repo,
        Err(VcsError::NotARepository) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let Some(head_hash) = repo.head_hash().map_err(|error| error.to_string())? else {
        return Ok(None);
    };
    let key = BlameCacheKey {
        doc,
        version,
        path: path.to_path_buf(),
        head: head_hash,
    };
    if let Some(attribution) = cache.get(&key) {
        return Ok(attribution.get(line as usize).cloned());
    }
    let Some(head) = repo
        .file_at_rev(path, "HEAD")
        .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    let Ok(head) = String::from_utf8(head) else {
        return Ok(None);
    };
    let groups = match blameline::blame_file(root, path) {
        Ok(groups) => groups,
        Err(blameline::BlameError::NotARepository | blameline::BlameError::NotCommitted(_)) => {
            return Ok(None);
        },
        Err(error) => return Err(error.to_string()),
    };
    let current_lines: Vec<&str> = text.lines().collect();
    let head_lines: Vec<&str> = head.lines().collect();
    let attribution = map_attribution(&current_lines, &head_lines, &groups);
    let result = attribution.get(line as usize).cloned();
    // Cursor movement reuses this full-file mapping. Keep only the newest version
    // for a document so typing cannot grow the worker cache without bound.
    cache.retain(|cached, _| cached.doc != doc);
    cache.insert(key, attribution);
    Ok(result)
}

fn map_attribution(
    current: &[&str],
    head: &[&str],
    groups: &[blameline::BlameGroup],
) -> Vec<BlameAttribution> {
    let mut positions: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, content) in head.iter().enumerate() {
        positions.entry(content).or_default().push(index);
    }
    let mut by_head = vec![BlameAttribution::Uncommitted; head.len()];
    for group in groups {
        let commit = BlameCommit {
            hash: group.commit_hash.clone(),
            author: group.author.clone(),
            author_time: group.author_time,
        };
        let start = group.lines.start.saturating_sub(1) as usize;
        let end = (group.lines.end as usize).min(by_head.len());
        for item in by_head.iter_mut().take(end).skip(start) {
            *item = BlameAttribution::Commit(commit.clone());
        }
    }
    current
        .iter()
        .enumerate()
        .map(|(index, content)| {
            if head.get(index) == Some(content) {
                return by_head
                    .get(index)
                    .cloned()
                    .unwrap_or(BlameAttribution::Uncommitted);
            }
            match positions.get(content).map(Vec::as_slice) {
                Some([unique]) => by_head
                    .get(*unique)
                    .cloned()
                    .unwrap_or(BlameAttribution::Uncommitted),
                _ => BlameAttribution::Uncommitted,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(hash: &str) -> BlameAttribution {
        BlameAttribution::Commit(BlameCommit {
            hash: hash.to_string(),
            author: "Ada".to_string(),
            author_time: 1_773_619_200,
        })
    }

    #[test]
    fn current_buffer_mapping_keeps_exact_and_unique_moved_lines() {
        let groups = vec![blameline::BlameGroup {
            lines: blameline::LineRange { start: 1, end: 3 },
            commit_hash: "one".to_string(),
            message: "change".to_string(),
            author: "Ada".to_string(),
            date: "2026-03-16T00:00:00+00:00".to_string(),
            author_time: 1_773_619_200,
        }];
        let mapped = map_attribution(&["a", "new", "c", "b"], &["a", "b", "c"], &groups);
        assert_eq!(mapped[0], commit("one"));
        assert_eq!(mapped[1], BlameAttribution::Uncommitted);
        assert_eq!(mapped[2], commit("one"));
        assert_eq!(mapped[3], commit("one"));
    }

    /// The attribution's time comes from blameline's integer `author_time`,
    /// never from re-parsing the display `date`: a group whose `date` no
    /// parser reads still attributes its lines instead of showing them as
    /// Uncommitted.
    #[test]
    fn attribution_time_does_not_depend_on_the_display_date() {
        let groups = vec![blameline::BlameGroup {
            lines: blameline::LineRange { start: 1, end: 1 },
            commit_hash: "one".to_string(),
            message: "change".to_string(),
            author: "Ada".to_string(),
            date: "not a date".to_string(),
            author_time: 1_773_619_200,
        }];
        let mapped = map_attribution(&["a"], &["a"], &groups);
        assert_eq!(mapped, vec![commit("one")]);
    }

    #[test]
    fn ambiguous_moved_lines_are_uncommitted() {
        let mapped = map_attribution(&["x"], &["a", "x", "x"], &[]);
        assert_eq!(mapped, vec![BlameAttribution::Uncommitted]);
    }

    /// Run `git` in `root` isolated from the developer's configuration, with a
    /// fixed identity and no signing; `Err` on a failed launch or exit.
    fn git(root: &Path, args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
        let status = std::process::Command::new("git")
            .args([
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=karet test",
            ])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(root)
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("git {args:?} failed: {status}").into())
        }
    }

    /// A blame job dispatched through the worker in a SHA-256 repository answers
    /// with the commit's 64-digit id rather than a failure notification, and a
    /// line-changes job marks an edited line against the `HEAD` blob.
    #[test]
    fn blame_and_line_change_jobs_work_in_a_sha256_repository()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let root = std::fs::canonicalize(dir.path())?;
        // Skip only when `git` is missing or predates SHA-256 repositories.
        if git(&root, &["init", "-q", "--object-format=sha256"]).is_err() {
            return Ok(());
        }
        std::fs::write(root.join("a.txt"), "one\ntwo\n")?;
        git(&root, &["add", "a.txt"])?;
        git(&root, &["commit", "-q", "-m", "first"])?;
        let hub = crate::cancellation::CancellationHub::default();
        let (tx, mut rx) = crate::event_tx::EventTx::channel();
        run(
            &Some(root.clone()),
            &tx,
            &mut BlameCache::new(),
            &mut None,
            VcsJob::Blame {
                id: RequestId(1),
                doc: DocumentId(1),
                version: 1,
                path: root.join("a.txt"),
                text: "one\ntwo\n".to_string(),
                line: 1,
                cancel: hub.register(RequestId(1)),
            },
        );
        let events: Vec<(Option<RequestId>, Event)> =
            std::iter::from_fn(|| rx.try_recv().ok()).collect();
        let hash = events.iter().find_map(|(_, event)| match event {
            Event::BlameResult {
                attribution: Ok(Some(BlameAttribution::Commit(commit))),
                ..
            } => Some(commit.hash.clone()),
            _ => None,
        });
        assert!(
            hash.is_some_and(|hash| hash.len() == 64),
            "a blame result naming a SHA-256 commit: {events:?}"
        );

        // Gutter markers read the same `HEAD` blob; a read failure there would
        // silently mark nothing, so an edited line must be marked.
        run(
            &Some(root.clone()),
            &tx,
            &mut BlameCache::new(),
            &mut None,
            VcsJob::LineChanges {
                id: RequestId(2),
                doc: DocumentId(1),
                version: 2,
                path: root.join("a.txt"),
                text: "one\nTWO\n".to_string(),
                cancel: hub.register(RequestId(2)),
            },
        );
        let events: Vec<(Option<RequestId>, Event)> =
            std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            events.iter().any(|(_, event)| matches!(
                event,
                Event::LineChanges { markers, .. } if !markers.is_empty()
            )),
            "the edited line is marked: {events:?}"
        );
        Ok(())
    }

    /// A blame in a repository gix cannot read answers with a `BlameResult`
    /// whose error names the configuration key at fault, and raises no
    /// notification: blame runs on every cursor move, so a notification
    /// would repeat on each one.
    #[test]
    fn a_blame_failure_is_a_result_not_a_notification() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let root = std::fs::canonicalize(dir.path())?;
        // Skip only when `git` is missing.
        if git(&root, &["init", "-q"]).is_err() {
            return Ok(());
        }
        git(&root, &["config", "core.repositoryformatversion", "1"])?;
        git(&root, &["config", "extensions.objectFormat", "sha512"])?;
        std::fs::write(root.join("a.txt"), "one\n")?;
        let hub = crate::cancellation::CancellationHub::default();
        let (tx, mut rx) = crate::event_tx::EventTx::channel();
        run(
            &Some(root.clone()),
            &tx,
            &mut BlameCache::new(),
            &mut None,
            VcsJob::Blame {
                id: RequestId(1),
                doc: DocumentId(1),
                version: 1,
                path: root.join("a.txt"),
                text: "one\n".to_string(),
                line: 0,
                cancel: hub.register(RequestId(1)),
            },
        );
        let events: Vec<(Option<RequestId>, Event)> =
            std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            !events
                .iter()
                .any(|(_, event)| matches!(event, Event::Notification { .. })),
            "no notification: {events:?}"
        );
        assert!(
            events.iter().any(|(id, event)| *id == Some(RequestId(1))
                && matches!(
                    event,
                    Event::BlameResult { attribution: Err(reason), .. }
                        if reason.contains("extensions.objectFormat")
                )),
            "a blame result naming the key at fault: {events:?}"
        );
        Ok(())
    }
}
