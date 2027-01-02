; The tie order for Python, placed above the upstream query. Where two captures tie on a
; node, the more dotted name wins, then the one named first; only a catch-all `@variable`
; yields to either.
;
; A name's position says more than how it is spelled, so a class's own name, an annotation
; and a call come before the naming conventions. Upstream names `@constructor` before
; `@constant`, which would make an all-capitals name a type; its `@constant` has no digits.

(class_definition name: (identifier) @type)
(call function: (identifier) @function)

((identifier) @constant
 (#match? @constant "^[A-Z][A-Z\\d_]+$"))

((identifier) @constructor
 (#match? @constructor "^[A-Z]"))
