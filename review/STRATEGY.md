# Review strategy

This document summarizes benchmark results across measured pull request review architectures and describes the active CI configuration. The goal is high recall on defect-dense pull requests and zero action items on clean pull requests.

## Evaluation method

Each replay case in `evals/replays/` pairs a pull request with a `ledger.yaml`. Each ledger entry classifies a candidate finding as `action_item`, `already_there`, `known_limit`, or false (`real: false`), with a rationale. An LLM judge matches reported review items to ledger entries.

Metrics (`score.Row`):

- **`owed`**: Real ledger entries present at the reviewed round in `action_item` or `already_there` (`known_limit` entries are excluded).
- **`recall`**: Fraction of `owed` entries matched by the review in any section.
- **`placement`**: Fraction of matched `owed` entries placed in the expected section.
- **`items`**: Count of reported `action_item` findings. On clean cases (`pr-20-attempt-transcript`, `pr-22-score-jobs`, where `owed = 0`), the target is `0`.

The primary dense cases in the suite are `pr-7-review-harness` (`owed = 24`) and `pr-5-review-ci` (three rounds, `owed = 10..13`). Single-run figures vary by one to two items across runs.

Review strictness scales with failure cost and code criticality (`Stakes` in `skills/trier/references/rules.md`). Silent failures, wrong results, and data loss are findings at every level. Loud failures in interactive developer tools have a higher threshold than failures in unattended services or core libraries.

## Measured architectures

### Single-pass review (`baseline`)

One Opus pass with the `trier` skill finds about one-third of `owed` entries on a dense pull request, with high run-to-run variance:

- On `pr-7-review-harness`, single-run recall averaged `0.34` (3 runs pooled: `0.59`; 12 runs: `0.83`; 27 runs: `0.92`).
- On `pr-5-review-ci` round 0, pooled recall across 23 runs plateaued at `0.71`.
- About 75% of reported action items match real ledger entries; most remaining items are valid observations below threshold.

### Single-finder variations

- **Per-candidate judging (`opus-queue-judged`)**: One Opus finder lists candidates, and an Opus judge evaluates each candidate in its own call. This variant reaches the highest single-finder recall (`0.75` on `pr-7-review-harness`, `0.63` mean), but produces false positives on clean pull requests.
- **Single-call verification (`opus-queue-verify`)**: One Opus finder runs before a single Opus verification pass (`0.48` mean recall).
- **Reader subagents (`opus-delegating`)**: Opus partitions files or hunks across parallel Sonnet reader subagents and verifies returned candidates (`0.43` mean recall at lower cost).
- **Smaller finder models (`sonnet-queue-verify`, `haiku-queue-verify`)**: Sonnet and Haiku finders reduce cost (`$0.39–$0.66`) at low recall (`0.11–0.21`).

### Parallel focused finders (`max-recall`)

`max-recall` runs five Opus finders in parallel and pools all candidates without filtering: one general hunk-by-hunk finder plus four focused finders (`requirements`, `producers`, `touched`, `absence`). Pooling matches high single-finder recall on dense changes while producing high noise:

| Case | Recall | Items |
|---|---|---|
| `pr-7-review-harness` | 0.67 | 72 |
| `pr-5-review-ci` (rounds 0, 1, 2) | 0.64, 0.50, 0.60 | 48, 47, 46 |
| `pr-20`, `pr-22` (clean) | — | 21, 24 |

### Candidate filtering (`winnow`)

A filter pass evaluates each pooled candidate to drop false positives and assign sections.

- **Fixed-rubric filter (`ask: bar`, `winnow-pools`)**: Sonnet answers fixed boolean questions per candidate (truth at `HEAD`, stated caveat, reachable in normal execution, loud failure, broken rule). This filter drops most false positives, and also drops about one-third of `owed` entries. Three votes per candidate match one vote at three times the cost.
- **Example-calibrated filter (`ask: examples`, `winnow-examples`)**: One Sonnet call per candidate (or batch) compares the candidate against labeled `ledger.yaml` entries from other replay cases and outputs `action_item`, `already_there`, `known_limit`, or `not_real`:

| Case | Recall | Items | Placement |
|---|---|---|---|
| `pr-7-review-harness` | 0.67 | 15 | 0.70 |
| `pr-5-review-ci` (rounds 0, 1, 2) | 0.62, 0.50, 0.60 | 9, 10, 9 | 0.64, 0.89, 0.80 |
| `pr-20`, `pr-22` (clean) | — | 2, 1 | — |

The example-calibrated filter preserves pooled recall while reducing reported action items by about 80%. Its main placement error classifies roughly one-third of `owed` items as `known_limit`.

## Typical costs

| Architecture | Cost per pull request |
|---|---|
| Single-pass review (`baseline`) | $0.20–$1.00 (~$0.60 mean) |
| Reader subagents (`opus-delegating`) | $0.50–$3.00 |
| Single finder + verify (`opus-queue-verify`) | ~$1.90 |
| Per-candidate judging (`opus-queue-judged`) | $1.00–$10.00 |
| Five parallel finders (`max-recall`) | $2.00–$8.00 |
| Fixed-rubric filter (`ask: bar`, 3 votes) | +$3.00–$10.00 |
| Example-calibrated filter (`ask: examples`, 1 vote) | +$5.00–$13.00 |
| Full pipeline (`ci`: `max-recall` + `ask: examples`) | $10.00–$21.00 |

## Active CI configuration (`ci-planned-sonnet`)

CI runs `ci-planned-sonnet`. A Sonnet planner ($0.20–$0.50 per run) reads the diff, surrounding code, prior review (when present), this document (`STRATEGY.md`), `finders.md`, `filter.md`, and the variant menu from `variants.yaml`. It either composes allowed passes or selects a named variant with a `planner` block.

The planner targets the same findings as `ci` (`max-recall` followed by `winnow` with `ask: examples`) at lower cost on smaller diffs:

- Small or low-risk diffs use a single Opus pass (`single`) or a subset of focused finders. Recall on those cheaper plans is unmeasured.
- Dense or high-criticality diffs use the full five-finder `ci` pipeline.
- Invalid plans, disallowed passes, or plans estimated above `ceiling_usd` ($25) fall back to `ci`.
