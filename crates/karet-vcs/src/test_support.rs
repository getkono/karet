//! Shared real-Git fixtures for the engine's unit tests.

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use crate::VcsError;

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub(crate) struct TestRepo(pub(crate) PathBuf);

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs a fixture `git` command isolated from the developer's global and system
/// configuration, so a user's `init.defaultBranch`, hooks path, signing, or aliases
/// cannot change what a fixture builds. Config the environment supplies is dropped
/// too: it outranks the repository's own, so it would replace the identity and
/// signing key a fixture sets. Returns trimmed stdout, or the trimmed
/// stderr as [`VcsError::Git`].
pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<String, VcsError> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", null_device())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env("GIT_EDITOR", "true")
        .output()
        .map_err(|error| VcsError::Git(error.to_string()))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(VcsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

/// The platform's empty-config path for `GIT_CONFIG_GLOBAL`.
fn null_device() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

/// A fresh, empty, uniquely named temp directory removed on drop; not a repository.
pub(crate) fn scratch_dir(name: &str) -> Result<TestRepo, VcsError> {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("karet-vcs-{name}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&path).map_err(|error| VcsError::Git(error.to_string()))?;
    Ok(TestRepo(path))
}

/// A non-bare repository on `main` with a local identity and signing off.
///
/// The engine's own `git` subprocesses drop config the environment supplies but
/// still read the developer's global config file (only fixture commands ignore
/// it), so every global setting known to change a write's outcome is shadowed
/// here by a repository-local value.
pub(crate) fn init(name: &str) -> Result<TestRepo, VcsError> {
    let repo = scratch_dir(name)?;
    git(&repo.0, &["init", "-q", "-b", "main"])?;
    configure(repo)
}

/// [`init`], but with Git's SHA-256 object format, or `None` when the installed
/// `git` cannot create one (it predates `--object-format`, Git 2.29). Only that
/// refusal skips: every later fixture step still fails the test.
pub(crate) fn init_sha256(name: &str) -> Result<Option<TestRepo>, VcsError> {
    let repo = scratch_dir(name)?;
    if git(
        &repo.0,
        &["init", "-q", "-b", "main", "--object-format=sha256"],
    )
    .is_err()
    {
        return Ok(None);
    }
    configure(repo).map(Some)
}

/// The local identity, signing, and hooks settings every fixture repository gets.
fn configure(repo: TestRepo) -> Result<TestRepo, VcsError> {
    git(&repo.0, &["config", "user.email", "test@example.com"])?;
    git(&repo.0, &["config", "user.name", "karet test"])?;
    git(&repo.0, &["config", "commit.gpgsign", "false"])?;
    // `tag.gpgSign` turns a lightweight tag into an annotated one needing a message.
    git(&repo.0, &["config", "tag.gpgSign", "false"])?;
    // A global `core.hooksPath` would run the developer's hooks on test commits.
    git(&repo.0, &["config", "core.hooksPath", ".git/hooks"])?;
    Ok(repo)
}

pub(crate) fn commit(repo: &TestRepo, body: &str, message: &str) -> Result<String, VcsError> {
    write(&repo.0, "file.txt", body.as_bytes())?;
    git(&repo.0, &["add", "file.txt"])?;
    git(&repo.0, &["commit", "-q", "-m", message])?;
    git(&repo.0, &["rev-parse", "HEAD"])
}

pub(crate) fn write(dir: &Path, relative: &str, body: &[u8]) -> Result<(), VcsError> {
    let path = dir.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| VcsError::Git(error.to_string()))?;
    }
    std::fs::write(path, body).map_err(|error| VcsError::Git(error.to_string()))
}

/// An empty bare repository, for push/fetch round trips.
pub(crate) fn bare_remote(name: &str) -> Result<TestRepo, VcsError> {
    let repo = scratch_dir(&format!("{name}-bare"))?;
    git(&repo.0, &["init", "--bare", "-q"])?;
    Ok(repo)
}

/// Config supplied through the environment reaches neither a fixture's commits nor
/// the `git` commands the engine starts under test.
///
/// Git reads it from two places and ranks both above the repository's own config:
/// `GIT_CONFIG_COUNT` with its numbered keys, and `GIT_CONFIG_PARAMETERS`, which
/// `git -c` exports to the hooks and programs it runs. This re-runs the tests that
/// read an identity or signature back, and tests that commit, tag, rebase or run a
/// hook through the engine, with each set, in a child process because setting a
/// variable in this one would race the other tests. Falsified by dropping either
/// `env_remove` from [`git`], or either name from the engine's list.
#[test]
fn environment_supplied_config_does_not_reach_tests() -> Result<(), Box<dyn std::error::Error>> {
    const ISOLATED_TESTS: &[&str] = &[
        "detail::tests::commit_detail_reports_message_author_and_committer",
        // Compiled only with the feature that reads the signer's key.
        #[cfg(feature = "signature")]
        "detail::tests::ssh_signed_commit_exposes_a_fingerprint",
        "log::tests::log_returns_newest_first",
        "ops::tests::interactive_rebase_reorders_squashes_and_drops",
        "ops::tests::tags_create_annotate_label_and_delete",
        // Hooks are shell scripts, so their tests are Unix-only.
        #[cfg(unix)]
        "write::commit::tests::a_hooks_output_arrives_on_both_streams_and_the_commit_lands",
        "write::tests::stage_then_commit_roundtrip",
    ];
    let numbered: &[(&str, &str)] = &[
        ("GIT_CONFIG_COUNT", "6"),
        ("GIT_CONFIG_KEY_0", "user.name"),
        ("GIT_CONFIG_VALUE_0", "Someone"),
        ("GIT_CONFIG_KEY_1", "user.signingKey"),
        ("GIT_CONFIG_VALUE_1", "/nonexistent"),
        ("GIT_CONFIG_KEY_2", "commit.gpgSign"),
        ("GIT_CONFIG_VALUE_2", "true"),
        ("GIT_CONFIG_KEY_3", "tag.gpgSign"),
        ("GIT_CONFIG_VALUE_3", "true"),
        ("GIT_CONFIG_KEY_4", "gpg.program"),
        ("GIT_CONFIG_VALUE_4", "/nonexistent"),
        ("GIT_CONFIG_KEY_5", "core.hooksPath"),
        ("GIT_CONFIG_VALUE_5", "/nonexistent"),
    ];
    let parameters: &[(&str, &str)] = &[(
        "GIT_CONFIG_PARAMETERS",
        "'user.name'='Someone' 'user.signingKey'='/nonexistent' \
         'commit.gpgSign'='true' 'tag.gpgSign'='true' \
         'gpg.program'='/nonexistent' 'core.hooksPath'='/nonexistent'",
    )];
    let all_passed = format!("{} passed", ISOLATED_TESTS.len());
    for supplied in [numbered, parameters] {
        let output = Command::new(std::env::current_exe()?)
            .arg("--exact")
            .args(ISOLATED_TESTS)
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .envs(supplied.iter().copied())
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        // The count catches a renamed test, which `--exact` would silently skip.
        assert!(
            output.status.success() && stdout.contains(&all_passed),
            "with {supplied:?}: {stdout}"
        );
    }
    Ok(())
}
