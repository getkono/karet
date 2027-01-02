; The tie order for YAML, placed above the upstream query. Where two captures tie on a
; node, the more dotted name wins, then the one named first. Upstream names `@string`
; before the `@property` it gives a mapping key, so every key would be a string.
;
; This pattern repeats one of upstream's; what matters is that it names `@property` first.

(block_mapping_pair
  key: (flow_node (plain_scalar (string_scalar) @property)))

