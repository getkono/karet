; karet's additions to the C# highlights query, which follows them. Upstream reads a
; namespace's name only where it is a single identifier in front of a braced body.

(file_scoped_namespace_declaration name: (identifier) @module)

; A dotted name nests to the left, and a query cannot recurse: in a name of more than five
; parts, the leading ones keep the general colour.

(_ "namespace" name: (qualified_name (identifier) @module))
(_ "namespace" name: (qualified_name (qualified_name (identifier) @module)))
(_ "namespace" name: (qualified_name (qualified_name (qualified_name (identifier) @module))))
(_ "namespace"
  name: (qualified_name
    (qualified_name (qualified_name (qualified_name (identifier) @module)))))

