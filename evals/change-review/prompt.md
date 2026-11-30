---
tags: [trier, go]
max_turns: 40
timeout_seconds: 900
allowed_tools: [Read, Glob, Grep, Skill, Bash]
---

review my branch `add-retry` before I open a PR. it's supposed to retry deliveries that fail with a network error or a 5xx, so a short outage on an endpoint doesn't dump events into the failed file

Input files: go.mod, README.md, hookcast.json, events.jsonl, main.go, config.go, config_test.go, deliver.go, events.go, backoff.go, backoff_test.go
