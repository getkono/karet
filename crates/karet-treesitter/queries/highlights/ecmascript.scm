; The tie order for the JavaScript family, placed above the upstream queries. Where two
; captures tie on a node, the more dotted name wins, then the one named first; only
; a catch-all `@variable` yields to either. JavaScript's query names `@constructor` before
; `@constant`, so an all-capitals name would otherwise be a type.
;
; These patterns repeat upstream's; what matters is the order they name the captures in.
; A function's position says more than how a name is spelled, so it comes first, and an
; all-capitals name is a constant before it is a type.

(call_expression function: (identifier) @function)

((identifier) @constant
 (#match? @constant "^[A-Z_][A-Z\\d_]+$"))

((identifier) @constructor
 (#match? @constructor "^[A-Z]"))
