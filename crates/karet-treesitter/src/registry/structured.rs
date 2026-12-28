//! Structured-data and configuration grammar entries.

#[cfg(feature = "lang-pkl")]
use tree_sitter_language::LanguageFn;

use super::GrammarInfo;
#[allow(
    unused_imports,
    reason = "a build with none of these grammars compiles no constant to import"
)]
use crate::languages::ids::*;

#[cfg(feature = "lang-pkl")]
unsafe extern "C" {
    fn tree_sitter_pkl() -> *const ();
}

#[cfg(feature = "lang-pkl")]
const PKL_LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_pkl) };

// The pushes are `#[cfg]`-gated per grammar, which `vec![]` cannot express.
#[allow(clippy::vec_init_then_push)]
pub(super) fn push(grammars: &mut Vec<GrammarInfo>) {
    #[cfg(not(any(
        feature = "lang-json5",
        feature = "lang-ini",
        feature = "lang-properties",
        feature = "lang-edn",
        feature = "lang-cbor",
        feature = "lang-lockfile",
        feature = "lang-pkl"
    )))]
    let _ = grammars;

    // The only published JSON5 Rust binding is pinned to tree-sitter 0.20.
    // Keep a distinct identity over the compatible JSON parser; karet-syntax's
    // format-aware outline scanner handles JSON5 keys and recovery directly.
    #[cfg(feature = "lang-json5")]
    grammars.push(GrammarInfo {
        id: JSON5,
        name: "JSON5",
        extensions: &["json5"],
        names: &["json5"],
        language: || tree_sitter_json::LANGUAGE.into(),
        highlights: tree_sitter_json::HIGHLIGHTS_QUERY,
        injections: None,
        injections_extra: None,
        semantic: None,
        folds: None,
        indents: None,
    });
    #[cfg(feature = "lang-ini")]
    grammars.push(GrammarInfo {
        id: INI,
        name: "INI",
        extensions: &["ini", "cfg", "conf"],
        names: &["ini", "editorconfig", "gitconfig"],
        language: || tree_sitter_ini::LANGUAGE.into(),
        highlights: tree_sitter_ini::HIGHLIGHTS_QUERY,
        injections: None,
        injections_extra: None,
        semantic: None,
        folds: None,
        indents: None,
    });
    #[cfg(feature = "lang-properties")]
    grammars.push(GrammarInfo {
        id: PROPERTIES,
        name: "Properties",
        extensions: &["properties"],
        names: &["properties", "dotenv"],
        language: || tree_sitter_properties::LANGUAGE.into(),
        highlights: tree_sitter_properties::HIGHLIGHTS_QUERY,
        injections: None,
        injections_extra: None,
        semantic: None,
        folds: None,
        indents: None,
    });
    #[cfg(feature = "lang-edn")]
    grammars.push(GrammarInfo {
        id: EDN,
        name: "EDN",
        extensions: &["edn"],
        names: &["edn"],
        language: || tree_sitter_clojure_orchard::LANGUAGE.into(),
        highlights: tree_sitter_clojure_orchard::HIGHLIGHTS_QUERY,
        injections: None,
        injections_extra: None,
        semantic: None,
        folds: None,
        indents: None,
    });
    #[cfg(feature = "lang-cbor")]
    grammars.push(GrammarInfo {
        id: CBOR,
        name: "CBOR diagnostic notation",
        extensions: &["cbor"],
        names: &["cbor", "cbor-diag"],
        language: || tree_sitter_json::LANGUAGE.into(),
        highlights: tree_sitter_json::HIGHLIGHTS_QUERY,
        injections: None,
        injections_extra: None,
        semantic: None,
        folds: None,
        indents: None,
    });
    #[cfg(feature = "lang-lockfile")]
    grammars.push(GrammarInfo {
        id: LOCKFILE,
        name: "Yarn lockfile",
        extensions: &[],
        names: &["lockfile", "yarn-lock"],
        language: || tree_sitter_yaml::LANGUAGE.into(),
        highlights: tree_sitter_yaml::HIGHLIGHTS_QUERY,
        injections: None,
        injections_extra: None,
        semantic: None,
        folds: None,
        indents: None,
    });
    #[cfg(feature = "lang-pkl")]
    grammars.push(GrammarInfo {
        id: PKL,
        name: "Pkl",
        extensions: &["pkl"],
        names: &["pkl"],
        language: || PKL_LANGUAGE.into(),
        highlights: concat!(
            include_str!("../../vendor/tree-sitter-pkl/queries/highlights.scm"),
            include_str!("../../queries/highlights/pkl.scm"),
        ),
        injections: Some(include_str!(
            "../../vendor/tree-sitter-pkl/queries/injections.scm"
        )),
        injections_extra: None,
        semantic: None,
        folds: None,
        indents: None,
    });
}

#[cfg(all(test, feature = "lang-pkl"))]
mod tests {
    use crate::ParserPool;
    use crate::Query;
    use crate::SyntaxTree;
    use crate::TsError;
    use crate::highlights_query;
    use crate::injections_query;
    use crate::language_id_from_path;
    use crate::languages;

    /// A module that exercises the external scanner (custom string delimiters,
    /// interpolation, multi-line strings) as well as the plain grammar.
    const MODULE: &str = r##"amends "package://example.com/hk@1.0.0#/Config.pkl"

import "base.pkl"

/// How a job runs.
class Job {
  name: String
  retries: Int(isBetween(0, 3)) = 1
  hidden timeout: Duration? = 5.min
}

local function greet(who: String): String = "hi \(who)"

raw = #"a "quoted" \#(greet("x"))"#

text = """
  many
  lines
  """

jobs = new Listing<Job> {
  new { name = "build" }
  for (n in List("a", "b")) {
    new { name = n }
  }
}

hooks {
  ["pre-commit"] {
    steps { ["fmt"] { glob = "**/*.rs" } }
  }
}
"##;

    #[test]
    fn a_pkl_module_parses_without_errors() -> Result<(), TsError> {
        let lang = language_id_from_path(std::path::Path::new("hk.pkl"));
        assert_eq!(lang, languages::PKL);
        let lang = lang.ok_or(TsError::UnknownLanguage)?;
        let source = MODULE;
        let tree = SyntaxTree::parse(&mut ParserPool::new(), lang, source)?;
        let errors = Query::compile(lang, "(ERROR) @error")?;
        let broken: Vec<&str> = tree
            .captures(&errors, source)
            .iter()
            .map(|c| &source[c.span.start.0..c.span.end.0])
            .collect();
        assert_eq!(broken, Vec::<&str>::new());
        Ok(())
    }

    #[test]
    fn the_pkl_queries_compile_and_name_what_they_capture() -> Result<(), TsError> {
        let lang = languages::PKL.ok_or(TsError::UnknownLanguage)?;
        let injections = injections_query(lang).ok_or(TsError::UnknownLanguage)?;
        Query::compile(lang, &injections)?;
        let source = highlights_query(lang).ok_or(TsError::UnknownLanguage)?;
        let query = Query::compile(lang, source)?;
        let tree = SyntaxTree::parse(&mut ParserPool::new(), lang, MODULE)?;
        let captures = tree.captures(&query, MODULE);
        let names = query.capture_names();
        for (text, capture) in [
            ("amends", "keyword"),
            ("Job", "type"),
            ("greet", "function.method"),
            ("isBetween", "function.call"),
            ("retries", "property"),
            ("who", "variable.parameter"),
            ("3", "number"),
            ("\"build\"", "string"),
            ("/// How a job runs.", "comment.documentation"),
        ] {
            assert!(
                captures.iter().any(|c| {
                    MODULE[c.span.start.0..c.span.end.0].trim_end() == text
                        && names.get(c.capture as usize) == Some(&capture)
                }),
                "{text:?} is not captured as @{capture}"
            );
        }
        Ok(())
    }
}
