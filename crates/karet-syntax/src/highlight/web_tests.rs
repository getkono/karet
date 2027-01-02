//! Token kinds asserted on a TypeScript and a TSX sample.

use karet_core::TokenId;

use super::LayeredHighlighter;
use super::tests::token_of;

pub(super) const TS: &str = r#"// note
import { readFile } from "node:fs";
type Shape = { kind: string; area(scale: number): number };
declare function overload<T>(input: T): input is string;
abstract class Store extends Base {
  private readonly size = 42;
  abstract load(): void;
  get total() { return this.size; }
}
function main() { foo(MAX_A); return 1; }
const pick = (shape: Shape) => shape.type ?? other.get(local);
const made = new Widget(/re+/, `t ${inner}`);
function App() { return String(pick); }
enum Level { Low }
import legacy = require("legacy");
declare global { }
declare module "late" { }
type Item<E> = E extends (infer U)[] ? U : never;
function check(raw: unknown): asserts raw { }
class Cell { accessor held = 0; }
const { data, Gauge, RATE } = query;
send({ error, Dial, SPAN });
outer: for (;;) { break outer; }
"#;

pub(super) const TSX: &str = r#"/* note */
const LIMIT = 3;
export function Panel(props: Props) {
  const [open, setOpen] = useState<boolean>(false);
  return <section className="wide" hidden={open}><Row count={LIMIT} /></section>;
}
const { data, Gauge, RATE } = query;
send({ error, Dial, SPAN });
outer: for (;;) { break outer; }
"#;

/// Highlight `text` as the file `path` and list every needle whose token is not the
/// expected one, as (needle, found, expected).
#[allow(clippy::type_complexity, reason = "a test-only failure listing")]
pub(super) fn mismatches<'a>(
    path: &str,
    text: &str,
    expected: &[(&'a str, karet_core::StandardToken)],
) -> Result<Vec<(&'a str, Option<TokenId>, TokenId)>, Box<dyn std::error::Error>> {
    let lang = karet_treesitter::language_id_from_path(std::path::Path::new(path))
        .ok_or("the grammar is not compiled in")?;
    let tree = karet_treesitter::LayeredParser::new().parse(lang, text)?;
    let highlights = LayeredHighlighter::new().highlight(&tree, text);
    Ok(expected
        .iter()
        .map(|(needle, token)| (*needle, token_of(&highlights, text, needle), token.id()))
        .filter(|(_, found, token)| *found != Some(*token))
        .collect())
}

/// TypeScript's own query holds only what it adds to JavaScript's, so this fails for
/// most of the table unless the JavaScript query is layered under it.
#[test]
fn a_typescript_file_is_highlighted_by_role() -> Result<(), Box<dyn std::error::Error>> {
    use karet_core::StandardToken as T;

    let expected = [
        // What TypeScript shares with JavaScript.
        ("// note", T::Comment),
        ("import", T::Keyword),
        ("from", T::Keyword),
        ("\"node:fs", T::String),
        ("function main", T::Keyword),
        ("main()", T::Function),
        ("foo(", T::Function),
        ("MAX_A", T::Constant),
        ("return 1", T::Keyword),
        ("1; }", T::Number),
        ("42", T::Number),
        ("pick =", T::Function),
        ("=> shape", T::Operator),
        ("shape.type", T::Variable),
        ("type ??", T::Property),
        ("get(local", T::Method),
        ("local)", T::Variable),
        ("new ", T::Keyword),
        ("Widget", T::Type),
        ("`t ", T::String),
        ("inner}", T::Variable),
        ("total()", T::Method),
        // A capitalized name in a function's position is still a function.
        ("App()", T::Function),
        ("String(pick", T::Function),
        // What TypeScript adds.
        ("type Shape", T::Keyword),
        ("Shape =", T::Type),
        ("string;", T::TypeBuiltin),
        ("void", T::TypeBuiltin),
        ("scale", T::Parameter),
        ("abstract", T::Keyword),
        ("readonly", T::Keyword),
        ("enum", T::Keyword),
        // What neither upstream query captures.
        ("is string", T::Keyword),
        ("require", T::Keyword),
        ("global", T::Keyword),
        ("module", T::Keyword),
        ("infer", T::Keyword),
        ("asserts", T::Keyword),
        ("accessor", T::Keyword),
        ("overload", T::Function),
        ("<T>", T::Punctuation),
        ("area(", T::Method),
        ("load()", T::Method),
        // Object shorthand, in a pattern and in a literal, reads as the bare name does.
        ("data,", T::Variable),
        ("Gauge", T::Type),
        ("RATE", T::Constant),
        ("error,", T::Variable),
        ("Dial", T::Type),
        ("SPAN", T::Constant),
        ("outer:", T::Label),
        ("outer;", T::Label),
    ];
    assert_eq!(mismatches("main.ts", TS, &expected)?, []);
    Ok(())
}

#[test]
fn a_tsx_file_is_highlighted_by_role() -> Result<(), Box<dyn std::error::Error>> {
    use karet_core::StandardToken as T;

    let expected = [
        ("/* note", T::Comment),
        ("LIMIT =", T::Constant),
        ("3;", T::Number),
        ("export", T::Keyword),
        ("Panel", T::Function),
        ("props", T::Parameter),
        ("Props", T::Type),
        ("open,", T::Variable),
        ("useState", T::Function),
        ("boolean", T::TypeBuiltin),
        ("<section", T::Punctuation),
        ("section className", T::Tag),
        ("className", T::Attribute),
        ("\"wide", T::String),
        ("hidden", T::Attribute),
        ("Row", T::Type),
        ("LIMIT}", T::Constant),
        ("/>", T::Punctuation),
        ("section>;", T::Tag),
        // The TSX query is assembled separately, so it needs its own shorthand and labels.
        ("data,", T::Variable),
        ("Gauge", T::Type),
        ("RATE", T::Constant),
        ("error,", T::Variable),
        ("Dial", T::Type),
        ("SPAN", T::Constant),
        ("outer:", T::Label),
        ("outer;", T::Label),
    ];
    assert_eq!(mismatches("panel.tsx", TSX, &expected)?, []);
    Ok(())
}
