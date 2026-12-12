//! Repository discovery and the `gix` error-mapping helpers shared by the other
//! modules. The `git` subprocess runners live in [`crate::subprocess`].

use std::path::Path;
use std::path::PathBuf;

use crate::Repository;
use crate::VcsError;

/// Map any error that implements [`std::fmt::Display`] into [`VcsError::Git`].
pub(crate) fn to_git<E: std::fmt::Display>(e: E) -> VcsError {
    VcsError::Git(e.to_string())
}

/// Map a discovery error: "no repository found" becomes [`VcsError::NotARepository`];
/// anything else (e.g. an inaccessible directory) becomes [`VcsError::Git`].
fn map_discover(e: gix::discover::Error) -> VcsError {
    use gix::discover::upwards::Error as U;
    match e {
        gix::discover::Error::Discover(
            U::NoGitRepository { .. }
            | U::NoGitRepositoryWithinCeiling { .. }
            | U::NoGitRepositoryWithinFs { .. }
            | U::NoMatchingCeilingDir
            | U::NoTrustedGitRepository { .. },
        ) => VcsError::NotARepository,
        other => VcsError::Git(other.to_string()),
    }
}

impl Repository {
    /// Discover the repository containing `path`, searching upwards through parents.
    ///
    /// # Errors
    /// Returns [`VcsError::NotARepository`] if no repository is found, or
    /// [`VcsError::Git`] for any other discovery failure.
    pub fn discover(path: &Path) -> Result<Self, VcsError> {
        let inner = gix::discover(path).map_err(map_discover)?;
        Ok(Self { inner })
    }

    /// The URL of the `origin` remote, if one is configured. Used to derive the
    /// `owner/repo` for forge lookups (e.g. GitHub commit verification).
    #[must_use]
    pub fn origin_url(&self) -> Option<String> {
        use gix::bstr::ByteSlice;
        self.inner
            .config_snapshot()
            .string("remote.origin.url")
            .map(|v| v.to_str_lossy().into_owned())
    }

    /// The canonical root of this repository's working tree, or `None` for a bare
    /// repository. Linked worktrees return the linked worktree root rather than the
    /// common repository directory.
    #[must_use]
    pub fn worktree_root(&self) -> Option<PathBuf> {
        self.inner
            .workdir()
            .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
    }

    /// The path of `path` relative to the repository's worktree root, or `None` when
    /// `path` lies outside the worktree (or the repository is bare). Both sides are
    /// canonicalized first (resolving `.`, `..`, and symlinks), so a relative `path`
    /// resolves against the process's current directory — the same resolution
    /// [`file_history`](Self::file_history) and [`file_at_rev`](Self::file_at_rev)
    /// apply to their `path` argument.
    #[must_use]
    pub fn path_in_worktree(&self, path: &Path) -> Option<PathBuf> {
        crate::changes::repo_relative(&self.inner, path)
    }

    /// The git-metadata directories whose contents a file watcher should observe to
    /// keep status fresh: the per-worktree git directory (holding `index`, `HEAD`,
    /// `MERGE_HEAD`) and, for a linked worktree, the common directory (holding
    /// `refs`, `packed-refs`). The two coincide for an ordinary repository and are
    /// deduplicated. Paths are canonicalized so they match the absolute paths a
    /// platform watcher reports.
    #[must_use]
    pub fn metadata_dirs(&self) -> Vec<PathBuf> {
        let git_dir = self.inner.git_dir();
        let common_dir = self.inner.common_dir();
        let mut dirs = vec![git_dir.to_path_buf()];
        if common_dir != git_dir {
            dirs.push(common_dir.to_path_buf());
        }
        dirs.iter()
            .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::Repository;
    use crate::VcsError;
    use crate::test_support;

    #[test]
    fn metadata_dirs_is_single_git_dir_for_normal_repo() -> Result<(), VcsError> {
        let guard = test_support::init("meta")?;
        let dir = guard.0.clone();

        let repo = Repository::discover(&dir)?;
        let dirs = repo.metadata_dirs();
        // A non-worktree repo has git_dir == common_dir, so exactly one entry.
        assert_eq!(dirs.len(), 1);
        assert!(dirs[0].ends_with(".git"));
        assert!(dirs[0].is_dir());
        Ok(())
    }

    #[test]
    fn path_in_worktree_maps_inside_and_rejects_outside() -> Result<(), VcsError> {
        let guard = test_support::init("rel")?;
        let dir = guard.0.clone();
        test_support::write(&dir, "sub/a.txt", b"x\n")?;

        let repo = Repository::discover(&dir)?;
        assert_eq!(
            repo.path_in_worktree(&dir.join("sub/a.txt")),
            Some(std::path::PathBuf::from("sub/a.txt"))
        );
        assert!(repo.path_in_worktree(&std::env::temp_dir()).is_none());
        Ok(())
    }

    #[test]
    fn worktree_root_is_canonical_repository_root() -> Result<(), VcsError> {
        let guard = test_support::init("worktree-root")?;
        let dir = guard.0.clone();
        std::fs::create_dir_all(dir.join("nested")).map_err(|e| VcsError::Git(e.to_string()))?;

        let repo = Repository::discover(&dir.join("nested"))?;
        let expected = std::fs::canonicalize(&dir).map_err(|e| VcsError::Git(e.to_string()))?;
        assert_eq!(repo.worktree_root().as_deref(), Some(expected.as_path()));
        Ok(())
    }

    /// A repository made with `git init --object-format=sha256` opens, and every
    /// read the editor relies on — status, the diff sides, history, branches, a
    /// committed file — answers with 64-digit ids, as do the `git`-subprocess
    /// writes. Skipped only when the installed `git` cannot create one.
    #[test]
    fn sha256_repository_reads_and_writes() -> Result<(), VcsError> {
        use std::path::Path;
        use std::path::PathBuf;

        use crate::Selection;
        use crate::StatusKind;

        let Some(guard) = test_support::init_sha256("sha256")? else {
            return Ok(());
        };
        let dir = guard.0.clone();
        let first = test_support::commit(&guard, "one\n", "first")?;
        assert_eq!(first.len(), 64, "the fixture is SHA-256: {first}");

        let repo = Repository::discover(&dir)?;
        assert_eq!(repo.head_hash()?.as_deref(), Some(first.as_str()));
        assert_eq!(repo.current_branch()?.as_deref(), Some("main"));
        assert!(
            repo.branches()?
                .iter()
                .any(|b| b.name == "main" && b.is_head)
        );
        assert_eq!(
            repo.file_at_rev(&dir.join("file.txt"), "HEAD")?,
            Some(b"one\n".to_vec())
        );

        test_support::write(&dir, "file.txt", b"two\n")?;
        test_support::write(&dir, "new.txt", b"new\n")?;
        let unstaged = repo.changes(Selection::Unstaged, None)?;
        let modified = unstaged
            .iter()
            .find(|c| c.path == Path::new("file.txt"))
            .ok_or_else(|| VcsError::Git("file.txt is not reported as changed".into()))?;
        assert_eq!(modified.status, StatusKind::Modified);
        assert_eq!(
            (modified.old.as_str(), modified.new.as_str()),
            ("one\n", "two\n")
        );
        assert!(unstaged.iter().any(|c| c.path == Path::new("new.txt")));

        repo.stage(&[PathBuf::from("file.txt"), PathBuf::from("new.txt")])?;
        assert_eq!(repo.changes(Selection::Staged, None)?.len(), 2);
        let second = repo.commit("second")?;
        assert_eq!(second.len(), 64, "the commit landed: {second}");
        assert!(repo.changes(Selection::Staged, None)?.is_empty());

        let log = repo.log(0, 10)?;
        let hashes: Vec<&str> = log.iter().map(|c| c.hash.as_str()).collect();
        assert_eq!(hashes, [second.as_str(), first.as_str()]);
        assert_eq!(log[0].parents, std::slice::from_ref(&first));
        assert_eq!(repo.resolve_commit("HEAD~1")?, first);
        let committed = repo.commit_changes(&second)?;
        assert_eq!(committed.len(), 2);
        let history = repo.file_history(&dir.join("file.txt"), 0, 10)?;
        assert_eq!(history.len(), 2);
        Ok(())
    }
}
