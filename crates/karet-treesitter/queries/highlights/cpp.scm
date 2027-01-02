
; karet's additions to the C++ highlights query, which sits before this one; C's
; follows it. Where two captures tie on a node, the more dotted name wins, then the
; one named first, so C's query, which names `@constant` before `@function`, must come last.
; A catch-all `@variable` yields to any narrower reading wherever it is named.

; Tokens neither upstream query captures.

[(true) (false)] @boolean
(escape_sequence) @string.escape

[
  "alignas" "alignof" "asm" "decltype" "goto" "offsetof" "operator" "register"
  "static_assert" "thread_local"
  "and" "and_eq" "bitand" "bitor" "compl" "not" "not_eq" "or" "or_eq" "xor" "xor_eq"
  "#elifdef" "#elifndef" "defined"
] @keyword

[
  "!" "%" "/" "|" "^" "~" "<=" ">=" "<=>" "<<" ">>" "->*" ".*"
  "*=" "/=" "%=" "&=" "|=" "^=" "<<=" ">>="
] @operator
(conditional_expression ["?" ":"] @operator)

; Namespaces. Upstream reads a capitalized qualifier as a type, and still wins it.

(namespace_identifier) @namespace
(using_declaration "namespace" (identifier) @namespace)

; A function qualified two or three times over: upstream reaches only one `::`, and a
; query cannot recurse, so a deeper name keeps its general colour.

(call_expression
  function: (qualified_identifier
    name: (qualified_identifier name: (identifier) @function)))
(call_expression
  function: (qualified_identifier
    name: (qualified_identifier
      name: (qualified_identifier name: (identifier) @function))))
(function_declarator
  declarator: (qualified_identifier
    name: (qualified_identifier name: (identifier) @function)))
(function_declarator
  declarator: (qualified_identifier
    name: (qualified_identifier
      name: (qualified_identifier name: (identifier) @function))))

; Standard-library names: `std::x`, then `std::a::x`. A query cannot recurse, so a
; name qualified more deeply keeps its general colour.

((qualified_identifier
  scope: (namespace_identifier) @_std
  name: [
    (type_identifier) @type.builtin
    (template_type name: (type_identifier) @type.builtin)
    (template_function name: (identifier) @function.builtin)
    (qualified_identifier
      name: [
        (type_identifier) @type.builtin
        (template_type name: (type_identifier) @type.builtin)
        (template_function name: (identifier) @function.builtin)
      ])
    (qualified_identifier
      scope: (template_type name: (type_identifier) @type.builtin))
  ])
 (#eq? @_std "std"))

((call_expression
  function: (qualified_identifier
    scope: (namespace_identifier) @_std
    name: [
      (identifier) @function.builtin
      (qualified_identifier name: (identifier) @function.builtin)
    ]))
 (#eq? @_std "std"))

