; The tie order for Ruby, placed above the upstream query. Where two captures tie on a
; node, the more dotted name wins, then the one named first. Upstream names `@constructor`
; before `@constant`, so an all-capitals name would be a type.
;
; A name's position says more than how it is spelled, so a class's or module's own name and
; a superclass are types even in all capitals.

(class name: [(constant) @type (scope_resolution name: (constant) @type)])
(module name: [(constant) @type (scope_resolution name: (constant) @type)])
(superclass [(constant) @type (scope_resolution name: (constant) @type)])

((constant) @constant
 (#match? @constant "^[A-Z\\d_]+$"))

