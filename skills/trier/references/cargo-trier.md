# cargo trier reference

## Installation and driver lifecycle

`cargo trier` comprises `cargo-trier` and its `rustc` wrapper `trier-driver` (linked against `rustc_private`, requiring `rustc-dev` on one of the last three stable Rust releases or `beta`; see the [README](https://github.com/Nebopolis/trier#cargo-trier)).

Before every count (and audit), `cargo-trier` checks that `trier-driver-<commit>-<compiler>` in its binary directory prints `cargo-trier`'s own commit and the active toolchain's `rustc -vV`. When missing or mismatched, `cargo-trier` builds and installs the matching driver from git (requiring git access, a supported toolchain, and a writable binary directory), exiting `2` (`no-verdict`) if the build fails or the rebuilt driver still mismatches. Before every count, `cargo-trier` also counts its embedded fixture workspace (which reads its own `clippy.toml` regardless of `CLIPPY_CONF_DIR`); any drift in expected fixture counts or line kinds exits `2` (`no-verdict`) with remediation in `fix`. The `count --out` table records the tool and driver build IDs and the counted measures.

## Commands

Run all commands from the repository root. `audit` and `count` accept workspace directories relative to the current directory (defaulting to `.`), require an up-to-date `Cargo.lock` per workspace, and modify nothing outside Cargo's target directory (aside from driver installation).

- **`cargo trier audit [--path <path>]... [<workspace>...]`**: Runs Clippy and reports lint violations (as `error`) and counted measure sites (as `note`). Uses the root manifest's `[lints]` / `[workspace.lints]` if defined, else built-in `templates/workspace-lints.toml`. Uses each crate's nearest `clippy.toml`/`.clippy.toml` when one exists at or above the workspace directory inside the repo; otherwise writes `templates/clippy.toml` into the build directory (overriding member-only `clippy.toml` files, noted in `audit` findings). Template lint levels map `allow` to `-A`, `warn`/`deny` to `-W`, and `forbid` to `--force-warn` so downstream crates still lint; manifest/source `forbid` lints still fail their crate. `--path` filters reported sites to matching files or directories.
- **`cargo trier count [--out <table>] [<workspace>...]`**: Prints per-crate measure counts, totals, `answer_share`, and `lines` on stderr, and writes the full JSON table to `--out` when given.
- **`cargo trier history [--base <rev>] [--limit <n>] [--out <file>] [<path>...]`**: Summarizes recent git changes touching `<path>...` (default: all files; `--limit` default: `30`), newest first, without invoking Cargo or the driver. Point `--out` outside the checkout. Counts first-parent commits (measuring merges against their target branch) across **all** files each commit touched: added/removed lines for `code`, `tests`, `docs`, `blank`, and `other`, lines `outside` `<path>...`, file count, plus median and p75 summaries. `--base <rev>` restricts commits to `<rev>..HEAD` and adds total `branch` diff size (`--base origin/main` measures a PR branch). Unreadable diffs/paths are listed under `skipped` and excluded from `summary`. `--out` writes `{paths, changes, skipped, summary, branch}` as JSON (`summary` is `null` when no commit matched; `branch` is `null` without `--base`, or `{"skipped": "<reason>"}` when unreadable).

### Line-kind classification

Shared by `count` (`lines`) and `history`:
1. **`tests`**: Every line of files under test directories (such as `tests`, `test`, `benches`, `spec`, `testdata`, or `fixtures`), files matching test naming patterns (such as `*_test.go`, `test_*.py`, `*.test.ts`, or Rust `tests.rs`), `#[cfg(test)]` items in Rust source, and (`count` only) Rust files compiled exclusively in test targets.
2. **`docs`**: Every line of remaining documentation files (such as `.md`, `.rst`, `.adoc`, `README`, `LICENSE`, `CHANGELOG`, or `CONTRIBUTING`, blank lines included), plus `///` and `//!` lines in Rust source.
3. **`other`** (`history` only; `count` inspects compiled Rust module files only): Lockfiles and config/data/binary files (such as `.json`, `.yaml`, `.toml`, `.csv`, and `.png`).
4. **`blank`**: Remaining blank lines in source files.
5. **`code`**: All remaining source lines (including `//` comments).

## Report schema and exit codes

Every command writes one paginated JSON report (max 64 findings per page; messages and command outputs truncated to 2 KiB) to stdout and human-readable output to stderr. Findings sort by `severity` (`error`, `warning`, `note`), then `site` (`null` first, then `path` and `line`), then `check`. Pass `--from <next_from>` to fetch subsequent pages.

- **Top-level keys**: `verdict` (`passed` | `findings` | `no-verdict`), `errors`, `warnings`, `notes` (whole-run totals), `from`, `left_out`, `next_from`, `findings`, `fault` (`null` unless `no-verdict`; holds the fault description, or the last 2 KiB of subprocess output when a subprocess failed or was killed), and optional `fix` (remediation for unmet prerequisites, separate from `fault`).
- **Finding keys**: `severity` (`error` | `warning` | `note`), `site` (`{path, line}` or `null`; `line` is `null` for whole-file sites), `check` (`compiler` | `counted` | `audit`), `message`, `bytes_left_out`, and optional `fix`.
  - `check = "compiler"`: adds `code` (lint name, error code, or `null`).
  - `check = "counted"`: adds `measure`, `crate`, optional `lint` (for `switch-offs`), optional `within` (`"a::b"` item path, present on `forwards`, `wrapper-enums`, `restating-answers`, `foreign-cases-impls`, `foreign-visitor-impls`, `enum-matches-outside-crate`, and `whole-enum-matches-outside-crate`), and measure-specific detail keys:
    - `kind`: `panics`
    - `list`, `entry`: `disallowed-uses`
    - `position`, `form`: `raw-text-in-public`
    - `from`, `to`: `field-copies`
    - `item`, `readers`: `parts-read-outside`
    - `item`: `ids-read-outside`, `enum-matches-outside-crate`, `whole-enum-matches-outside-crate`, `foreign-visitor-impls`, `wrapper-enums`, `restating-answers`, `foreign-cases-impls`, `hand-written-errors`, `re-exports` / `foreign-re-exports` (when non-glob), `twin-enums`, `same-name-types`, `forbidden-impls`.

**Base-checkout diffing (`Counter::list` with a base)**: Reports only net-added sites by move-tolerant identity rather than line numbers. `forwards`, `wrapper-enums`, and `restating-answers` key by holding and target item own-names (the path suffix from the innermost `impl` header `<Self as Trait>` / `Self`, or the final segment otherwise; non-ADT `Self` types trim paths to leaf names) without module or crate, surviving moves across modules and crates. `enum-matches-outside-crate`, `whole-enum-matches-outside-crate`, `foreign-cases-impls`, and `foreign-visitor-impls` key by own-names plus the owner's crate (omitting the reader's crate), so moving a reader out of the owner's crate counts as added while moving it between external crates does not. All other measures key by `(crate, file)` and full `(crate, path)` of any detail item. Indistinguishable sites in one identity group report all sites in the group only when the group's count grows.

| Exit code | Meaning |
|---|---|
| `0` | `passed`: zero error findings. |
| `1` | `findings`: at least one error finding. |
| `2` | `no-verdict`: prerequisite or execution fault (`fault` / `fix`). |

## Measures

`trier-driver` collects HIR/type facts across `cargo check --locked --workspace --all-features --all-targets` (preserving external `RUSTC_WRAPPER` caches for non-workspace dependencies). A site counts as **checkout-written** when its tokens originate in checkout source or a checkout-defined macro (excluding external macros/derives such as `#[tokio::test]`). Library callers of `trier` may configure layers, own-impl marker traits, and forbidden trait impls; the `cargo trier` CLI configures none.

| Measure | Counted sites per crate |
|---|---|
| `switch-offs` | Checkout-written `#[allow]`, `#![allow]`, `#[expect]`, `#![expect]` (including active `cfg_attr`), one per named lint, plus `[lints]` / inherited `[workspace.lints]` entries set to `allow` in `Cargo.toml`. |
| `disallowed-uses` | Uses flagged by Clippy against the crate's resolved `clippy.toml` (`CLIPPY_CONF_DIR` or crate ancestor, `.clippy.toml` before `clippy.toml`) across `disallowed-methods`, `disallowed-types`, and `disallowed-macros` (excludes all derive output and external function-like macro output; counts once per macro expansion). |
| `panics` | Checkout-written `unwrap`, `expect`, and `panic!` outside tests. |
| `public-unused-outside` | Public library items unreferenced by any other checkout crate. |
| `public-unused` | Public library items unreferenced anywhere in the checkout. |
| `parts-read-outside` | Public struct/union/variant fields read or pattern-bound by another checkout crate outside tests, plus public inherent getter methods returning `self.f` (directly, by ref/deref, or via one call to `clone`, `as_ref`, `as_str`, `as_slice`, `as_deref`, or `iter`) called from another crate outside tests. |
| `ids-read-outside` | Cross-crate non-test checkout uses (field access, comparison, indexing, or passing back to the defining crate) of single-integer/`NonZero` struct IDs (plus optional `PhantomData`) used by their defining library crate to key `HashMap`/`HashSet`/`BTreeMap`/`BTreeSet` fields, `Index`/`IndexMut` impls, or slice indexing. |
| `enum-matches-outside-crate` | Checkout-written matches, `if let`, `let else`, `matches!`, `==`, `!=`, and `assert_eq!` (tests included) naming variants of another checkout crate's enum, excluding exhaustive matches counted by `whole-enum-matches-outside-crate`. |
| `whole-enum-matches-outside-crate` | Checkout-written exhaustive `match` expressions (tests included, one arm per variant, no catch-all, naming no other checkout enum) over another checkout crate's enum — separating potentially valid stage translators and verdict handlers for manual review. |
| `foreign-visitor-impls` | Checkout-written non-test impls of another checkout crate's `>= 3`-method trait where over half the methods use default bodies or return argument-independent constants (`()`, literals, `None`, `Default::default()`, or a local enum variant optionally wrapped in `Some`/`Ok`). |
| `forwards` | Checkout-written non-test free/inherent functions (excluding `main`) whose body (modulo `&`, `*`, parens, `return`, and at most one `?`) is a single non-constructor call or field read forwarding only parameters, literals, constants, or trivial projections/borrows of parameters. |
| `wrapper-enums` | Externally nameable library structs (outside tests, checkout-written) whose single hidden field (not nameable outside the crate, directly or in `Box`/`Rc`/`Arc`, plus optional `PhantomData`) holds a hidden enum of their crate, with public inherent methods individually testing at least two distinct variants. |
| `restating-answers` | Externally nameable library functions (outside tests, checkout-written) returning `bool`, `Option`, or `Result` via a single unguarded match/`if let`/`matches!` on a hidden enum (not nameable outside its crate) that isolates one variant against trivial `false`/`None`/`Err` arms, or maps two variants 1-to-1 to `Ok` and `Err`. |
| `foreign-cases-impls` | Checkout-written non-test impls of another checkout library's externally nameable `>= 2`-method cases trait (a trait dispatched from a `match` on an owner enum passing only arm pattern bindings, borrows, derefs, or clones across at least two arms). |
| `raw-text-in-public` | `str`, `String`, byte slices/vecs, and string-like bounds in public library signatures and fields. |
| `global-state` | Checkout-written `static mut`, interior-mutable `static`, and `thread_local!` items (tests included). |
| `catch-all-arms` | Unguarded wildcard/binding catch-all arms (including tuple/or-patterns containing one) in checkout-written matches over checkout enums (tests included). |
| `error-types` | `std::error::Error` types beyond the first per crate, outside tests. |
| `hand-written-errors` | Source-written (non-macro/derive) `std::error::Error` and `Display`-for-error impls outside tests. |
| `re-exports` | Checkout-written duplicate public paths in libraries: `pub use` outside the crate root whose own path is externally nameable (excluding `pub use` in a private module that only lifts a name to its parent), root `pub use` of an item already public in the crate or of a foreign item unused in the crate's public signatures (a root glob counts once if any imported name counts), and public type aliases to foreign types. Projects baseline intended re-exports by name. |
| `foreign-re-exports` | Checkout-written `pub use` items whose own path is externally nameable (in any module) and public type aliases in a library targeting items outside its declared layer (or any other crate when no layers are configured). |
| `cfg-dead-items` | Checkout-written items (including build-script/doctest-only items, excluding `cfg(not(feature = ...))` fallbacks) stripped by `cfg` across every target/feature compile reading their file. |
| `field-copies` | Checkout-written struct/variant constructions copying `>= 3` and `>= 75%` of fields from same-named fields of another type (through `&`, `clone`, `to_owned`, `into`, or local bindings). |
| `twin-enums` | Checkout-written enums sharing `>= 3` variant names and `>= 50%` of the smaller enum's variants with another checkout enum (counted per enum). |
| `same-name-types` | Externally nameable library structs, enums, unions, and traits sharing a name with another in the checkout (macro/derive outputs included). |
| `own-impls` | Hand-written intra-crate impls of a trait having a configured marker supertrait (`0` in `cargo trier` CLI). |
| `forbidden-impls` | Any impl of a configured forbidden trait in its disallowed crates (`0` in `cargo trier` CLI). |
| `no-workspace-lints` | Crates missing `[lints] workspace = true` in `Cargo.toml`. |
| `uncommented-dependencies` | `Cargo.toml` dependency entries lacking an inline or preceding comment. |

### Answer share and crate lines

`count --out` also writes top-level `answer_share` and `lines` objects:

- **`answer_share`**: `{checkout, crate: {<using_crate>: {methods, fields, getters, matches, constructions, share}}}` over non-test cross-crate uses of checkout items, where `share = methods / (methods + fields + getters + matches + constructions)` (to 3 decimals, or `null` when total is `0`). `methods` counts inherent `&self`/`self` non-getter calls (excluding trait methods and associated functions); `fields`/`getters` count per use site of `parts-read-outside`; `matches` counts non-test `enum-matches-outside-crate` and `whole-enum-matches-outside-crate` sites; `constructions` counts cross-crate struct/variant constructions. Read alongside `twin-enums`, `same-name-types`, and `field-copies`, since duplicating a type locally inflates `share`.
- **`lines`**: `{<crate>: {code, docs, tests, blank}}` across checkout `.rs` module files compiled for each crate (excluding `include_str!` inputs), classified by `Line-kind classification` above.

### Limitations

- Exported `macro_rules!` macros are counted in `public-unused` / `public-unused-outside` even when called from other checkout crates.
- `cfg_attr` attributes inactive across all counted compiles are omitted from `switch-offs`.
- Sites emitted inside function bodies by a checkout-defined function-like proc macro with spans mapped onto caller tokens are not attributed to the checkout.
- Macro calls written with whitespace inside the path (such as `std :: panic!`) are not attributed to the checkout.
