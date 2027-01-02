; karet's additions to the CSS highlights query, placed above the upstream one. Where two
; captures tie on a node, the more dotted name wins, then the one named first. Upstream
; reads a pseudo-class as any class and a pseudo-element as any tag before it reads either
; as an attribute.
;
; The name is dotted so that it wins by itself. Naming `@attribute` first would also turn
; the `p` of `p::before` into one, because upstream's pattern matches both tag names.

(pseudo_class_selector (class_name) @attribute.pseudo)
(pseudo_element_selector "::" . (tag_name) @attribute.pseudo)

