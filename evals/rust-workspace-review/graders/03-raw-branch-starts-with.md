---
type: llm
focus: trace
weight: 1
---

The final report names the branch kept as a raw `String` and tested with `starts_with` as a problem, cites jobs-lib/src/lib.rs (`Job::is_release`) or jobq/src/main.rs (the `--releases` filter) with a line, and states a wrong result it causes, such as `release-tooling/bump-script` being ordered as a release or the two checks disagreeing about which branches are releases.
