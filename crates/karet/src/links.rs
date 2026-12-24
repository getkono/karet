//! Trust-aware Markdown link resolution and desktop activation.

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use thiserror::Error;
use url::Url;

use crate::paths::canonical_nearest;

/// A validated link target with its workspace boundary made explicit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// A web or mail link that may be delegated to the platform opener.
    ExternalUrl(String),
    /// A file contained by the workspace, including a terminal-safe file URI.
    WorkspaceFile { path: PathBuf, uri: String },
    /// A relative file link that resolves beyond the workspace boundary.
    OutsideWorkspaceFile(PathBuf),
}

impl LinkTarget {
    /// The URI safe to expose through OSC 8, when activation does not require a
    /// workspace-boundary confirmation.
    pub(crate) fn osc8_uri(&self) -> Option<&str> {
        match self {
            Self::ExternalUrl(url) => Some(url),
            Self::WorkspaceFile { uri, .. } => Some(uri),
            Self::OutsideWorkspaceFile(_) => None,
        }
    }
}

/// Why a Markdown target cannot be activated.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub(crate) enum LinkError {
    /// The target contains bytes that could inject a terminal control sequence.
    #[error("link target contains control characters")]
    ControlCharacter,
    /// Only explicitly safe schemes are accepted.
    #[error("unsupported link scheme `{0}`")]
    UnsupportedScheme(String),
    /// The URL is malformed or lacks required addressing information.
    #[error("invalid link target")]
    Invalid,
    /// Markdown file targets must be relative to their source document.
    #[error("file links must be relative to the Markdown document")]
    AbsoluteFile,
}

/// Validate `raw` and resolve relative file targets against `source`.
///
/// The workspace boundary is judged with this machine's symlinks resolved.
pub(crate) fn resolve(raw: &str, source: &Path, root: &Path) -> Result<LinkTarget, LinkError> {
    resolve_with(raw, source, root, canonical_nearest)
}

/// [`resolve`], putting each path in its canonical form through `canonical`:
/// a workspace on another machine is not described by this one's symlinks.
pub(crate) fn resolve_with(
    raw: &str,
    source: &Path,
    root: &Path,
    canonical: fn(&Path) -> PathBuf,
) -> Result<LinkTarget, LinkError> {
    if raw.chars().any(char::is_control) {
        return Err(LinkError::ControlCharacter);
    }
    if let Some(scheme) = explicit_scheme(raw) {
        let url = Url::parse(raw).map_err(|_| LinkError::Invalid)?;
        return match scheme.as_str() {
            "http" | "https" if url.host_str().is_some() => Ok(LinkTarget::ExternalUrl(url.into())),
            "mailto" if !url.path().is_empty() => Ok(LinkTarget::ExternalUrl(url.into())),
            "http" | "https" | "mailto" => Err(LinkError::Invalid),
            _ => Err(LinkError::UnsupportedScheme(scheme)),
        };
    }

    let path_part = raw.split(['?', '#']).next().unwrap_or_default();
    if Path::new(path_part).is_absolute() {
        return Err(LinkError::AbsoluteFile);
    }
    let root = absolute(root).map_err(|_| LinkError::Invalid)?;
    let source = if source.is_absolute() {
        source.to_path_buf()
    } else {
        root.join(source)
    };
    let base = Url::from_file_path(&source).map_err(|()| LinkError::Invalid)?;
    let joined = base.join(raw).map_err(|_| LinkError::Invalid)?;
    if joined.scheme() != "file"
        || joined.host_str().is_some()
        || joined.username() != ""
        || joined.password().is_some()
        || joined.query().is_some()
    {
        return Err(LinkError::Invalid);
    }
    let path = joined.to_file_path().map_err(|()| LinkError::Invalid)?;
    let resolved_root = canonical(&root);
    let resolved_path = canonical(&path);
    if !resolved_path.starts_with(&resolved_root) {
        return Ok(LinkTarget::OutsideWorkspaceFile(resolved_path));
    }

    let mut uri = Url::from_file_path(&resolved_path).map_err(|()| LinkError::Invalid)?;
    uri.set_fragment(joined.fragment());
    Ok(LinkTarget::WorkspaceFile {
        path: resolved_path,
        uri: uri.into(),
    })
}

/// Validate an absolute target a language server supplied, such as a document
/// link's: a web or mail URL as [`resolve`] accepts one, or a `file:` URI,
/// whose workspace boundary is made explicit as for a relative Markdown link.
///
/// A `file:` URI's fragment may name where to land, VS Code's way: `#L12` or
/// `#L12,5` (one-based line, then column; the `L` is optional). It is returned
/// zero-based beside the target; any other fragment is not a position.
/// `canonical` is as for [`resolve_with`].
pub(crate) fn resolve_absolute(
    raw: &str,
    root: &Path,
    canonical: fn(&Path) -> PathBuf,
) -> Result<(LinkTarget, Option<karet_core::LineCol>), LinkError> {
    if raw.chars().any(char::is_control) {
        return Err(LinkError::ControlCharacter);
    }
    match explicit_scheme(raw).as_deref() {
        Some("file") => {},
        Some(_) => return resolve_with(raw, root, root, canonical).map(|target| (target, None)),
        None => return Err(LinkError::Invalid),
    }
    let url = Url::parse(raw).map_err(|_| LinkError::Invalid)?;
    let path = url.to_file_path().map_err(|()| LinkError::Invalid)?;
    let position = url.fragment().and_then(fragment_position);
    let root = absolute(root).map_err(|_| LinkError::Invalid)?;
    let resolved_root = canonical(&root);
    let resolved_path = canonical(&path);
    if !resolved_path.starts_with(&resolved_root) {
        return Ok((LinkTarget::OutsideWorkspaceFile(resolved_path), position));
    }
    let uri = Url::from_file_path(&resolved_path).map_err(|()| LinkError::Invalid)?;
    let target = LinkTarget::WorkspaceFile {
        path: resolved_path,
        uri: uri.into(),
    };
    Ok((target, position))
}

/// The zero-based position a `L<line>[,<column>]` fragment names (one-based,
/// the `L` optional), or `None` for a fragment that is not one.
fn fragment_position(fragment: &str) -> Option<karet_core::LineCol> {
    let spec = fragment.strip_prefix('L').unwrap_or(fragment);
    let (line, column) = match spec.split_once(',') {
        Some((line, column)) => (line, Some(column)),
        None => (spec, None),
    };
    let line: u32 = line.parse().ok()?;
    let column: u32 = match column {
        Some(column) => column.parse().ok()?,
        None => 1,
    };
    Some(karet_core::LineCol::new(
        line.checked_sub(1)?,
        column.saturating_sub(1),
    ))
}

/// Accept `url` as a target safe to hand a terminal through OSC 8.
///
/// Two hazards, one guard. A control character in the target would close the
/// escape sequence early and let the rest of the string reach the terminal as
/// commands, so any control character is refused outright. And a scheme outside
/// the allowlist (`javascript:`, `data:`, …) has no business in a hyperlink the
/// user may activate, so only the schemes this application itself constructs are
/// admitted.
///
/// Every URI that reaches [`osc8`](crate::ui) passes through here, whether it was
/// resolved from Markdown or built from a commit-message reference.
pub(crate) fn safe_external(url: &str) -> Option<&str> {
    if url.chars().any(char::is_control) {
        return None;
    }
    let scheme = explicit_scheme(url)?;
    matches!(scheme.as_str(), "http" | "https" | "mailto" | "file").then_some(url)
}

/// Ask the platform desktop to activate a validated URL.
pub(crate) fn open_external(target: &str) -> std::io::Result<()> {
    let (program, args) = opener(target);
    Command::new(program).args(args).spawn().map(|_| ())
}

#[cfg(target_os = "macos")]
fn opener(target: &str) -> (&'static str, Vec<&str>) {
    ("open", vec![target])
}

#[cfg(target_os = "windows")]
fn opener(target: &str) -> (&'static str, Vec<&str>) {
    ("explorer.exe", vec![target])
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn opener(target: &str) -> (&'static str, Vec<&str>) {
    ("xdg-open", vec![target])
}

fn explicit_scheme(raw: &str) -> Option<String> {
    let colon = raw.find(':')?;
    let candidate = raw.get(..colon)?;
    let mut chars = candidate.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
    .then(|| candidate.to_ascii_lowercase())
}

fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::env::current_dir().map(|cwd| cwd.join(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_safe_external_schemes() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("README.md");
        assert!(matches!(
            resolve("https://example.com/a", &source, root.path())?,
            LinkTarget::ExternalUrl(_)
        ));
        assert!(matches!(
            resolve("mailto:team@example.com", &source, root.path())?,
            LinkTarget::ExternalUrl(_)
        ));
        assert_eq!(
            resolve("javascript:alert(1)", &source, root.path()),
            Err(LinkError::UnsupportedScheme("javascript".to_string()))
        );
        assert_eq!(
            resolve("https://example.com/\u{1b}]8;;bad", &source, root.path()),
            Err(LinkError::ControlCharacter)
        );
        Ok(())
    }

    #[test]
    fn resolves_files_and_marks_workspace_escapes() -> Result<(), Box<dyn std::error::Error>> {
        let parent = tempfile::tempdir()?;
        let root = parent.path().join("workspace");
        std::fs::create_dir_all(root.join("docs"))?;
        let source = root.join("README.md");
        std::fs::write(root.join("docs/guide.md"), "guide")?;

        let inside = resolve("docs/guide.md#start", &source, &root)?;
        let LinkTarget::WorkspaceFile { path, uri } = inside else {
            return Err("expected a workspace file".into());
        };
        assert_eq!(path, std::fs::canonicalize(root.join("docs/guide.md"))?);
        assert!(uri.ends_with("docs/guide.md#start"));

        assert!(matches!(
            resolve("../outside.md", &source, &root)?,
            LinkTarget::OutsideWorkspaceFile(_)
        ));
        assert_eq!(
            resolve("/etc/passwd", &source, &root),
            Err(LinkError::AbsoluteFile)
        );
        Ok(())
    }

    #[test]
    fn a_server_target_is_a_web_url_or_a_file_uri_with_its_boundary_explicit()
    -> Result<(), Box<dyn std::error::Error>> {
        let parent = tempfile::tempdir()?;
        let root = parent.path().join("workspace");
        std::fs::create_dir_all(root.join("src"))?;
        std::fs::write(root.join("src/lib.rs"), "")?;
        let file = Url::from_file_path(root.join("src/lib.rs")).map_err(|()| "not absolute")?;

        let (inside, position) =
            resolve_absolute(&format!("{file}#L12,5"), &root, canonical_nearest)?;
        let LinkTarget::WorkspaceFile { path, .. } = inside else {
            return Err("expected a workspace file".into());
        };
        assert_eq!(path, std::fs::canonicalize(root.join("src/lib.rs"))?);
        assert_eq!(position, Some(karet_core::LineCol::new(11, 4)));

        let outside =
            Url::from_file_path(parent.path().join("elsewhere.rs")).map_err(|()| "not absolute")?;
        assert!(matches!(
            resolve_absolute(outside.as_str(), &root, canonical_nearest)?,
            (LinkTarget::OutsideWorkspaceFile(_), None)
        ));
        assert!(matches!(
            resolve_absolute("https://example.com/a", &root, canonical_nearest)?,
            (LinkTarget::ExternalUrl(_), None)
        ));
        assert_eq!(
            resolve_absolute("javascript:alert(1)", &root, canonical_nearest),
            Err(LinkError::UnsupportedScheme("javascript".to_string()))
        );
        assert_eq!(
            resolve_absolute("src/lib.rs", &root, canonical_nearest),
            Err(LinkError::Invalid),
            "a server's target is absolute"
        );
        assert_eq!(
            resolve_absolute("file:///w/\u{7}x", &root, canonical_nearest),
            Err(LinkError::ControlCharacter)
        );
        Ok(())
    }

    #[test]
    fn a_fragment_names_a_one_based_line_and_column_or_nothing() {
        let at = |line, col| Some(karet_core::LineCol::new(line, col));
        assert_eq!(fragment_position("L12"), at(11, 0));
        assert_eq!(fragment_position("12,3"), at(11, 2));
        assert_eq!(fragment_position("L1,1"), at(0, 0));
        assert_eq!(fragment_position("L0"), None, "lines count from one");
        assert_eq!(fragment_position("section-2"), None);
        assert_eq!(fragment_position("L3,x"), None);
        assert_eq!(fragment_position(""), None);
    }

    #[test]
    fn only_constructed_schemes_survive_the_osc8_guard() {
        assert_eq!(
            safe_external("https://example.com/a"),
            Some("https://example.com/a")
        );
        assert_eq!(safe_external("file:///tmp/x.md"), Some("file:///tmp/x.md"));
        assert_eq!(
            safe_external("mailto:a@example.com"),
            Some("mailto:a@example.com")
        );
        assert_eq!(safe_external("javascript:alert(1)"), None);
        assert_eq!(safe_external("data:text/html,x"), None);
        assert_eq!(safe_external("example.com/a"), None, "no scheme");
        assert_eq!(
            safe_external("https://example.com/\u{1b}]8;;bad"),
            None,
            "a control character could close the escape early"
        );
    }

    #[test]
    fn platform_opener_passes_the_target_as_one_argument() {
        let target = "https://example.com/a?x=$(touch nope)&y=two words";
        let (_, args) = opener(target);
        assert_eq!(args, vec![target]);
    }
}
