; The tie order for the JavaScript family, placed above the upstream queries. Where two
; captures tie on a node, the more dotted name wins, then the one named first. JavaScript's
; query opens with the catch-all `(identifier) @variable`, which would otherwise win over
; every narrower reading of an identifier.
;
; These patterns repeat upstream's; what matters is the order they name the captures in.
; A function's position says more than how a name is spelled, so it comes first, and an
; all-capitals name is a constant before it is a type.

(call_expression function: (identifier) @function)

((identifier) @constant
 (#match? @constant "^[A-Z_][A-Z\\d_]+$"))

((identifier) @constructor
 (#match? @constructor "^[A-Z]"))
