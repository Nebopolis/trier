# Rust

A package is a crate. Crate-boundary privacy enforces external invariants; intra-crate module privacy protects single-value invariants (such as a newtype's private field) and nothing else.

For cross-crate rules, propose fixes that make violations fail to compile: private-field newtypes, exhaustive owner matches, crate-private items, sealed traits, or `forbid` lints. Inside one crate, apply `Proportion` in [rules.md](rules.md). Check every proposed guarantee for compiling workarounds: lint suppressions, public raw constructors, public enums exposing crate-internal facts, free-text variants, or per-variant accessors.

## Mechanical pass

Run from the repository root before reading source (read-only; treat every hit as a candidate to verify in code).

With `cargo trier` installed (pass workspace directories, or omit for a single root workspace):

```sh
cargo trier audit [<workspace>...]
```

Reports lint sites as errors and counted measure sites as notes (64 per page; paginate with `--from <next_from>`, filter paths with `--path <path>`). See [cargo-trier.md](cargo-trier.md#measures).

Without `cargo trier`, run Clippy (using the repository's own lint configuration and `clippy.toml` where present; omit `clippy::wildcard_enum_match_arm`):

```sh
cargo clippy --workspace --all-targets --locked -- \
  -W unsafe_code -W missing_docs -W unreachable_pub -W unnameable_types \
  -W unfulfilled_lint_expectations -W clippy::pedantic \
  -W clippy::allow_attributes -W clippy::allow_attributes_without_reason \
  -W clippy::unwrap_used -W clippy::expect_used -W clippy::panic \
  -W clippy::unwrap_in_result -W clippy::map_err_ignore -W clippy::let_underscore_must_use \
  -W clippy::todo -W clippy::unimplemented -W clippy::dbg_macro \
  -W clippy::partial_pub_fields -W clippy::pub_use
```

`--all-targets` covers `#[cfg(test)]` code; `--locked` catches stale lockfiles. Then grep for patterns lints miss: `serde_json::Value` and dynamic types outside boundary crates, `Command::output` / `wait_with_output`, `#[allow`, `#[doc(hidden)]`, `pub mod internal`, `..Default::default()`, and `unwrap_or_default` / `unwrap_or(0)` on decision inputs.

## Rules in Rust and compiling workarounds

Report each compiling **workaround** under the rule it violates:

**Validate at the edge.** Private-field newtype with one fallible constructor (`FromStr` / `TryFrom`) in the owning module.
Workarounds: public `from_raw`/`decode`, public newtype field, `TryFrom<String, Error = String>`, multiple constructors for one form, `starts_with` on raw strings instead of parsed types.

**Serialize only at a process edge.** Restrict serialization crates to boundary crates; type generic contracts with associated types (`type Args: DeserializeOwned`).
Workarounds: `struct Payload(serde_json::Value)`, JSON-in-`String`, `HashMap<String, Box<dyn Any>>`, serialize-only `FooJson`/`FooView` mirror structs, string-keyed handler maps backed by a completeness test, `Display` reused as persisted syntax.

**State is one enum.** Model transitions as methods consuming `self` by value.
Workarounds: `Option<()>` flags, `static Mutex` behind a getter, `mode: String`, `unwrap_or(0)` / `unwrap_or_default()` on counts read by decisions.

**The owner answers.** Owner methods, private fields without getters, crate-private constructors for derived facts, and lifetime-bound handles (`NodeRef<'a>`).
Workarounds: `is_ok()`/`failed()` status methods, field-returning getters enabling external recomputation, duplicate resolvers/walkers/renderers outside the owner, string comparisons on already-resolved names, branching on `io::ErrorKind` when the callee knew the cause, cross-crate ID lookups (`model.symbol(id)`), `Ord`/`Hash` on handles exposing arena numbering, and `.is_ok()`/`.ok()?` `TryFrom` probes where static types already fix the answer (`TryFrom` narrowing where the form fixes the type is fine).

**Enum facts live on the enum.** Put per-variant facts in exhaustive methods on the enum; inside the owning crate, match directly (`if let`, `let else`, `matches!` for single-variant checks). Keep an enum and its variants `pub` when cross-crate matching is permitted: whole-stage translators, verdicts/errors, type-fixed value readers, edge wire/CLI enums, or payload-free variants. External readers needing variant-carried facts call enum methods instead of matching. A type-fixed value reader matches its single fixed variant directly with no prior check and returns its own error on other variants (never `false`, default, or skip); for an optional term it matches the absent variant and the inner type's fixed variant. A verdict caller may match one outcome with `if let`/`let else` only if dropped outcomes neither hide nor misreport a failure (otherwise call an owner method that propagates the failure). Make an enum private only when crate methods answer every external question — with no wrapper struct around it. Never seal a serde/clap wire enum (which forces duplicate copies).
Workarounds: moving an external match into a helper without changing ownership, `matches!` grouping variants externally, single-impl traits over the enum, `is_x()` + `Option` getter pairs, single-variant helpers with catch-all `else`, cross-crate visitor/fold/cases traits, or a public struct wrapping a private enum with per-variant methods.

**Visibility is private by default.** Default to private (`pub(crate)` or `pub` only as needed). In a workspace-only library, every `pub` item must have an external crate caller; a published library's `pub` items are its designed API. Public signatures reference only nameable types, and no public field holds the crate's own state.
Workarounds: bulk visibility widening, unremoved "temporary" `pub`, `pub` for external tests, `pub mod internal`, `#[doc(hidden)]`, dead fields/types, orphaned public macro/derive outputs.

**Errors.** No `unwrap`, `expect`, or `panic!` outside tests; `#[must_use]` on non-droppable returns; single `From` conversion per uniformly routed callee error.
Workarounds: `Other(String)` for actionable failures, unmatched per-message variants, per-module error enums, `.ok()` dropping errors.

**One type per concept.**
Workarounds: parallel enums across crates, variant-to-variant `match` conversions, per-crate rule-bypass wrappers, duplicate method names per caller.

**No pass-through types.** Re-export only at crate roots and only types named in that crate's public signatures.
Workarounds: `prelude` modules, `Deref` polymorphism, pass-through facade crates, transitive dependency imports via another crate's re-export.

**Layering.** Enforce downward-only crate dependencies via `Cargo.toml` (for example, isolating I/O to one crate).

**Growth.** Enforce bounds in constructors (such as bounded output buffers), prefer borrowed views over clones, and avoid unbounded `Command::output` / `Child::wait_with_output`.

**Closed tables.** Represent intra-module closed name-to-code sets as a single `macro_rules!` table generating the enum, exhaustive matches, and straight-line `let` bindings in row order. Sealed traits, per-entry types, lazy slots, and `RefCell` built to prevent mis-wiring such a table are machinery guarding a risk the design created.

**Dependencies.** Comment each dependency's purpose in `Cargo.toml` and centralize versions in `[workspace.dependencies]`.

**Suppressions.** Use `#[expect(lint, reason = "...")]` on the narrowest item; forbid `#[allow]` and set `unsafe_code = "forbid"` in workspace lints (isolating unavoidable `unsafe` in a dedicated minimal crate with `// SAFETY:` comments).

**Struct literals.** Specify every field explicitly without `..Default::default()`.

## Tests in Rust

- Abstract subprocesses behind traits and inject fakes; start no subprocesses in unit tests.
- Mark flaky tests `#[ignore = "<tracking reference>"]` rather than retrying or using `serial_test`.
- `unwrap` and `expect` are permitted in test code.
