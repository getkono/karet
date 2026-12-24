//! How far "one level deeper" goes, read from the file before the setting.
//!
//! An indent query says *that* a new line sits one level inside the line its
//! enclosing node starts on; this module says *how deep* that is. A file
//! indented with tabs, or two spaces, keeps its own style even when the
//! configured unit differs: the body lines the node already has decide first,
//! then the file's prevailing indentation step, and only then the setting.

use std::collections::BTreeMap;
use std::collections::HashMap;

use karet_core::BytePos;
use karet_treesitter::LanguageId;
use karet_treesitter::LayeredTree;
use karet_treesitter::Query;
use karet_treesitter::SyntaxTree;

/// The longest indentation step, in spaces, counted as a nesting level rather
/// than a continuation aligned under something on the line above.
const MAX_SPACE_STEP: usize = 8;

/// The leading blanks (spaces and tabs) of `line`.
fn leading(line: &str) -> &str {
    let end = line
        .find(|c: char| c != ' ' && c != '\t')
        .unwrap_or(line.len());
    &line[..end]
}

/// The indentation the start of `text`'s line beginning at `line_start` has.
pub(crate) fn line_indent(text: &str, line_start: usize) -> Option<&str> {
    let line = text.get(line_start..)?;
    Some(leading(line.split('\n').next().unwrap_or(line)))
}

/// Whether the character at `at` is string or comment content rather than code:
/// it sits inside a comment, or inside a string that opened before it. A line
/// that opens a string (a Python docstring) is code; one that continues it is not.
pub(crate) fn in_literal(tree: &SyntaxTree, at: BytePos) -> bool {
    tree.named_ancestors_at(at).iter().any(|node| {
        node.kind.contains("comment") || (node.kind.contains("string") && node.span.start < at)
    })
}

/// The indentation one level inside the node that starts on the line at
/// `line_start`, for a break at byte `caret`.
///
/// The shallowest indentation, deeper than the anchor line's, among the
/// non-blank lines from the one after the anchor through the caret's: the body
/// the node already has. A line is skipped when `literal` holds for the byte its
/// first non-blank character sits at, so the inside of a multi-line string or
/// comment never counts as body. With none, the anchor line's indentation plus
/// the file's own step ([`file_unit`], which skips the same lines), or plus
/// `unit` when the file shows none.
pub(crate) fn deeper(
    text: &str,
    line_start: usize,
    caret: usize,
    unit: &str,
    literal: impl Fn(usize) -> bool,
) -> Option<String> {
    let base = line_indent(text, line_start)?;
    let mut offset = line_start;
    let mut body: Option<&str> = None;
    for (row, line) in text.get(line_start..)?.split('\n').enumerate() {
        if row > 0 && offset > caret {
            break;
        }
        let ws = leading(line);
        let solid = ws.len() < line.trim_end_matches('\r').len();
        if row > 0
            && solid
            && ws.len() > base.len()
            && ws.starts_with(base)
            && !literal(offset + ws.len())
        {
            body = Some(body.map_or(ws, |b| if ws.len() < b.len() { ws } else { b }));
        }
        offset += line.len() + 1;
    }
    if let Some(body) = body {
        return Some(body.to_owned());
    }
    Some(format!(
        "{base}{}",
        file_unit(text, &literal).unwrap_or(unit)
    ))
}

/// The file's prevailing indentation step: the commonest way a non-blank line
/// goes deeper than the one before it — one tab, or one to [`MAX_SPACE_STEP`]
/// spaces (the narrower step on a tie). `None` when no line steps in.
///
/// A line is skipped, as a blank one is, when `literal` holds for the byte its
/// first non-blank character sits at: the ` * ` under a `/**` sits one space in
/// from it, so a file full of doc comments would otherwise step by one.
pub(crate) fn file_unit(text: &str, literal: impl Fn(usize) -> bool) -> Option<&'static str> {
    const SPACES: &str = "        ";
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut prev: Option<&str> = None;
    let mut offset = 0;
    for raw in text.split('\n') {
        let start = offset;
        offset += raw.len() + 1;
        let line = raw.trim_end_matches('\r');
        let ws = leading(line);
        if ws.len() == line.len() || literal(start + ws.len()) {
            continue;
        }
        if let Some(step) = prev.and_then(|p| ws.strip_prefix(p))
            && (step == "\t"
                || (!step.is_empty()
                    && step.len() <= MAX_SPACE_STEP
                    && step.bytes().all(|b| b == b' ')))
        {
            *counts.entry(step).or_default() += 1;
        }
        prev = Some(ws);
    }
    let (step, _) = counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.len().cmp(&a.0.len())))?;
    if step == "\t" {
        Some("\t")
    } else {
        SPACES.get(..step.len())
    }
}

/// How much of a text [`detect_indent_unit`] reads: enough to settle the step of
/// any real source file without a huge one holding up its open.
const DETECT_MAX_BYTES: usize = 1024 * 1024;

/// The indentation one nesting level of `text` is written with: a tab, or one to
/// eight spaces. `None` when no line steps in from the one before it, so there is
/// nothing to go by.
///
/// The commonest step wins, the narrower one on a tie. Needs no grammar: block
/// comments and triple-quoted strings are recognised by their delimiters and
/// skipped, so neither the ` * ` of a doc comment nor a script embedded in a
/// TOML string counts. Only the first mebibyte is read.
#[must_use]
pub fn detect_indent_unit(text: &str) -> Option<&'static str> {
    let text = &text[..text.floor_char_boundary(DETECT_MAX_BYTES)];
    let spans = literal_spans(text);
    file_unit(text, |at| {
        spans
            .partition_point(|&(start, _)| start < at)
            .checked_sub(1)
            .and_then(|index| spans.get(index))
            .is_some_and(|&(_, end)| at < end)
    })
}

/// The byte ranges of `text`'s block comments that open a line and of its
/// triple-quoted strings, in order. A `/*` further along a line is more often a
/// glob than a comment, so it opens nothing; neither does a delimiter that is
/// never closed.
fn literal_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open: Option<(usize, &str)> = None;
    let mut offset = 0;
    for line in text.split('\n') {
        let mut at = 0;
        while let Some(rest) = line.get(at..) {
            if let Some((start, closer)) = open {
                let Some(found) = rest.find(closer) else {
                    break;
                };
                at += found + closer.len();
                spans.push((start, offset + at));
                open = None;
                continue;
            }
            let indent = leading(line).len();
            if at == 0 && line[indent..].starts_with("/*") {
                open = Some((offset + indent, "*/"));
                at = indent + 2;
                continue;
            }
            let quote = ["\"\"\"", "'''"]
                .into_iter()
                .filter_map(|quote| rest.find(quote).map(|found| (found, quote)))
                .min();
            let Some((found, quote)) = quote else {
                break;
            };
            open = Some((offset + at + found, quote));
            at += found + quote.len();
        }
        offset += line.len() + 1;
    }
    spans
}

/// Computes the indentation a new line takes from the grammars' indent queries
/// (see [`karet_treesitter::indents_query`]), across every layer of a
/// [`LayeredTree`] — a Rust block inside a markdown code fence indents as Rust.
///
/// Holds the compiled queries for one tree's languages; build it once per parse
/// and ask it about as many line breaks as that parse serves.
pub struct Indenter {
    queries: HashMap<LanguageId, Query>,
}

impl Indenter {
    /// Compile the indent query of every language in `tree` that has one.
    #[must_use]
    pub fn for_tree(tree: &LayeredTree) -> Self {
        let mut queries = HashMap::new();
        for layer in tree.layers() {
            let lang = layer.language();
            if queries.contains_key(&lang) {
                continue;
            }
            let compiled = karet_treesitter::indents_query(lang)
                .and_then(|source| Query::compile(lang, source).ok());
            if let Some(query) = compiled {
                queries.insert(lang, query);
            }
        }
        Self { queries }
    }

    /// The leading whitespace for the line a break over `before..after` (an
    /// empty range for a bare caret) opens.
    ///
    /// `text` is the source `tree` was parsed from, before the break. The
    /// innermost layer at `before` whose language has an indent query and finds
    /// an enclosing node decides. `None` when none does, so the caller keeps the
    /// copy-the-current-line fallback.
    ///
    /// One level inside the enclosing node follows the file, not the setting:
    /// the node's existing body lines (the shallowest from the line after it
    /// opens through the caret's), else the opening line plus the file's own
    /// commonest indentation step. `unit`, the configured level, applies only
    /// where the file shows no step at all.
    #[must_use]
    pub fn newline_indent(
        &self,
        tree: &LayeredTree,
        text: &str,
        (before, after): (BytePos, BytePos),
        unit: &str,
    ) -> Option<String> {
        let (layer, anchor) = tree.layers_at(before).into_iter().find_map(|layer| {
            let query = self.queries.get(&layer.language())?;
            Some((layer, layer.newline_indent(query, text, before, after)?))
        })?;
        if anchor.deeper {
            let literal = |at: usize| in_literal(layer, BytePos(at));
            deeper(text, anchor.line_start.0, before.0, unit, literal)
        } else {
            line_indent(text, anchor.line_start.0).map(str::to_owned)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_unit_is_the_commonest_inward_step() {
        assert_eq!(file_unit("a\n\tb\n\t\tc\n", code), Some("\t"));
        assert_eq!(
            file_unit("a:\n  b:\n    c: 1\nd:\n  e: 2\n", code),
            Some("  ")
        );
        assert_eq!(file_unit("f {\n    g {\n        h\n", code), Some("    "));
        // Blank lines neither step nor break the chain.
        assert_eq!(file_unit("a\n\n   \n  b\n", code), Some("  "));
        // A tie goes to the narrower step; outdents and wide alignment count for nothing.
        assert_eq!(file_unit("a\n    b\nc\n  d\n", code), Some("  "));
        assert_eq!(file_unit("call(a,\n                 b)\n", code), None);
        assert_eq!(file_unit("flat\nlines\n", code), None);
        assert_eq!(file_unit("", code), None);
        // CRLF line ends are not indentation.
        assert_eq!(file_unit("a\r\n  b\r\n", code), Some("  "));
    }

    #[test]
    fn file_unit_skips_lines_that_start_inside_a_literal() {
        // Two doc comments, each a one-space ` * ` step, against two four-space
        // code steps: counting the comments would make the one-space step win.
        let text = "/**\n * a\n */\nf {\n    /**\n     * b\n     */\n    g {\n        h\n";
        let comment = |at: usize| {
            text.get(at..)
                .is_some_and(|rest| rest.starts_with("/*") || rest.starts_with('*'))
        };
        assert_eq!(file_unit(text, code), Some(" "));
        // A skipped line neither steps nor breaks the chain, as a blank one.
        assert_eq!(file_unit(text, comment), Some("    "));
        // A file whose only steps are inside comments shows no step at all.
        let text = "/**\n * a\n */\nf\n";
        assert_eq!(file_unit(text, |at| at < 12), None);
    }

    #[test]
    fn detect_indent_unit_reads_the_files_own_step() {
        assert_eq!(
            detect_indent_unit("a = [\n    1,\n    2,\n]\n"),
            Some("    ")
        );
        assert_eq!(detect_indent_unit("all:\n\tcc x.c\n"), Some("\t"));
        assert_eq!(detect_indent_unit("{\n \"a\": 1\n}\n"), Some(" "));
        assert_eq!(detect_indent_unit("[package]\nname = 1\n"), None);
        assert_eq!(detect_indent_unit(""), None);
    }

    #[test]
    fn detect_indent_unit_skips_comments_and_triple_quoted_strings() {
        // Three one-space doc-comment steps against one four-space code step.
        let docs = "/**\n * a\n */\n/**\n * b\n */\n/**\n * c\n */\nf {\n    g\n}\n";
        assert_eq!(detect_indent_unit(docs), Some("    "));
        for quote in ["\"\"\"", "'''"] {
            let script =
                format!("run = {quote}\nif x\n  y\nif x\n  y\n{quote}\na = [\n    1,\n]\n");
            assert_eq!(detect_indent_unit(&script), Some("    "), "{quote}");
        }
        // A string closed on its own line hides nothing after it.
        assert_eq!(detect_indent_unit("a = '''x'''\nb\n  c\n"), Some("  "));
    }

    #[test]
    fn detect_indent_unit_does_not_take_a_glob_or_a_stray_quote_for_a_literal() {
        let globs = "members = [\"crates/*\"]\nx = [\n    1,\n]\ny = \"*/\"\n";
        assert_eq!(detect_indent_unit(globs), Some("    "));
        assert_eq!(detect_indent_unit("# '''\na\n  b\n"), Some("  "));
    }

    #[test]
    fn detect_indent_unit_stops_at_its_bound_on_a_character_boundary() {
        // The bound falls inside the two-byte character, and the only step
        // comes after it.
        let text = format!("{}\u{e9}\na\n  b\n", "x".repeat(DETECT_MAX_BYTES - 1));
        assert_eq!(detect_indent_unit(&text), None);
    }

    /// No byte is inside a string or comment.
    fn code(_: usize) -> bool {
        false
    }

    #[test]
    fn deeper_prefers_the_nodes_existing_body() {
        // Tab-indented Go body, with a four-space setting.
        assert_eq!(
            deeper("func f() {\n\tx()", 0, 15, "    ", code).as_deref(),
            Some("\t")
        );
        // The shallowest body line, not a continuation aligned deeper.
        let text = "fn f() {\n    g(a,\n      b);";
        assert_eq!(
            deeper(text, 0, text.len(), "  ", code).as_deref(),
            Some("    ")
        );
        // Lines after the caret do not count.
        let text = "a {\n  b\n}\nif x {\n\t\ty\n}";
        assert_eq!(deeper(text, 10, 16, "    ", code).as_deref(), Some("  "));
    }

    #[test]
    fn deeper_skips_lines_that_start_inside_a_literal() {
        // The shallower line starts inside a string, so the code line decides.
        let text = "def f():\n    x = \"\"\"\n  s\n  \"\"\"\n    y";
        let inside = |at: usize| (21..30).contains(&at);
        assert_eq!(
            deeper(text, 0, text.len(), "\t", inside).as_deref(),
            Some("    ")
        );
        // A shallower comment line does not set the body either.
        assert_eq!(
            deeper("f {\n   // c\n  g", 0, 18, "\t", |at| at == 7).as_deref(),
            Some("  ")
        );
    }

    #[test]
    fn deeper_without_a_body_steps_by_the_files_unit_then_the_setting() {
        let text = "def g():\n  pass\n\ndef f():";
        assert_eq!(
            deeper(text, 17, text.len(), "    ", code).as_deref(),
            Some("  ")
        );
        assert_eq!(
            deeper("  if x {", 0, 8, "\t", code).as_deref(),
            Some("  \t")
        );
        assert_eq!(deeper("x", 9, 9, "\t", code), None);
    }
}
