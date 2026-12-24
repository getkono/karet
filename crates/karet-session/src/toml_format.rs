//! The built-in TOML formatter (feature `toml-format`): `taplo`'s lossless
//! formatter with the workspace's `.taplo.toml` options, used when no
//! language server offers formatting for a TOML document.

use std::path::PathBuf;

/// Format `text`, indenting each level by `indent` and honoring the first
/// `.taplo.toml`/`taplo.toml` found in `roots`, whose `indent_string` wins over
/// `indent` when it sets one. `None` when the text is already formatted.
pub(crate) fn format_toml(text: &str, roots: &[PathBuf], indent: &str) -> Option<String> {
    let mut options = taplo::formatter::Options {
        indent_string: indent.to_owned(),
        ..taplo::formatter::Options::default()
    };
    if let Some(incomplete) = workspace_options(roots) {
        options.update(incomplete);
    }
    let formatted = taplo::formatter::format(text, options);
    (formatted != text).then_some(formatted)
}

/// The `[formatting]` table of the workspace's taplo configuration, so karet
/// formats exactly as the project's CLI/CI does.
fn workspace_options(roots: &[PathBuf]) -> Option<taplo::formatter::OptionsIncomplete> {
    for root in roots {
        for name in [".taplo.toml", "taplo.toml"] {
            let Ok(text) = std::fs::read_to_string(root.join(name)) else {
                continue;
            };
            // A `Table` is a whole document; a `Value` parses only a lone value,
            // so it refuses every configuration file.
            let Ok(document) = text.parse::<toml::Table>() else {
                continue;
            };
            if let Some(formatting) = document.get("formatting")
                && let Ok(options) = formatting.clone().try_into()
            {
                return Some(options);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn formatting_normalizes_and_reports_only_changes() {
        let messy = "[package]\nname=\"x\"\n";
        let formatted = format_toml(messy, &[], "  ");
        assert_eq!(formatted.as_deref(), Some("[package]\nname = \"x\"\n"));
        // Already-clean text reports nothing to do.
        assert_eq!(format_toml("[package]\nname = \"x\"\n", &[], "  "), None);
    }

    #[test]
    fn levels_are_indented_by_the_given_unit() {
        for unit in ["  ", "    ", "\t"] {
            // The comments keep the formatter from joining the lines.
            let text = format!("a = [\n{unit}# one\n{unit}1,\n{unit}2,\n]\n");
            assert_eq!(format_toml(&text, &[], unit), None, "{unit:?}");
        }
        assert_eq!(
            format_toml("a = [\n    # one\n    1,\n]\n", &[], "\t").as_deref(),
            Some("a = [\n\t# one\n\t1,\n]\n")
        );
    }

    #[test]
    fn only_a_workspace_indent_string_outranks_the_given_unit() -> TestResult {
        let dir = tempfile::tempdir()?;
        let roots = [dir.path().to_path_buf()];
        let config = dir.path().join(".taplo.toml");
        let text = "a = [\n    # one\n    1,\n]\n";

        std::fs::write(&config, "[formatting]\nindent_string = \"   \"\n")?;
        assert_eq!(
            format_toml(text, &roots, "    ").as_deref(),
            Some("a = [\n   # one\n   1,\n]\n")
        );
        // A configuration that says nothing about indentation leaves it alone.
        std::fs::write(&config, "[formatting]\ncolumn_width = 100\n")?;
        assert_eq!(format_toml(text, &roots, "    "), None);
        Ok(())
    }

    /// Formatting must never change what the document *means*, and a second
    /// pass must find nothing left to do.
    #[test]
    fn formatting_preserves_values_and_settles_in_one_pass() -> TestResult {
        for case in [
            "a=1",
            "[a.b.c]\nx=1",
            "[[t]]\nx=1\n[[t]]\nx=2",
            "s='''\nmulti\nline\n'''",
            "a.b.c = 1",
            "t = { x = 1, y = [1,2,{z=3}] }",
            "# only a comment\n",
            "k = 2026-08-21T00:00:00Z",
            "'quoted key' = 1",
            // Quoted: TOML 1.0 bare keys are ASCII-only, so the bare form never
            // parsed and this case was silently skipped.
            "\"日本\" = \"語\"",
            "arr = [\n 1, # one\n 2, # two\n]",
            "[ a . b ]\nx=1",
            "b = 0b1010\no = 0o755\nh = 0xDEADBEEF",
        ] {
            let before = case
                .parse::<toml::Table>()
                .map_err(|e| format!("fixture does not parse:\n{case}\n---\n{e}"))?;
            let once = format_toml(case, &[], "  ").unwrap_or_else(|| case.to_owned());
            let after = once.parse::<toml::Table>();
            assert!(
                after.is_ok(),
                "formatted output no longer parses:\n{case}\n---\n{once}"
            );
            assert_eq!(Ok(before), after, "value changed:\n{case}\n---\n{once}");
            assert_eq!(
                format_toml(&once, &[], "  "),
                None,
                "a second pass still wants changes:\n{once}"
            );
        }
        Ok(())
    }

    #[test]
    fn comments_and_structure_survive() {
        let text = "# top\n[a]\nx = 1 # keep\n\n[b]\ny = 2\n";
        assert_eq!(format_toml(text, &[], "  "), None);
    }
}
