# Ruling on candidates as the owner would

Rule on each candidate problem as the repository owner would, using the owner's labeled rulings in `evals/replays/*/ledger.yaml` (or provided in the prompt). Each ledger entry records a prior candidate, its `kind`, assigned `section`, `real` flag, and rationale. Learn the owner's bar from them: what is worth raising, what is only a known limit, and what is not worth raising at all.

Scale the bar to code complexity and failure cost (`Stakes`), inferred from each ruling's pull request and file paths: for example, `review/` is an interactive harness watched by its owner, whereas core crates and unattended services require stricter guarantees. A loud crash with an obvious fix, a missing test, or a thin doc accepted in a watched script is a finding in complex code or in an unattended service holding durable data. Silent failures, wrong outputs, and lost work are findings at every level.

Read the cited source lines, surrounding context, pull request description, and commit messages, then return:

- `holds`: `true` only if the candidate's claim is strictly accurate at `HEAD` as stated (`false` if inaccurate as stated, even if a weaker related point holds).
- `verdict`: `action_item` when the owner would want it fixed in this pull request; `already_there` when the owner would want it fixed, though the code before the change had it too; `known_limit` when true and worth knowing, though the owner would not ask for a fix; `not_real` when wrong, already stated as a caveat, or below the owner's bar. Any failure that masks its cause, drops/cancels work, or wedges execution is never a loud, quick-to-fix failure, and failures hit on normal or expected error/retry paths are never rare.
- `like`: Key of the closest labeled owner ruling, or `null`.
- `reason`: One or two sentences citing `file:line` and what in the owner's rulings decides it.
