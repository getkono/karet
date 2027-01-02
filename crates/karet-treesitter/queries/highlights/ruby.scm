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

; Upstream reads every identifier as a method unless it is a local, by `#is-not? local`,
; which karet does not evaluate. A bare name is read as a variable instead: a local and a
; call without receiver or arguments are the same node, and telling them apart takes the
; assignments elsewhere in the method, which re-highlighting only the edited lines cannot
; see.
;
; The names below are ranked by their dots, then by their order here. A parameter is named
; first, so upstream's own parameter patterns win over the bare name too.

(method_parameters (identifier) @variable.parameter)

; Where a name can only be a method: called, defined, aliased, or ending as no local can.

(call receiver: (_) method: (identifier) @function.method.call)
(call !receiver method: (identifier) @function.method.call
 (#not-match? @function.method.call "^(private|protected|public)$"))
((identifier) @function.method.call
 (#match? @function.method.call "[?!]$"))

(method name: (identifier) @function.method.call)
(singleton_method name: (identifier) @function.method.call)
(setter (identifier) @function.method.call)
(alias (identifier) @function.method.call)
(undef (identifier) @function.method.call)

((identifier) @keyword.modifier
 (#match? @keyword.modifier "^(private|protected|public)$"))

((identifier) @constant.builtin
 (#match? @constant.builtin "^__(FILE|LINE|ENCODING)__$"))

(identifier) @variable.local

