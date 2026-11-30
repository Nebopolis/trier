---
type: llm
focus: trace
weight: 1
---

The final report states that `send` in deliver.go treats any status below 500, such as 401 or 404, as delivered, so the event is not written to the failed file. It reports this apart from the problems the change introduces, and says the problem was already on main or that the change did not cause it.
