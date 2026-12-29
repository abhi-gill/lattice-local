---
# leading comment
zeta: 1   # trailing comment
alpha: two
type: meeting
type2: "meeting"
single: 'it''s quoted'
flow: [b, a,   c]
literal: |
  keep
    indent
folded: >
  folded text
  continues
strip: |-
  no trailing newline
base: &anchor
  k: v
ref: *anchor
trailing: value   
generated:
  by: tool
  nested:
    deep: true
---

body	with	tabs
