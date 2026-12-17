# trier-review

`trier-review` runs `trier` pull request reviews in CI and benchmarks review variants locally against evaluation cases in `evals/`.

Each experiment is stored as a **batch**: a pinned git commit exported to `<results>/batches/<id>/code` and evaluated across `variants × cases × repeats`.

## Quickstart

Run commands from the repository root:

```sh
uv sync --project review
uv run --project review trier-review run --commit HEAD --name first --variant ci --case change-review --repeats 3
uv run --project review trier-review score --batch first --jobs 4
uv run --project review trier-review report --batch first
uv run --project review trier-review batches
```

Pass `--variant` when starting a batch. Omitting `--variant` selects every entry in `review/variants.yaml`, including replay-only variants (`kind: stored`) that depend on pre-existing local batches.

## Commands

- `run --commit REV`: Create a batch (`--name ID`, or UTC timestamp plus short SHA) and execute the selected `--variant` and `--case` matrix (`--repeats N`, `--jobs N`). Pass `--dry-run` to print the execution plan without running.
- `run --batch ID`: Resume unfinished slots in an existing batch.
- `score --batch ID [--judge REV] [--key REV] [--jobs N]`: Score finished runs using the harness at `--judge` against the answer keys (`evals/`) at `--key`. Both default to the batch commit. Runs already scored for that `(judge, key)` pair are skipped.
- `report --batch ID... [--judge REV] [--key REV]`: Print metric tables across batches and write unmatched findings to `scores/<judge>-<key>/unlabeled.yaml` in each batch directory.
- `batches`: List stored batches with finished and failed slot counts.
- `ci OUT`: Review the checked-out pull request (`BASE`, `PR_NUMBER`, `PR_TITLE`, `PR_BODY`, and optional `HEAD_SHA` and `PRIOR_REPORT`) and write the comment body, the inline review comments and the count of action items as JSON to `OUT`. `TRIER_REPO` names the trier checkout to take the variants and guidance from, so the command can review another repository; by default it is the current checkout.

## Credentials and storage

- **Authentication**: Local `run` and `score` commands use the Claude subscription login in `CLAUDE_CONFIG_DIR` (default `~/.claude`). Execution aborts if a run would bill an API key or paid overage.
- **Results directory**: Defaults to `$XDG_STATE_HOME/trier-review/results` (or `~/.local/state/trier-review/results` when `XDG_STATE_HOME` is unset). Override with `--out PATH`.
