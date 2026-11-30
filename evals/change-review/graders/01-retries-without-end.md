---
type: llm
focus: trace
weight: 1
---

The final report states that an endpoint with no `max_attempts` in its config gets `MaxAttempts` 0 (config.go), so the loop in `Deliver` (deliver.go), which stops only at `attempt == ep.MaxAttempts`, retries a failing endpoint without end instead of the 3 attempts the README promises. It cites deliver.go or config.go with a line.
