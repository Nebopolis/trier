---
name: trier
description: Review a codebase, package, module, function, or change (diff, branch, pull request) and return a ranked list of action items. Finds runtime defects and structural faults in ownership, state, types, duplication, interfaces, growth, and tests, verified with file:line citations. Language-neutral rules with a Rust reference. Use when asked to review, audit, or assess code, find what to fix or improve, or turn a review into action items for people or coding agents.
---

# Trier

Review code to find defects hit in normal execution and structural faults that cause drift, returning ranked action items for engineers or coding agents.

Terms:

- **Finding**: One fault at one site (for example, a caller recomputing a fact owned by the type it reads).
- **Shape**: The shared root-cause pattern behind related findings across sites.
- **Action item**: One work unit that eliminates one shape at its cause and lists every site found by a whole-scope shape search.

Evaluate code against each rule's goal rather than syntactic proxies. A private representation re-exposed via per-variant accessors, or a lint count lowered by moving syntax, still fails the goal.

| File | Read when |
|---|---|
| [references/rules.md](references/rules.md) | Always, before judging code. |
| [references/rust.md](references/rust.md) | Target code is Rust (Rust rules, compiling workarounds, and `cargo trier audit` / Clippy). |
| [references/cargo-trier.md](references/cargo-trier.md) | Interpreting `cargo trier` measures, JSON report fields, or `cargo trier history` output. |
| [references/agents.md](references/agents.md) | Splitting reviews across subagents or handing action items to coding agents. |
| [references/finders.md](references/finders.md) | Running a fan-out change review (focus definitions). |
| [references/filter.md](references/filter.md) | Running a fan-out change review (candidate filtering rules). |

Where a repository's `CLAUDE.md`, `AGENTS.md`, or contributing guide differs from these rules, the repository's rules take precedence.

## How to read

- Establish the code's purpose first from the request, README, and repository docs.
- Work in a read-only checkout; modify no tracked files. Use LSP navigation where available so re-exports, type aliases, and renamed imports are not missed.
- Trace from real entry points, recording inputs, outputs, and state mutations at each hop.
- Treat comments, docs, CLI help, commit messages, and prior reviews as claims to verify against source at `HEAD`.
- State only verified facts; label inferences explicitly (such as external library or OS behavior). Verify every linter or search hit in source before reporting it.
- Judge against goals: departing from an existing pattern is a finding only when it causes a defect or rule violation.

## Scope

**Single package or small repository.** Run the mechanical pass if available, read every source file, test file, and manifest, and answer `Questions` below.

**Multi-package repository.**
1. Measure source and test lines per package separately (`cargo trier count --out <file>` in Cargo workspaces, writing `<file>` outside the checkout) and review largest packages first.
2. Assign one reviewer per package (parallelizable, read-only).
3. Inspect cross-package boundaries: dependency graph, public APIs at call sites, layering, pass-through types, and untyped boundary values (strings, raw IDs, dynamic maps).
4. Search across packages by structure, usage, and name for concepts represented more than once.

**Module, file, or function.** Read the target item, its input/output types, and every caller. If the root cause sits outside scope (for example, unparsed input passed by a caller), cite the external site.

**Change (diff, branch, pull request).** Check out `HEAD`, then:
1. Compare behavior against the request, ticket, or PR description.
2. Measure line growth before and after the change (source and tests counted identically on both sides) to answer where added lines went.
3. Read each modified site together with value owners and all callers of modified items.
4. Search the repository for existing types or helpers that the change duplicates.
5. Flag behavior changes mixed into refactors and unrelated edits outside the ask.
6. If the project tracks open review findings, check entries for touched packages; touching code that preserves a tracked shape makes that entry an action item naming the row.

Place issues introduced by the change under `Action items`, and pre-existing issues in read/touched code under `Already there` (omit `Already there` if asked for change-introduced issues only).

## Size the review to the change

- Non-change reviews (codebase, package, module, function) use one reader. Finders inside a fan-out never plan or fan out.
- Before reviewing a change, read the diff and surrounding code to assess density, complexity, and criticality (`Stakes` in [rules.md](references/rules.md)).
- If `review/STRATEGY.md` and `review/variants.yaml` (`planner:` blocks) exist in the plugin, read them for measured cost, recall, and clean-change noise (`baseline` = one reader; `ci` = five-finder fan-out). Otherwise judge from the diff alone.
- Choose the lowest-cost setup expected to match full fan-out findings:
  - Small, simple, or low-stakes diff: one reader.
  - Dense diff, unattended service, or critical state: fan-out with the needed focused finders (up to all five).
- State the chosen setup and a one-line rationale in `Summary`.

## Fan out

Interactive fan-out mirrors CI (`trier-review`), except filter subagents evaluate batches of ~10 candidates:

1. **Launch finders in parallel** in a single message. Full fan-out is five subagents: four focused (`requirements`, `producers`, `touched`, `absence` from [references/finders.md](references/finders.md), passing that section's text) plus one unfocused finder that reads every changed hunk, surrounding code, and callers. Pass each finder **only**: the change, scope, ask, open-findings record (if any), this skill's path, its focus text (if focused), and instructions to act as a single reader, spawn no subagents, and return candidates (`key`, `title`, broken rule, all `file:line` sites from shape search, and failure scenario). Pass no checklists, author rationale, or prior judgements.
2. **Collect raw candidates** into one list verbatim. Do not rule, merge, reword, or drop candidates yet. Record any failed finder under `Not checked`.
3. **Filter in parallel batches of ~10 candidates**, numbered from `1` per batch. Pass each filter subagent: the change, ask, numbered batch, [references/filter.md](references/filter.md), and labeled rulings (`ledger.yaml` entries plus PR title from `case.yaml` in the project's rulings directory if specified, else `evals/replays/*/` in the plugin; if none exist, note under `Not checked` and rule from `filter.md` alone) — no author rationale. Each filter returns `{number, holds, verdict, like, reason}` per candidate. Any candidate omitted or ruled twice is unruled: retain it in its finder's section and list its key under `Not checked`.
4. **Merge**: Drop candidates with `holds = false` or `verdict = not_real`. Retain each remaining candidate's `verdict` section (`action_item`, `already_there`, `known_limit`). Merge candidates sharing one shape into one item with all sites, rank per `Action items`, fill remaining fields from source, and add no new findings.

## Questions

Skip questions with nothing to report:

1. **Does it work?** Defects hit in normal execution, silent data/work loss, hangs, wrong outputs, and security flaws only with a concrete, likely threat (hardcoded secrets, unvalidated external input, missing authorization).
2. **Is each question answered once, by its owner?** Logic answered in two places and parallel types.
3. **Where does each value travel, and who decides on it?** Trace decision inputs back to producers: values parked in shared maps/files for key lookup, caches read by decisions, missing values defaulted to pass/fail, and state held on another component's behalf.
4. **Where did the lines go?** Behavior vs. machinery/wrappers/special cases/tests, line cost of obscure cases, and dead code.
5. **What does it cost after a year of use?** Unbounded memory/storage growth, full-payload records, uncompacted logs, and `O(store)` reads.
6. **Is the public surface minimal and sound?** Exports without external callers, constructors/fields/re-exports that violate package invariants, and exposed internal handles.
7. **How does it interact with other packages?** Re-derived facts, copied dependency types, text-parsed program output, lint suppressions papering over bad interfaces, and callers working around this package's API.
8. **Does the architecture hold?** Replaceability of components and standalone usability of packages.
9. **What would be deleted in a clean rewrite?**

## Action items

Group findings by shape and root cause (one concept per item). Search the whole scope by structure and usage (LSP references, `cargo trier` site lists) to list every site of the shape.

Fields per item:

- **Shape and rule**: Fault summary and violated rule (label personal-judgement items as suggestions).
- **Key**: Stable kebab-case identifier (such as `retries-without-end`), preserved across review rounds.
- **Evidence**: All `file:line` sites, plus a concrete failure scenario labeled `observed` or `inferred` for defects.
- **Goal**: Invariant/question the fixed code satisfies, plus `Done when:` with a falsifiable check a rename cannot satisfy (removed type/symbol, narrowed visibility, or command output).
- **Proposed shape**: Target owner, type, or primitive (prefer deleting mechanisms over adding guards), whether compiler enforcement is possible and justified under `Proportion` in [rules.md](references/rules.md), marked `Proposed`.
- **Size**: Added/removed line ranges (or single counts when exact, such as `+0/-0`) for `code`, `tests`, and `docs` separately, counted by line kind (see [cargo-trier.md](references/cargo-trier.md): test files and Rust `#[cfg(test)]` items are `tests`; doc files and Rust `///`/`//!` lines are `docs`; lock/config/data/image files and source blank lines are excluded from all three; remaining source lines are `code`). Count from every touched site: modified items, callers, tests, docs, and new types/modules. Measure removed lines directly from source; anchor added lines against comparable commits via `cargo trier history <paths>` (`Compared with: <commit, +added/-removed>`, or `none alike`). List prerequisite keys under `Depends on`.

Rank runtime defects first, then by blast radius and misleadingness. Separate structural refactors from behavior changes.

Exclude:
- Cases not hit in normal execution (place under `Known limits` with `file:line` and line cost).
- Guards, null checks, or validation for cases that cannot happen; ask whether a type could rule them out instead.
- Unrequested coverage or edge-case tests (report missing tests only for critical behavior whose breakage would go unnoticed per `Stakes`).
- Formatter/linter style, praise, and empty sections.

Report all valid findings in the current round rather than deferring them.

### Report form

```markdown
## Summary
Verdict in two or three sentences. Measured size: code lines, test lines, ratio (for changes: lines added and removed for code and tests separately).

## Action items
### 1. <shape> (<rule>)
- Key: <kebab-case>
- Evidence: <file:line, ...>. <Observed/Inferred failure scenario.>
- Goal: <question/invariant>. Done when: <falsifiable check>.
- Proposed shape: <owner, type, or primitive>. Proposed.
- Size: code +<low>-<high>/-<low>-<high>, tests +<low>-<high>/-<low>-<high>, docs +<low>-<high>/-<low>-<high>. Sites: <counted sites>. Compared with: <commit, +added/-removed | none alike>. [Depends on: <key>.]

## Already there
(Changes only, unless excluded by request.)
- <shape> (<rule>): <file:line>. <One-line failure summary.>

## Known limits
- <case> (<file:line>): <estimated fix lines>.

## Not checked
- <Unchecked area, environment, or failed pass.>
```
