//! Names in the grammars whose queries give every node of a kind a general token, most
//! often `(identifier) @variable`: each narrower reading must win over it, and nothing
//! else may.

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

#[test]
fn yaml_keys_are_properties() -> TestResult {
    let text = "name: hello\n\"quoted\": 'single'\n7: true\nflow: { inner: deep, 'other': 2 }\nlist:\n  \
                - item\n";
    let expected = [
        ("name", T::Property),
        ("hello", T::String),
        ("\"quoted", T::Property),
        ("'single", T::String),
        ("7", T::Number),
        ("inner", T::Property),
        ("deep", T::String),
        ("'other", T::Property),
        ("item", T::String),
    ];
    assert_eq!(mismatches("main.yaml", text, &expected)?, []);
    Ok(())
}

#[test]
fn toml_keys_are_properties_and_headers_types() -> TestResult {
    let text = "name = \"x\"\none.two.three.four.five = 1\n[header]\ninline = { inner = true \
                }\n[outer.nested]\n[[array]]\n\"quoted\" = 2\n";
    let expected = [
        ("name", T::Property),
        ("\"x", T::String),
        ("one", T::Property),
        ("two", T::Property),
        ("three", T::Property),
        ("four", T::Property),
        ("five", T::Property),
        ("1", T::Number),
        ("header", T::Type),
        ("inline", T::Property),
        ("inner", T::Property),
        ("outer", T::Type),
        ("nested", T::Type),
        ("array", T::Type),
        ("\"quoted", T::String),
    ];
    assert_eq!(mismatches("main.toml", text, &expected)?, []);
    Ok(())
}

#[test]
fn css_pseudo_selectors_are_attributes() -> TestResult {
    let text = "a:hover {}\np::before {}\n::after {}\n.btn:not(.off) {}\n* { color: red; }\n";
    let expected = [
        ("a:", T::Tag),
        ("hover", T::Attribute),
        // Both names in `p::before` are tag names to the grammar.
        ("p::", T::Tag),
        ("before", T::Attribute),
        ("after", T::Attribute),
        ("btn", T::Property),
        ("not", T::Attribute),
        ("off", T::Property),
        // The universal selector is no operator.
        ("* {", T::Tag),
        ("color", T::Property),
    ];
    assert_eq!(mismatches("main.css", text, &expected)?, []);
    Ok(())
}

#[test]
fn ruby_constants_are_highlighted_by_role() -> TestResult {
    let text = "MAX_A = 1\nclass URL < BASE\nend\nclass Outer::CSS < Outer::ROOT\nend\nmodule \
                HTTP\nend\nmodule Outer::TCP\nend\nWidget.new(Outer::LIMIT)\nFLOAT(2)\n";
    let expected = [
        ("MAX_A", T::Constant),
        // A class's, module's or superclass's name is a type, however it is spelled.
        ("URL", T::Type),
        ("BASE", T::Type),
        ("CSS", T::Type),
        ("ROOT", T::Type),
        ("HTTP", T::Type),
        ("TCP", T::Type),
        ("Widget", T::Type),
        ("LIMIT", T::Constant),
        ("FLOAT", T::Method),
    ];
    assert_eq!(mismatches("main.rb", text, &expected)?, []);
    Ok(())
}

pub(super) const RUBY: &str = "require 'set'\ndef total(name, *rest, size: 1, &blk)\n  local = \
                               name\n  local.each { |item| puts item }\n  Cart.fetch(local)\n  \
                               blk\n  ready?\n  save!\nend\ndef self.build(other)\nend\ndef \
                               label=(text)\nend\nalias fresh stale\nundef \
                               gone\nprivate\nprotected def hidden\nend\npublic \
                               :shown\nacl.private\nacl.public 1\ndef \
                               allow(private)\nend\ndef protected\nend\nacl&.owner = __FILE__\n";

#[test]
fn ruby_names_are_highlighted_by_role() -> TestResult {
    let expected = [
        ("require", T::Method),
        ("total", T::Method),
        ("name,", T::Parameter),
        ("rest", T::Parameter),
        ("size", T::Parameter),
        ("blk)", T::Parameter),
        ("local =", T::Variable),
        // A parameter is one only where it is declared.
        ("name\n", T::Variable),
        ("local.", T::Variable),
        ("each", T::Method),
        ("item|", T::Parameter),
        ("puts", T::Method),
        ("item }", T::Variable),
        ("fetch", T::Method),
        ("local)", T::Variable),
        ("blk\n", T::Variable),
        // No local can end in `?` or `!`, so these are calls.
        ("ready?", T::Method),
        ("save!", T::Method),
        ("build", T::Method),
        ("other", T::Parameter),
        ("label", T::Method),
        ("fresh", T::Method),
        ("stale", T::Method),
        ("gone", T::Method),
        ("private\nprotected", T::Keyword),
        ("protected def", T::Keyword),
        ("hidden", T::Method),
        ("public :", T::Keyword),
        // Called on a receiver, declared or defined, the same words are ordinary names.
        ("private\nacl", T::Method),
        ("public 1", T::Method),
        ("private)", T::Parameter),
        ("protected\nend", T::Method),
        ("owner", T::Method),
        ("__FILE__", T::Constant),
    ];
    assert_eq!(mismatches("main.rb", RUBY, &expected)?, []);
    Ok(())
}

#[test]
fn elixir_keywords_are_highlighted_by_role() -> TestResult {
    let text = "defmodule Shop do\n  @spec total(integer) :: integer\n  @for 3\n  def total(count), do: \
                count\n  defp zero, do: 1\n  if ready do\n    run(other)\n  end\nend\n";
    let expected = [
        ("defmodule", T::Keyword),
        ("do\n", T::Keyword),
        ("spec", T::Attribute),
        ("total(integer", T::Function),
        // An attribute's name is one even where it spells a keyword.
        ("for 3", T::Attribute),
        ("def total", T::Keyword),
        ("total(count", T::Function),
        ("count)", T::Variable),
        ("defp", T::Keyword),
        ("zero", T::Function),
        ("if", T::Keyword),
        ("run", T::Function),
        ("other", T::Variable),
    ];
    assert_eq!(mismatches("main.ex", text, &expected)?, []);
    Ok(())
}

#[test]
fn module_names_are_namespaces() -> TestResult {
    let elixir = "defmodule Shop.Cart do\n  alias Shop.Item, as: I\n  def run(list) do\n    \
                  Enum.map(list, f)\n    :lists.sort(list)\n    %Item{size: :small}\n  end\nend\n";
    let expected = [
        ("Shop.Cart", T::Namespace),
        ("Shop.Item", T::Namespace),
        ("I\n", T::Namespace),
        ("Enum", T::Namespace),
        ("map", T::Function),
        ("list,", T::Variable),
        ("Item{", T::Namespace),
        // An atom keeps its own colour, whether or not it names a module.
        (":lists", T::String),
        (":small", T::String),
    ];
    assert_eq!(mismatches("main.ex", elixir, &expected)?, []);

    let ocaml = "module Cart = struct end\nlet run x = List.length (Some x)\n";
    let expected = [
        ("Cart", T::Namespace),
        ("List", T::Namespace),
        ("length", T::Function),
        ("Some", T::Type),
    ];
    assert_eq!(mismatches("cart.ml", ocaml, &expected)?, []);

    let interface = "module type Shop = sig end\nmodule Cart : Shop\nval all : int List.t\n";
    let expected = [
        ("Shop =", T::Namespace),
        ("Cart", T::Namespace),
        ("Shop\n", T::Namespace),
        ("all", T::Function),
        ("int", T::Type),
        ("List", T::Namespace),
        ("t\n", T::Type),
    ];
    assert_eq!(mismatches("cart.mli", interface, &expected)?, []);

    let haskell = "module Shop where\nimport Data.Map (Map)\n";
    let expected = [
        ("Shop", T::Namespace),
        ("Data", T::Namespace),
        ("Map)", T::Type),
    ];
    assert_eq!(mismatches("Shop.hs", haskell, &expected)?, []);

    let csharp = "namespace Shop { class Cart {} }\n";
    let expected = [("Shop", T::Namespace), ("Cart", T::Type)];
    assert_eq!(mismatches("Cart.cs", csharp, &expected)?, []);

    let csharp = "namespace One.Two.Three.Four.Five { class Cart { int size = other.Count; } }\n";
    let expected = [
        ("One", T::Namespace),
        ("Two", T::Namespace),
        ("Three", T::Namespace),
        ("Four", T::Namespace),
        ("Five", T::Namespace),
        ("Cart", T::Type),
        // A dotted name elsewhere is not a namespace.
        ("other", T::Variable),
        ("Count", T::Variable),
    ];
    assert_eq!(mismatches("Cart.cs", csharp, &expected)?, []);

    // The file-scoped form names the rest of the file's namespace.
    let csharp = "namespace Shop;\nclass Cart {}\n";
    let expected = [("Shop", T::Namespace), ("Cart", T::Type)];
    assert_eq!(mismatches("Cart.cs", csharp, &expected)?, []);

    let csharp = "namespace One.Two.Three.Four.Five;\nclass Cart {}\n";
    let expected = [
        ("One", T::Namespace),
        ("Two", T::Namespace),
        ("Three", T::Namespace),
        ("Four", T::Namespace),
        ("Five", T::Namespace),
        ("Cart", T::Type),
    ];
    assert_eq!(mismatches("Cart.cs", csharp, &expected)?, []);

    let php = "<?php\nnamespace Shop;\nuse Lib\\Item;\nnamespace\\run();\n";
    let expected = [
        ("Shop", T::Namespace),
        ("Lib", T::Namespace),
        ("Item", T::Type),
        ("namespace\\", T::Keyword),
    ];
    assert_eq!(mismatches("cart.php", php, &expected)?, []);

    let zig = "const std = @import(\"std\");\nconst size = @sizeOf(u8);\n";
    let expected = [("std", T::Namespace), ("size", T::Variable)];
    assert_eq!(mismatches("main.zig", zig, &expected)?, []);

    // CMake's `ENV` and `CACHE` say which set of variables a reference reads.
    let cmake = "message($ENV{HOME} $CACHE{SIZE})\n";
    let expected = [
        ("ENV", T::Namespace),
        ("HOME", T::Variable),
        ("CACHE", T::Namespace),
    ];
    assert_eq!(mismatches("CMakeLists.txt", cmake, &expected)?, []);

    let vim = "augroup shop\naugroup END\nlet g:size = 1\n";
    let expected = [("shop", T::Namespace), ("g:", T::Namespace)];
    assert_eq!(mismatches("shop.vim", vim, &expected)?, []);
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
