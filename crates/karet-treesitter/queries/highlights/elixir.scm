; The tie order for Elixir, placed above the upstream query. Where two captures tie on a
; node, the more dotted name wins, then the one named first; only a catch-all `@variable`
; yields to either. Upstream names `@function` first, for the target of any call, so `def`,
; `if` and the `spec` of `@spec` would all be functions.
;
; These patterns repeat upstream's; what matters is the order they name the captures in.
; An attribute comes before a keyword, so `@for` is an attribute throughout.

(unary_operator
  operator: "@" @attribute
  operand: (call target: (identifier) @attribute))

["do" "end"] @keyword

