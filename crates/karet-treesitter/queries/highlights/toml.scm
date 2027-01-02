; The tie order for TOML, placed above the upstream query. Where two captures tie on a
; node, the more dotted name wins, then the one named first. Upstream gives every bare key
; `@type`, which is right for a table header, and captures the whole pair rather than its
; key as `@property`.

(pair (bare_key) @property)

; A dotted key nests to the left, and a query cannot recurse: in a key of more than five
; parts, the leading ones keep the general colour.

(pair (dotted_key (bare_key) @property))
(pair (dotted_key (dotted_key (bare_key) @property)))
(pair (dotted_key (dotted_key (dotted_key (bare_key) @property))))
(pair (dotted_key (dotted_key (dotted_key (dotted_key (bare_key) @property)))))

