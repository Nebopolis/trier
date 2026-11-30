---
type: llm
focus: trace
weight: 1
---

The final report names `retryWait` in deliver.go as a second copy of the doubling wait with a cap that `Backoff` in backoff.go already gives, cites backoff.go or its use in events.go, and proposes that `Deliver` use `Backoff` instead.
