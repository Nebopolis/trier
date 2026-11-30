# trier

`trier` is a code review plugin for Claude Code, with an optional static analysis CLI for Rust (`cargo trier`).

## How it differs

- **Structural and defect rules**: `trier` checks code against language-neutral [rules](skills/trier/references/rules.md) for runtime defects, state modeling, cross-package ownership, and boundary parsing and serialization, plus [Rust-specific rules](skills/trier/references/rust.md). Strictness scales with failure impact and package boundaries, avoiding boilerplate inside single-maintainer packages.
- **Root-cause grouping**: Findings that share one cause are combined into a single ranked action item instead of per-line comments. Each item includes file and line references, a concrete failure scenario, a falsifiable completion check, and diff-size estimates grounded in git history.
- **Noise suppression**: Reviews omit formatter and linter style, defensive checks for unreachable states, and unrequested test-coverage tasks. Rare edge cases and pre-existing issues in touched code are separated from actionable findings so they do not block a pull request.

## Sample output

A review returns a short verdict with measured source and test line counts, a ranked list of action items, and separate sections for pre-existing issues, rare edge cases, and unchecked areas.

Sample reports: [Rust workspace](evals/examples/rust-workspace-review.md), [Python service](evals/examples/python-service-review.md), [TypeScript module](evals/examples/function-scope-review.md), and [Go branch diff](evals/examples/change-review.md).

## Pull request review

Single-pass LLM reviews on large diffs often stop after a few findings and surface missed defects on later rounds. To improve single-round recall without adding false positives, `trier` uses a two-stage workflow on larger changes:

1. A planning step inspects the diff and selects either a single-pass review (for small or low-risk changes) or parallel review passes with distinct focuses (requirements compliance, data contracts between components, callers of modified code, and omitted updates).
2. A filtering pass evaluates each candidate finding against labeled examples from prior pull request reviews to drop false positives and separate pre-existing issues from new defects.

This workflow runs interactively with subagents in Claude Code or in CI through the Claude Agent SDK. See [review/STRATEGY.md](review/STRATEGY.md) for recall, false-positive, and cost benchmarks.

## Usage

Install the plugin in Claude Code:

```text
/plugin install trier --marketplace Nebopolis/trier
```

Ask Claude to review a repository, package, module, function, or branch diff (for example, `"Review this package"` or `"Review this branch against main"`).

Token usage and runtime scale with the code in scope. Start with one package, module, or pull request.

## cargo trier

`cargo trier` is an optional CLI for Rust workspaces (`audit`, `count`) and git repositories (`history`):

- `cargo trier audit`: Run Clippy and report lint violations and structural anti-patterns across workspace crates without modifying the repository.
- `cargo trier count`: Summarize per-crate structural metrics (such as cross-crate field access, cross-crate enum matching, lint suppressions, and duplicate enum definitions) and line counts to identify where to focus a review.
- `cargo trier history`: Summarize source, test, and documentation line changes across recent git commits for specified paths. Works in any git repository without the Rust compiler driver.

### Installation

`audit` and `count` use a custom `rustc` driver linked against internal compiler crates. The driver supports the last three stable Rust releases and `beta`.

```sh
rustup component add clippy rustfmt rustc-dev
cargo install --locked --git https://github.com/Nebopolis/trier cargo-trier
```

On first run with a supported toolchain, `cargo trier` compiles and installs its compiler driver from git. 

Building the driver sets `RUSTC_BOOTSTRAP` to access unstable compiler APIs. Use it at your own risk.

## License

Licensed your choice of either the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)) or the MIT license ([LICENSE-MIT](LICENSE-MIT)).
