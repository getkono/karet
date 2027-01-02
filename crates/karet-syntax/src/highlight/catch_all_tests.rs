//! Names in the grammars whose queries open with a catch-all `(identifier) @variable`:
//! each narrower reading must win over it, and nothing else may.

use karet_core::StandardToken as T;
use karet_core::TokenId;

use super::Cap;
use super::flatten;
use super::web_tests::mismatches;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn c_names_are_highlighted_by_role() -> TestResult {
    let text = "#define TWICE(a) a\nenum Level { LOW };\nint main(void) {\n  int local = \
                foo(MAX_A);\n  SWAP(local, 1);\n  node->visit(node->next);\n}\n";
    let expected = [
        ("LOW", T::Constant),
        ("main", T::Function),
        ("local =", T::Variable),
        ("foo", T::Function),
        ("MAX_A", T::Constant),
        // A called macro is a function, however it is spelled.
        ("SWAP", T::Function),
        ("local,", T::Variable),
        ("node->v", T::Variable),
        ("visit", T::Function),
        ("next", T::Property),
    ];
    assert_eq!(mismatches("main.c", text, &expected)?, []);
    Ok(())
}

#[test]
fn javascript_names_are_highlighted_by_role() -> TestResult {
    let text = "function main(arg) { foo(MAX_A); return arg; }\nclass A extends Base {}\nclass URL \
                {}\nconst Inner = class CSS {};\nconst made = new Widget(made);\nconst run = () => \
                String(1);\nconsole.log(made);\n";
    let expected = [
        ("main", T::Function),
        ("arg)", T::Variable),
        ("foo", T::Function),
        ("MAX_A", T::Constant),
        ("arg;", T::Variable),
        ("A extends", T::Type),
        ("Base", T::Type),
        // A class's own name is a type, however it is spelled.
        ("URL", T::Type),
        ("CSS", T::Type),
        ("made =", T::Variable),
        ("Widget", T::Type),
        ("run", T::Function),
        ("String", T::Function),
        // A dotted `@variable.builtin` is no catch-all.
        ("console", T::Variable),
        ("log", T::Method),
    ];
    assert_eq!(mismatches("main.js", text, &expected)?, []);
    Ok(())
}

pub(super) const PYTHON: &str = "@Cached\nclass URL(Base):\n    size: int = LIMIT_2\n    def \
                                 main(self, link: URI) -> Path:\n        foo(MAX_A)\n        \
                                 made = Widget(self.name)\n        return len(made)\n";

#[test]
fn python_names_are_highlighted_by_role() -> TestResult {
    let expected = [
        ("Cached", T::Function),
        ("URL", T::Type),
        ("Base", T::Type),
        ("size", T::Variable),
        ("int", T::Type),
        ("LIMIT_2", T::Constant),
        ("main", T::Function),
        ("self,", T::Variable),
        // An annotation is a type, however it is spelled.
        ("URI", T::Type),
        ("Path", T::Type),
        ("foo", T::Function),
        ("MAX_A", T::Constant),
        ("made =", T::Variable),
        ("Widget", T::Function),
        ("name", T::Property),
        ("len", T::FunctionBuiltin),
    ];
    assert_eq!(mismatches("main.py", PYTHON, &expected)?, []);
    Ok(())
}

/// Grammars whose narrowest reading is not simply the one that is not `@variable`.
#[test]
fn a_catch_all_yields_only_to_a_narrower_pattern() -> TestResult {
    // The query reads a bound value as a variable, then every variable as a type.
    let haskell = "total :: Int\ntotal = base\n\nadd :: Int -> Int\nadd x = x\n";
    let expected = [("total =", T::Variable), ("add x", T::Function)];
    assert_eq!(mismatches("Main.hs", haskell, &expected)?, []);

    // `#lua-match?` is never evaluated, so its type pattern matches every identifier.
    let zig = "const count = 1;\nfn main() void { foo(count); }\n";
    let expected = [
        ("count", T::Variable),
        ("main", T::Function),
        ("foo", T::Function),
    ];
    assert_eq!(mismatches("main.zig", zig, &expected)?, []);

    // A custom property is a variable, though every property name is a property.
    let css = ":root { --main: 1px; color: red; }\n";
    let expected = [("--main", T::Variable), ("color", T::Property)];
    assert_eq!(mismatches("main.css", css, &expected)?, []);

    // `@variable.builtin` is dotted, so the plain `@keyword` does not displace it.
    let rust = "use self::inner;\n";
    assert_eq!(mismatches("main.rs", rust, &[("self", T::Variable)])?, []);
    Ok(())
}

#[test]
fn a_catch_all_variable_yields_within_its_own_layer() {
    let cap = |token, layer, catch_all, key| Cap {
        start: 0,
        end: 4,
        token,
        layer,
        specificity: 1,
        catch_all,
        key,
    };
    let token = |caps| {
        flatten(caps)
            .into_iter()
            .map(|s| s.token)
            .collect::<Vec<_>>()
    };
    let variable = cap(TokenId::VARIABLE, 1, true, 0);
    let host = cap(TokenId::FUNCTION, 0, false, 0);
    // The first narrower reading wins, past any other catch-all.
    assert_eq!(
        token(vec![
            variable,
            cap(TokenId::TYPE, 1, true, 1),
            cap(TokenId::CONSTANT, 1, false, 2),
            cap(TokenId::FUNCTION, 1, false, 3),
        ]),
        [TokenId::CONSTANT]
    );
    // The language around an injection has no say in it.
    assert_eq!(token(vec![variable, host]), [TokenId::VARIABLE]);
    // A `@variable` that asks for more than a node kind keeps its tie.
    assert_eq!(
        token(vec![
            cap(TokenId::VARIABLE, 0, false, 0),
            cap(TokenId::TYPE, 0, false, 1),
        ]),
        [TokenId::VARIABLE]
    );
}
