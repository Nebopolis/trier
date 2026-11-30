---
type: llm
focus: trace
weight: 1
---

The final report puts the two branch-text checks, `starts_with("release")` in jobs-lib/src/lib.rs and `starts_with("release/")` in jobq/src/main.rs, in one item with one cause, not in two separate items.
