
; karet's additions to the vendored Pkl highlights query. Upstream captures a
; whole method header as the function, so the method's own name keeps the general
; `@variable` colour, and it leaves calls and doc comments undistinguished.

(methodHeader (identifier) @function.method)

(unqualifiedAccessExpr (identifier) @function.call (argumentList))
(qualifiedAccessExpr (identifier) @function.call (argumentList))

(docComment) @comment.documentation
