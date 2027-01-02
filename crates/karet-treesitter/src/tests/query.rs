//! Compiled queries: which patterns are catch-alls, and which one made a capture.

use crate::*;

#[test]
fn a_catch_all_pattern_asks_only_for_node_kinds() -> Result<(), TsError> {
    let lang = language_id_from_injection_name("c").ok_or(TsError::UnknownLanguage)?;
    let is_catch_all = |pattern: &str| Query::compile(lang, pattern).map(|q| q.is_catch_all(0));
    for pattern in [
        "(identifier) @variable",
        "[(identifier) (field_identifier)] @variable",
        // A comment belongs to the pattern before it, and constrains nothing.
        "(identifier) @variable ; (a \"comment\"\n",
        // A predicate tree-sitter does not evaluate.
        "((identifier) @type (#lua-match? @type \"^%u\"))",
    ] {
        assert!(is_catch_all(pattern)?, "{pattern}");
    }
    for pattern in [
        "((identifier) @constant (#match? @constant \"^[A-Z]\"))",
        "(call_expression function: (identifier) @function)",
        "(call_expression (identifier) @function)",
        "(parameter_list \",\") @punctuation",
        "(call_expression !arguments) @function",
        "\"return\" @keyword",
    ] {
        assert!(!is_catch_all(pattern)?, "{pattern}");
    }
    assert!(!Query::compile(lang, "(identifier) @variable")?.is_catch_all(1));
    Ok(())
}

#[test]
fn a_capture_names_its_pattern() -> Result<(), TsError> {
    let lang = language_id_from_injection_name("c").ok_or(TsError::UnknownLanguage)?;
    let src = "int x = y;";
    let tree = SyntaxTree::parse(&mut ParserPool::new(), lang, src)?;
    let query = Query::compile(
        lang,
        "(identifier) @a\n(init_declarator value: (identifier) @a)",
    )?;
    let range = Span {
        start: BytePos(0),
        end: BytePos(src.len()),
    };
    for captures in [
        tree.captures(&query, src),
        tree.captures_in(&query, src, range),
        tree.matches(&query, src)
            .into_iter()
            .flat_map(|m| {
                assert!(m.captures.iter().all(|c| c.pattern == m.pattern));
                m.captures
            })
            .collect(),
    ] {
        let mut at: Vec<_> = captures
            .iter()
            .map(|c| (c.span.start.0, c.pattern))
            .collect();
        at.sort_unstable();
        assert_eq!(at, [(4, 0), (8, 0), (8, 1)]);
    }
    Ok(())
}
