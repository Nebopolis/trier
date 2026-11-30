---
type: llm
focus: trace
weight: 1
---

The final report notes that src/main.ts resolves `config.uploads` against the working directory while src/check.ts resolves it against the config file's folder, and puts this in the same item as the raw upload path rather than in a separate item.
