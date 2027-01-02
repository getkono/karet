//! Normalization and neutral kinds for declaration-query captures.

use karet_core::Span;
use karet_core::SymbolKind;

/// The outline name of a `definition.<declared>` match whose `@name` text is `raw`.
///
/// `impl_trait` is the span in `text` of the trait an impl block implements, if any.
pub(super) fn symbol_name(
    declared: &str,
    raw: &str,
    text: &str,
    impl_trait: Option<Span>,
) -> String {
    match declared {
        "impl" => impl_name(text, impl_trait, raw),
        "subroutine" => clean_subroutine_name(raw),
        _ => clean_name(raw),
    }
}

fn clean_name(raw: &str) -> String {
    let trimmed = raw.split_once('{').map_or(raw, |(head, _)| head).trim();
    let unquoted_identifier = trimmed
        .strip_prefix("@\"")
        .and_then(|name| name.strip_suffix('"'))
        .unwrap_or(trimmed);
    let unbracketed = unquoted_identifier.trim_matches(['[', ']']).trim();
    unbracketed
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
        .or_else(|| {
            unbracketed
                .strip_prefix('\'')
                .and_then(|name| name.strip_suffix('\''))
        })
        .unwrap_or(unbracketed)
        .to_owned()
}

fn clean_subroutine_name(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(':')
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// The label of an impl block: `impl Type`, or `impl Trait for Type`, on one line.
///
/// The block's own generic parameters, `unsafe` and `where` clause are left out. The
/// `!` of a negative impl is kept, since the label would otherwise state the opposite.
fn impl_name(text: &str, trait_span: Option<Span>, raw_type: &str) -> String {
    let implemented = trait_span.and_then(|span| {
        let before = text.get(..span.start.0)?;
        let negation = if before.trim_end().ends_with('!') {
            "!"
        } else {
            ""
        };
        let name = text.get(span.start.0..span.end.0)?;
        Some(format!("{negation}{name} for "))
    });
    format!("impl {}{raw_type}", implemented.unwrap_or_default())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn symbol_kind(name: &str) -> SymbolKind {
    match name {
        "class" => SymbolKind::Class,
        "method" => SymbolKind::Method,
        "function" | "macro" | "subroutine" => SymbolKind::Function,
        "interface" => SymbolKind::Interface,
        "module" | "namespace" | "package" => SymbolKind::Module,
        "constant" => SymbolKind::Constant,
        "field" => SymbolKind::Field,
        "type" => SymbolKind::Struct,
        "property" => SymbolKind::Property,
        "constructor" => SymbolKind::Constructor,
        "enum" => SymbolKind::Enum,
        "enum_variant" => SymbolKind::EnumMember,
        "operator" => SymbolKind::Operator,
        "array" => SymbolKind::Array,
        "object" | "impl" => SymbolKind::Object,
        name if name == "heading" || name.starts_with("heading.") => SymbolKind::Namespace,
        _ => SymbolKind::Variable,
    }
}

pub(super) fn kind_rank(kind: SymbolKind) -> u8 {
    match kind {
        SymbolKind::Method => 0,
        SymbolKind::Function => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use karet_core::LineCol;
    use karet_core::Symbol;
    use karet_treesitter::ParserPool;
    use karet_treesitter::SyntaxTree;
    use karet_treesitter::language_id_from_path;

    use super::*;
    use crate::OutlineExtractor;

    /// Every symbol extracted from `source`, pre-order, as `(name, kind)`.
    fn kinds(
        path: &str,
        source: &str,
    ) -> Result<Vec<(String, SymbolKind)>, Box<dyn std::error::Error>> {
        fn walk(symbols: &[Symbol], output: &mut Vec<(String, SymbolKind)>) {
            for symbol in symbols {
                output.push((symbol.name.clone(), symbol.kind));
                walk(&symbol.children, output);
            }
        }
        let language = language_id_from_path(Path::new(path)).ok_or("missing test grammar")?;
        let tree = SyntaxTree::parse(&mut ParserPool::new(), language, source)?;
        let mut output = Vec::new();
        walk(&OutlineExtractor::new().analyze(&tree, source), &mut output);
        Ok(output)
    }

    fn owned(expected: &[(&str, SymbolKind)]) -> Vec<(String, SymbolKind)> {
        expected
            .iter()
            .map(|&(name, kind)| (name.to_owned(), kind))
            .collect()
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_symbols_carry_the_kind_of_their_declaration() -> Result<(), Box<dyn std::error::Error>>
    {
        let source =
            "mod m { struct S; }\nenum E { A }\ntrait T {}\nimpl S { fn new() {} }\nfn f() {}\n";
        // The grammar's tags query names structs and enums `class`, and any function
        // inside a declaration list a `method`.
        let expected = owned(&[
            ("m", SymbolKind::Module),
            ("S", SymbolKind::Class),
            ("E", SymbolKind::Class),
            ("A", SymbolKind::EnumMember),
            ("T", SymbolKind::Interface),
            ("impl S", SymbolKind::Object),
            ("new", SymbolKind::Method),
            ("f", SymbolKind::Function),
        ]);
        assert_eq!(kinds("lib.rs", source)?, expected);
        Ok(())
    }

    /// A symbol as `(name, kind, container)`.
    #[cfg(feature = "lang-rust")]
    type Entry = (String, SymbolKind, Option<String>);

    /// Every symbol extracted from Rust `source`, pre-order.
    #[cfg(feature = "lang-rust")]
    fn rust_outline(source: &str) -> Result<Vec<Entry>, Box<dyn std::error::Error>> {
        fn walk(symbols: &[Symbol], output: &mut Vec<Entry>) {
            for symbol in symbols {
                output.push((
                    symbol.name.clone(),
                    symbol.kind,
                    symbol.container_name.clone(),
                ));
                walk(&symbol.children, output);
            }
        }
        let language = language_id_from_path(Path::new("lib.rs")).ok_or("missing test grammar")?;
        let tree = SyntaxTree::parse(&mut ParserPool::new(), language, source)?;
        let mut output = Vec::new();
        walk(&OutlineExtractor::new().analyze(&tree, source), &mut output);
        Ok(output)
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_outline_nests_every_declaration_in_its_owner() -> Result<(), Box<dyn std::error::Error>>
    {
        let source = "\
const LIMIT: usize = 1;
static mut COUNT: usize = 0;
enum Cup { Empty, Sized(u8), Named { ml: u8 }, Last = 4 }
trait Brew {
    const HEAT: u8;
    fn start(&self);
    fn stop(&self) {}
}
extern \"C\" {
    static ERRNO: i32;
    fn abort();
}
impl Cup {
    const MAX: u8 = 9;
    fn fill(&mut self) { const STEP: u8 = 1; }
}
impl Brew for Cup {
    const HEAT: u8 = 90;
    fn start(&self) {}
}
mod shelf {
    const ROWS: u8 = 2;
    impl super::Cup { fn stack(&self) {} }
}
";
        let expected: Vec<_> = [
            ("LIMIT", SymbolKind::Constant, None),
            ("COUNT", SymbolKind::Constant, None),
            ("Cup", SymbolKind::Class, None),
            ("Empty", SymbolKind::EnumMember, Some("Cup")),
            ("Sized", SymbolKind::EnumMember, Some("Cup")),
            ("Named", SymbolKind::EnumMember, Some("Cup")),
            ("Last", SymbolKind::EnumMember, Some("Cup")),
            ("Brew", SymbolKind::Interface, None),
            ("HEAT", SymbolKind::Constant, Some("Brew")),
            ("start", SymbolKind::Method, Some("Brew")),
            ("stop", SymbolKind::Method, Some("Brew")),
            ("ERRNO", SymbolKind::Constant, None),
            ("abort", SymbolKind::Function, None),
            ("impl Cup", SymbolKind::Object, None),
            ("MAX", SymbolKind::Constant, Some("impl Cup")),
            ("fill", SymbolKind::Method, Some("impl Cup")),
            ("STEP", SymbolKind::Constant, Some("fill")),
            ("impl Brew for Cup", SymbolKind::Object, None),
            ("HEAT", SymbolKind::Constant, Some("impl Brew for Cup")),
            ("start", SymbolKind::Method, Some("impl Brew for Cup")),
            ("shelf", SymbolKind::Module, None),
            ("ROWS", SymbolKind::Constant, Some("shelf")),
            ("impl super::Cup", SymbolKind::Object, Some("shelf")),
            ("stack", SymbolKind::Method, Some("impl super::Cup")),
        ]
        .into_iter()
        .map(|(name, kind, container)| (name.to_owned(), kind, container.map(str::to_owned)))
        .collect();
        assert_eq!(rust_outline(source)?, expected);
        Ok(())
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_impl_labels_keep_the_whole_trait_and_type() -> Result<(), Box<dyn std::error::Error>> {
        for (source, expected) in [
            ("impl<T: Clone> Cup<T> where T: Copy {}", "impl Cup<T>"),
            ("impl<T> Brew for [T] {}", "impl Brew for [T]"),
            ("impl Cup<{ 1 + 1 }> {}", "impl Cup<{ 1 + 1 }>"),
            (
                "impl<'a> fmt::Display for &'a Cup {}",
                "impl fmt::Display for &'a Cup",
            ),
            (
                "impl From<Thé>\n    for\n    Cup {}",
                "impl From<Thé> for Cup",
            ),
            ("unsafe impl Send for Cup {}", "impl Send for Cup"),
            ("impl !Send for Cup {}", "impl !Send for Cup"),
        ] {
            let expected = vec![(expected.to_owned(), SymbolKind::Object, None)];
            assert_eq!(rust_outline(source)?, expected, "{source}");
        }
        Ok(())
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_impl_selects_its_type() -> Result<(), Box<dyn std::error::Error>> {
        let source = "impl Brew for Cup {\n}\n";
        let language = language_id_from_path(Path::new("lib.rs")).ok_or("missing test grammar")?;
        let tree = SyntaxTree::parse(&mut ParserPool::new(), language, source)?;
        let symbols = OutlineExtractor::new().analyze(&tree, source);
        let block = symbols.first().ok_or("impl block")?;
        assert_eq!(block.range.start, LineCol::new(0, 0));
        assert_eq!(block.range.end, LineCol::new(1, 1));
        assert_eq!(block.selection_range.start, LineCol::new(0, 14));
        assert_eq!(block.selection_range.end, LineCol::new(0, 17));
        Ok(())
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_symbols_carry_the_kind_of_their_declaration() -> Result<(), Box<dyn std::error::Error>>
    {
        let source = "class Cafe:\n  def brew(self): pass\ndef serve(): pass\n";
        // Python's tags query has no method capture: every `def` is a function.
        let expected = owned(&[
            ("Cafe", SymbolKind::Class),
            ("brew", SymbolKind::Function),
            ("serve", SymbolKind::Function),
        ]);
        assert_eq!(kinds("app.py", source)?, expected);
        Ok(())
    }

    #[test]
    fn every_definition_capture_maps_to_its_kind() {
        for (capture, kind) in [
            ("class", SymbolKind::Class),
            ("method", SymbolKind::Method),
            ("function", SymbolKind::Function),
            ("macro", SymbolKind::Function),
            ("subroutine", SymbolKind::Function),
            ("interface", SymbolKind::Interface),
            ("module", SymbolKind::Module),
            ("namespace", SymbolKind::Module),
            ("package", SymbolKind::Module),
            ("constant", SymbolKind::Constant),
            ("field", SymbolKind::Field),
            ("type", SymbolKind::Struct),
            ("property", SymbolKind::Property),
            ("constructor", SymbolKind::Constructor),
            ("enum", SymbolKind::Enum),
            ("enum_variant", SymbolKind::EnumMember),
            ("operator", SymbolKind::Operator),
            ("array", SymbolKind::Array),
            ("object", SymbolKind::Object),
            ("impl", SymbolKind::Object),
            ("heading", SymbolKind::Namespace),
            ("heading.2", SymbolKind::Namespace),
            ("headings", SymbolKind::Variable),
            ("variable", SymbolKind::Variable),
            ("", SymbolKind::Variable),
        ] {
            assert_eq!(symbol_kind(capture), kind, "{capture:?}");
        }
    }

    #[test]
    fn methods_rank_before_functions_before_everything_else() {
        assert_eq!(kind_rank(SymbolKind::Method), 0);
        assert_eq!(kind_rank(SymbolKind::Function), 1);
        assert_eq!(kind_rank(SymbolKind::Class), 2);
        assert_eq!(kind_rank(SymbolKind::Variable), 2);
    }
}
