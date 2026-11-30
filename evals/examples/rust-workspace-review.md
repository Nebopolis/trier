## Summary

Fix item 1 first: `jobs-lib` and `jobq` disagree on what counts as a release branch, and `jobs.txt` already triggers the bug by sorting a normal-priority `release-tooling/...` job ahead of a high-priority `main` job. Item 2 fixes silent job loss on duplicate IDs within one file. Items 3–5 address structural issues: four independent `Option` fields for job state, three representations of `Priority`, and unused public exports.

Measured size (`cargo trier count`): 340 code lines, 22 doc lines, 22 test lines (test-to-code ratio 0.06). Both tests pass. `cargo trier audit` also reports missing docs on public fields and variants and no `[workspace.lints]` table.

## Action items

### 1. Release-branch status is computed twice from raw strings with different prefixes (the owner answers; validate at the edge)
- Key: `release-branch-checked-twice`
- Evidence: `jobs-lib/src/lib.rs:86` (`Job::is_release`) orders by `branch.starts_with("release")`, while `jobq/src/main.rs:65` filters `--releases` with `branch.starts_with("release/")`. `jobs-lib/src/parse.rs:43` stores `branch` as a raw `String`. Observed on `jobs.txt`: `jobq jobs.txt` orders job 105 (`release-tooling/bump-script`, normal) ahead of job 106 (`main`, high), while `jobq jobs.txt --releases` excludes job 105. `Job::is_release` has no caller outside `jobs-lib` (`public-unused-outside`).
- Goal: `jobs-lib` determines once at parse time whether a branch is a release branch, and both ordering and `--releases` query `jobs-lib`. Done when: `jobq jobs.txt` orders job 106 ahead of 105, `--releases` and sorting agree on 105, and `jobq` contains no `starts_with("release`.
- Proposed shape: Parse `branch` into a `Branch` type in `parse_line` (for example, matching first path segment `"release"`), make `Job`'s branch field private, and call `jobs-lib` from the CLI filter so external string checks fail to compile (Proportion: crosses a crate boundary). Proposed.
- Size: code +12-18/-2-4, tests +4-8/-0, docs +1-2/-0. Sites: `jobs-lib/src/lib.rs` (`Job`, `is_release`), `jobs-lib/src/parse.rs:43`, `jobq/src/main.rs:65`, plus one test. Compared with: none alike.

### 2. Duplicate job IDs in a single file drop the later job without error (a function that can fail returns an error)
- Key: `duplicate-id-dropped`
- Evidence: `jobs-lib/src/queue.rs:52` ignores the `bool` returned by `Queue::push` (`queue.rs:59-65`) on duplicate IDs, whereas `--merge` at `jobq/src/main.rs:50-58` checks that `bool` and exits with an error. `README.md` states IDs are unique per file. Observed on a two-line input with duplicate `id=1`: `jobq` prints only the first job and exits 0.
- Goal: Every path that inserts jobs returns an error naming the duplicate ID and line. Done when: `jobq` exits non-zero naming line 2 on duplicate input, and `Queue::push` returns `Result` instead of `bool`.
- Proposed shape: Return `Result<(), DuplicateId>` from `Queue::push`, map it to a line-numbered parse error in `Queue::parse`, and add `Queue::merge` in `jobs-lib` to replace the loop at `jobq/src/main.rs:48-60`. Proposed.
- Size: code +10-15/-10-12, tests +5-8/-0, docs +1-2/-1. Sites: `jobs-lib/src/queue.rs:48-65`, `jobq/src/main.rs:48-60`, plus one test. Compared with: none alike.

### 3. Job run state is split across four `Option` fields and defaults invalid combinations to `Waiting` (one enum states the state; absent is a state)
- Key: `job-state-four-options`
- Evidence: `jobs-lib/src/lib.rs:66-69` stores `worker`, `started`, `finished`, and `exit` as independent `Option` fields. `Job::status` (`lib.rs:74-82`) matches four combinations and maps all others to `Waiting` via a catch-all (`lib.rs:80`). `jobq/src/print.rs:37-39` then re-unwraps those fields with fallback defaults (`unwrap_or("?")`, `unwrap_or(0)`, `unwrap_or(-1)`). Observed: `worker=ci-04 started=10 exit=1` (missing `finished`) and `finished=20` (missing `exit`) both print as `waiting`.
- Goal: Represent job run state as a single enum constructed during parsing, rejecting or isolating malformed field combinations instead of reporting `Waiting`. Done when: `Job` has no separate `worker`, `started`, `finished`, or `exit` fields, and `jobq/src/print.rs` contains no `unwrap_or`.
- Proposed shape: Replace the four fields with an enum (`Waiting | Running { worker, started } | Finished { worker, started, finished, exit }`) validated in `parse_line`, and match it once in `print.rs`. Proposed.
- Size: code +25-35/-25-30, tests +6-10/-0, docs +2-4/-2-4. Sites: `jobs-lib/src/lib.rs:66-95`, `jobs-lib/src/parse.rs`, `jobq/src/print.rs:33-45`, and existing `Job` literals in tests. Compared with: none alike.

### 4. `Priority` is duplicated across the library enum, an unused `Display` impl, and a CLI mirror enum (one concept, one type)
- Key: `duplicate-priority-enum`
- Evidence: `jobq/src/print.rs:4-21` duplicates `jobs_lib::Priority` variant-for-variant and converts via `From` solely to format labels at `print.rs:23-32` (`twin-enums`). `impl fmt::Display for Priority` at `jobs-lib/src/lib.rs:39-49` has no caller in the workspace.
- Goal: Keep one `Priority` type in `jobs-lib` for parsing (`FromStr`) and format CLI labels directly in `jobq`. Done when: `enum Priority` is defined once in the workspace and `Display for Priority` is removed.
- Proposed shape: Delete `print::Priority` and `Display for Priority`; match `jobs_lib::Priority` directly in `jobq/src/print.rs`. Proposed.
- Size: code +2-4/-28-30, tests +0/-0, docs +0/-1-2. Sites: `jobq/src/print.rs:4-32`, `jobs-lib/src/lib.rs:39-49`. Compared with: none alike.

### 5. `jobs-lib` exports unused methods and internal parse error types (public surface matches external callers)
- Key: `unused-library-exports`
- Evidence: `Queue::len` and `Queue::is_empty` (`jobs-lib/src/queue.rs:68, 73`) have no callers. `Queue::parse` (`queue.rs:48`) is called only inside `jobs-lib`, keeping `ParseError` (`jobs-lib/src/parse.rs:9-10`) public beside `LoadError`. `UnknownPriority` (`lib.rs:23`) is public while its value is discarded at `parse.rs:47`. `cargo trier count` reports 15 `public-unused-outside` sites and a 0.353 `answer_share` (6 method calls vs. 7 field reads across 17 cross-crate uses).
- Goal: Export only items used by `jobq`, with a single public error type for `jobs-lib`. Done when: `len`, `is_empty`, and `UnknownPriority` are removed, `Queue::parse` and `ParseError` are crate-private, and `public-unused-outside` drops below 15.
- Proposed shape: Remove `len` and `is_empty`, make `Queue::parse` and `ParseError` crate-private, and use `LoadError` as `FromStr::Err` on `Priority` (removing `UnknownPriority`) so `LoadError` is the crate's sole public error type. Proposed.
- Size: code +2-4/-12-16, tests +0/-2-4, docs +0/-2-4. Sites: `jobs-lib/src/lib.rs:23`, `jobs-lib/src/parse.rs:9-10`, `jobs-lib/src/queue.rs:48, 68, 73`, and `jobs-lib` unit tests. Compared with: none alike. Depends on: `release-branch-checked-twice`, `duplicate-id-dropped`.

## Known limits
- Duplicate keys on one line (such as `id=1 id=2`) silently overwrite earlier values (`jobs-lib/src/parse.rs:41-53`): 3–5 code lines.
- Integer overflow on timestamp fields (such as `started=99999999999999999999`) discards `IntErrorKind` and reports `"is not a number"` (`jobs-lib/src/parse.rs:73`): 1–3 code lines.

## Not checked
- The external scheduler that produces `jobs.txt` is outside this repository, so which malformed state combinations occur in production is unknown.
- No git commit history was available in the fixture.
