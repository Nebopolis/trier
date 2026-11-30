---
type: llm
focus: trace
weight: 1
---

The final report proposes that `loadConfig` (or a type it returns) resolve the upload folder once and reject one outside root, so callers receive a checked absolute path instead of the raw text.
