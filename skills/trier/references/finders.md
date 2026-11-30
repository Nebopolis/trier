# Finder focuses

Each `## <name>` section defines one focus for a fan-out finder. The review harness (`trier-review`) parses these headings directly: keep one `## <name>` heading per focus and a single paragraph body. Each focused finder reports only problems matching its focus.

## correctness

Find bugs hit in normal execution, silent work or data loss, hangs, and wrong answers.

## ownership

Find logic answered in multiple places, parallel or mirror types, duplicated concepts, hand-maintained copies, and domain values passed across boundaries as raw strings.

## state

Find missing/absent state defaulted to pass, fail, zero, or empty; parallel flags or optionals where a single closed enum belongs; swallowed or log-only errors; caches read as records; and unbounded memory or storage growth.

## edges

Find behavior that diverges from the pull request description, faulty CI or workflow logic, docs or help text that contradict the code, public surface issues, and missing tests for critical behavior.

## absence

Find places the change should have updated but omitted: tests for new or altered behavior, CI steps, lockfiles and manifests, docs and CLI help text, callers and consumers of modified signatures, formats, or files, and referencing configs or schemas. Verify each and report stale or missing updates.

## requirements

List every requirement in the pull request description, commit messages, doc comments, README, docs, CLI help, and repository rule/skill files (`CLAUDE.md`, `skills/*/SKILL.md`, references, docs). Check each against `HEAD` and report every unmet requirement with both the requirement source and code `file:line`. Any claim that only one module constructs a value or inspects its variants holds only when violating code fails to compile; a public API protected only by naming convention or `#[doc(hidden)]` fails the requirement.

## producers

For every value the change consumes from another component (command output, external file, JSON or text payload, API response, event), read the producer code and verify every assumption the consumer makes about schema, ordering, content, and error behavior. Report every assumption the producer does not guarantee.

## touched

Read every function edited by the change, plus every direct caller and callee, in full (including unchanged lines). Report all defects and rule violations in them; set `section` to `already_there` for issues present before the change.

## failures

Find silent or masked failures under the `trier` state and error rules: missing/null/unscored state defaulted to pass, fail, zero, or empty; broad catches, silent fallbacks, ignored results, or retries that stop without surfacing failure; functions returning in-band failure values callers must inspect; unbounded waits without progress or exit; and callers matching error message text to branch on failure kind. Report cases where normal execution or expected error paths produce wrong answers, lost work, or misleading status rather than an explicit error (exclude loud, immediately diagnosable failures).

## tests

Audit tests against the `trier` test rules. For each new or modified decision point, corner case, and critical public behavior, verify that a public-boundary test fails if that behavior breaks, naming the uncaught regression when missing. Report new or modified tests that mirror implementation internals, assert on error text or single-case accessors instead of owner methods, sleep or depend on timing/ordering, touch real user home/config/live services, or access another package's internals. Do not request tests for invariants enforced by types or exhaustive matches, or coverage for its own sake.

## docs

Verify every added, modified, or affected doc, README, CLI help string, and comment against `HEAD`. Report every discrepancy between docs and code (whichever side is wrong), docs that narrate history rather than current behavior, comments that restate invariants a type should enforce, and new public items missing doc comments stating their purpose.
