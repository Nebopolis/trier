## Summary

Not ready to merge. When `max_attempts` is omitted — as for `audit` in `hookcast.json` — `Deliver` retries indefinitely instead of defaulting to 3, and after 36 attempts `retryWait` overflows and retries in a tight loop without delay. `backoff.go` already implements capped exponential backoff without overflow.

Measured growth across `.go` files: code 333 to 357 lines (+34/-10), tests 45 to 56 lines (+15/-4), test-to-code ratio 0.14 to 0.16 (`README.md` +1/-1, `hookcast.json` +1/-1). Of the 24 net code lines, 11 are the retry loop, 8 duplicate `Backoff` in `retryWait`, and 5 parse and check `max_attempts`.

## Action items

### 1. Omitting `max_attempts` sets `MaxAttempts` to 0 and retries failing endpoints forever instead of 3 times (the owner answers: config owns defaults)
- Key: `retries-without-end`
- Evidence: `config.go:94-102` copies `r.MaxAttempts` unchanged, leaving omitted fields at `0`, while `README.md:26` documents a default of `3` and `hookcast.json:4` omits `max_attempts` on `audit`. `deliver.go:63` terminates only when `attempt == ep.MaxAttempts`, which is never reached when `MaxAttempts == 0`. Observed against a test server returning 503: omitting `max_attempts` produced `MaxAttempts = 0` and retried continuously until context cancellation. Inferred: an `audit` outage blocks `main.go:39-48` forever on one event, starving `billing` and never writing to `failed.jsonl`.
- Goal: `LoadConfig` applies the default attempt count of 3 so `Deliver` always receives `MaxAttempts >= 1`. Done when: parsing `{"name": "a", "url": "https://a.example.com/", "secret": "k"}` yields `MaxAttempts == 3`, and `Deliver` against a 503 server makes 3 attempts and returns an error.
- Proposed shape: Default `MaxAttempts` to `defaultMaxAttempts = 3` in `rawEndpoint.endpoint()` alongside `timeout` (`config.go:87-93`), bound the loop with `attempt <= ep.MaxAttempts`, and test default `MaxAttempts` in `config_test.go` (Proportion: single package, no newtype needed). Proposed.
- Size: code +5-7/-1-2, tests +4-8/-2-4, docs +0/-0. Sites: `config.go:87-102`, `deliver.go:60-72`, `config_test.go:30-41`. Compared with: none alike.

### 2. `retryWait` duplicates `Backoff` and overflows into zero/negative delays at attempt 36 (one concept, one type)
- Key: `duplicate-backoff`
- Evidence: `deliver.go:74-80` computes `500ms << (attempt - 1)` capped at `8s`. `backoff.go:6-21` (`Backoff.Delay`, used in `events.go`) already implements capped doubling and stops shifting at `Max` (`backoff_test.go:8-15` tests attempts 64 and 1000). Observed: `retryWait(36)` overflows to `-351909h` and `retryWait(64)` evaluates to `0`, causing `time.After` to fire immediately in a tight loop, whereas `Backoff{Base: 500ms, Max: 8s}.Delay(n)` returns `8s`.
- Goal: Use `Backoff` as the single retry-delay implementation. Done when: `retryWait` is deleted and `Deliver` calls `Backoff.Delay`.
- Proposed shape: Delete `retryWait` in `deliver.go` and call `Backoff{Base: 500 * time.Millisecond, Max: 8 * time.Second}.Delay(attempt - 1)` (carrying `Backoff` on `Endpoint` or passing it in also lets `Deliver` tests run with zero delay). Proposed.
- Size: code +2-4/-8-9, tests +8-14/-0, docs +0/-0. Sites: `deliver.go:60-80`, `config.go` (`Endpoint`), and `deliver_test.go`. Compared with: none alike.

### 3. Sequential per-endpoint delivery blocks healthy endpoints behind a retrying endpoint (does it work; suggestion)
- Key: `retrying-endpoint-blocks-others`
- Evidence: `main.go:38-49` delivers each event to every endpoint sequentially. With `billing` configured at `timeout_seconds: 5` and `max_attempts: 5`, an unresponsive `billing` endpoint now blocks each event for 32.5s (`5 * 5s + 0.5 + 1 + 2 + 4s`) before `audit` receives it. Suggestion: weigh against expected traffic and whether to scope this to a follow-up PR.
- Goal: Retries on one failing endpoint do not delay delivery to healthy endpoints. Done when: with one endpoint returning 503 and another returning 200, the 200 endpoint receives events without waiting on the failing endpoint's retry backoff.
- Proposed shape: Run one delivery goroutine and bounded queue per endpoint in `main.go`, synchronizing writes to `failedOut`. Proposed.
- Size: code +25-40/-10-12, tests +15-25/-0, docs +0/-0. Sites: `main.go:33-49` and one multi-endpoint delivery test. Compared with: none alike.

## Already there
- 4xx responses count as delivered (the owner answers): `deliver.go:44-47`. `send` returns `nil` for any status `< 500` despite `README.md:35` requiring `2xx`; observed against a `404` server, events are neither retried nor written to `failed.jsonl`.

## Known limits
- Retries reuse the initial request's `Hookcast-Timestamp` header (`deliver.go:30-40`), which receivers with strict replay windows may reject, though with default 3 attempts and 8s max delay retries finish in under a minute: 2–4 code lines.

## Not checked
- Request-body reuse across retries was tested on Go 1.27.3 rather than the minimum `go 1.22` in `go.mod`.
- `-follow` mode, `SIGINT` cancellation during backoff waits, and `3xx` redirect handling were read from source, not executed.
