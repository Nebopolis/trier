# Rules

A **package** is a unit with its own public interface and build (a crate, library, or service). Its edge is where external callers and other packages meet it.

**Proportion.** Enforce a rule with a type or compile-time check when it spans packages, many call sites, or multiple authors. Inside a single package, match enums and read fields directly; keep shared facts as methods on the owner, and keep single-value invariants behind private newtype fields. Before proposing a type, trait, sealed module, or cell to block misuse, identify who could take that path and what fails in normal execution if they do. When the answer is one maintainer editing one package covered by normal runs, enforce the rule by reading the code. Note a small gap in a guard rather than closing it with extra machinery.

**Stakes.** Before judging crashes, error paths, tests, or docs, assess code complexity and failure cost. An interactive script watched by its operator may fail loudly when the fix is immediate. A CLI distributed to users needs actionable error messages. An unattended service or store holding irreplaceable data must never crash on reachable input, and every gap that lets a crash through is a finding. Complex code warrants tests and docs that trivial code does not. Only tolerance for loud failures scales: silent failures, wrong outputs, and lost work are findings at every level. Match the strictness of the surrounding codebase: neither hold one change above it nor let a change drop below it.

General principles:

- Prefer general primitives over special cases, removing conditions over adding them, and eliminating bug-prone mechanisms over adding guards. Adding a guard without tightening the type leaves the fault open for the next caller. Machinery that guards a risk the code's own design created is a sign to remove that design.
- Give each name, method, and data form a single meaning.
- Define a type's structure once; generate code that merely mirrors its fields.
- Complete a new type across every position its kind appears in: fields, parameters, returns, collections, and persisted forms.
- Question existing checks before critiquing their implementation; existing code is not a requirement merely because it exists.

## Edges

- Parse, validate, and normalize external input where it enters (files, subprocess output, environment, CLI arguments, sockets, user text). Downstream functions accept parsed domain types, never raw text. Parse structured formats with a grammar or parser library rather than regexes or deferred string-prefix checks (such as unnormalized `..` paths tested by prefix).
- Serialize only at process boundaries. Pass typed domain values between packages — never JSON trees, `Any` maps, self-describing schemas, dedicated output-mirror structs, or dynamic ID registries for static facts. Domain types serialize themselves directly.
- Treat persisted syntax, CLI/user input syntax, and human-readable display text as distinct forms, formatted only at their respective edges so rewording prose never breaks stored data. Share an implementation only when the representations are intentionally identical (such as a kebab-case slug). Text that names values keeps them typed until the edge that formats it.
- Never round-trip values through text or branch on your own formatted messages.
- Check consumers before changing a wire name.
- Parse persisted records tolerantly so unexpected input does not crash the program. When the project controls all stored copies, migrate data and callers in one change and delete legacy code paths. When external users hold persisted data, decode legacy versions in one boundary adapter into the current domain type.
- Expose only safe operations on curated interfaces, with one meaning per name; do not pair an unsafe primitive with a "safe twin" or rely on doc warnings to prevent misuse.

## State

- Represent state as a single closed enum rather than parallel `Option` or boolean fields whose valid combinations live in comments. Include an explicit variant for indeterminate outcomes. Put new behavior behind typed interfaces rather than boolean flags.
- Treat absence as its own state: `not run`, `lost`, and `failed` are distinct facts. Never silently default a missing entry, `null`, or missing file to pass, fail, or zero.
- Pass state explicitly; avoid mutable process-wide globals.
- Construct single-instance values in one place rather than via setters that silently overwrite prior registrations.
- Derive displayed status directly from what executes.
- Give every wait a bounded exit and visible progress; a wait that cannot complete is a hang.
- Record state transitions in events using the domain method's terms without embedding state snapshots; read current state from its owner rather than mirroring it.

## The owner answers

- Each question about a value has one answer, provided by the type that owns it. Callers query the owner rather than inspecting its parts to recompute the answer.
- Single-case accessors (`if x.is_remote() { x.url() }`) and `Option`, `Result`, or mirror enums that map the owner's variants 1-to-1 leak the representation without adding a domain abstraction. A **verdict** is an owner-defined enum whose outcomes callers handle differently.
- Make fields or variants private only when the owner's methods answer every caller question. Hiding parts and re-exposing every case via per-variant constructors, field getters, visitor/cases traits, or 1-to-1 restating accessors recreates the public enum at higher cost; either move the decision onto the owner or leave the variants public.
- Most code tells cases apart nowhere; a per-case reader in another package is a rare exception whose reason must be stated before it is built. Outside the owning package, only three readers may match the owner's cases:
  1. **Whole-stage translator**: consumes an entire stage output and translates every variant into its own types via an exhaustive match with no catch-all.
  2. **Verdict caller**: branches on outcomes of a verdict.
  3. **Type-fixed value reader**: reads a public data enum when the static type of the held term fixes the valid variant; matches that single variant directly without prior probing and returns its own error on every other variant (never `false`, a default, or a skip). When the held term's type is optional, it matches two variants: the absent variant (producing the absent value) and the variant fixed by the inner type.
  Turning a reader's match into a per-case trait, visitor, or restating accessor only moves the decision and is not a fix. Inside the owning package, match at the single site where an answer varies per case (nesting shared-behavior variants into a sub-enum when most variants share an answer), or in a stateful recursive walk.
- Pass produced values directly to the owner that decides on them and persists the result; do not park values in shared maps or files for later key lookup or relay them across pass-through types without a stated reason.
- Keep raw inputs to derived facts private to the owner and pass the derived type (including macro- or derive-generated parts).
- Format a message to a person once, at the deciding owner, in the words the person reads.

### Errors

- Fallible functions return or raise an error — never an in-band status value callers must inspect, and never an error nested inside an `Ok` payload.
- Functions accept unwrapped domain inputs rather than `Result` or `Option` wrappers to unwrap internally.
- Define one error type per package. Add variants only for failures callers handle distinctly; collapse report-only failures into one message variant, and carry shared metadata (such as remediation hints) as fields.
- Give failures routed uniformly by all callers their own error type in the failing callee, converted once into a single variant of each caller's error.
- Callers matching error text or unwrapping nested library errors indicate a missing variant or field on the callee's error.
- Never mask failures with broad catches, silent defaults, or ignored results.

## Crossings between packages

- Package boundaries hold when either side can change internals without breaking the other. A reader that cross-checks two owners' answers breaks silently when either changes.
- Export high-level domain operations rather than low-level primitives callers must assemble, and avoid adding caller-specific methods per consumer.
- Represent stage outputs read whole by the next stage as a public enum generic over child storage, matched through handles. Use owner-driven walks only for owner-intrinsic queries; do not export cross-package fold or cases traits.
- Translate foreign types into local domain types at the boundary rather than building logic on external types.
- Never pass an owner ID to a reader that resolves it against a store the reader does not hold; a slightly worse interface beats a lookup by ID. An arena-local position (such as a term ID) never leaves its package; external readers reach it through a handle, and where a reader would keep one result per owner entity, the owner memoizes it. Durable identities (file paths, declaration paths) and table-backed identities held by all upper layers (symbols, interned types, AST nodes) may cross packages. Keyed queries confined inside one container are fine.
- Avoid pass-through types, argument-restating structs, and duplicate public paths to the same item.
- Enforce downward-only package dependencies. Never pass values as strings, raw IDs, or dynamic trees — or copy a type — to bypass a dependency rule; relocate the type or revise the layering.
- Build layers as private containers that consume the lower layer as a pure function without forwarding its methods.

## Types

- Prefer slightly longer typed code over untyped code.
- Validate invariants once inside a newtype's constructor so callers never re-check them.
- Generic structural wrappers (such as `Listing<Row, Extra>`) carry no domain meaning.
- Express shared capabilities as a trait/interface, and stateless operations over unowned values as free functions.
- Share value types (such as `Region` or `AccountId`) rather than row shapes; check for existing types before adding new ones.
- Generate closed name-to-behavior sets from a single table definition covering the enum, exhaustive matches, and dispatch.

## Duplication

- Give each concept one type and each rule one home. Variant-for-variant enum conversions and field-for-field struct copies indicate duplicate types.
- Delete superseded code paths in the same change that introduces a new primitive.
- Search for duplicates by structure and usage as well as by name.
- Repeated per-package wrappers around a rule indicate a missing shared primitive on that rule's interface.
- Model what work is done rather than who invokes it; isolate runtime-specific wiring at the runtime boundary and keep one execution path for all task kinds.
- Compose flexible behavior from shared building blocks rather than parallel copies.
- Never hand-edit generated files; use one script for generation and CI verification.
- Never maintain manual copies of changing code structures in docs; read the live source.

## Growth

Runtime and memory cost must scale with change size, not system age:

- Bound all in-memory structures; specify growth shapes (for example, `O(input)`), not arbitrary byte caps.
- Keep persisted records to kilobytes; reference large payloads or command outputs by digest, ID, or path.
- Make reads proportional to what they inspect (no full-store decodes for one field; borrow rather than clone).
- Compact append-only logs or store current state only; paginate growing results; bound captured output to head/tail excerpts; clean up temporary directories and caches on completion; skip unchanged rebuilds.
- Never treat an evicting cache as state: any store read by a decision must be complete and persistent.
- Introduce concurrency only for blocking I/O or subprocesses; route shared-state reads through the state owner.
- Profile realistic inputs to identify allocation sites before optimizing, and verify scaling across two input sizes in a dedicated benchmark suite outside standard unit tests.

## Size and choices

- Categorize line growth into behavior, tests, or machinery using measured counts, and cite line costs of obscure edge cases.
- Give each function a single responsibility.
- Treat lint, suppression, and site counts as regression guards rather than optimization targets; every count can fall while the design stays the same.
- Add a dependency when it replaces hand-written code and cleans up the caller; never add one for a single function.
- When complexity is tied, choose the clearer option and match surrounding field naming.
- Delete dead code and unreferenced fallbacks (after checking test doubles).
- Keep refactors free of behavior changes.

## Comments and docs

- Keep code comments to one short sentence explaining non-obvious intent, never file history. Delete comments made redundant by types, and flag comments that guard invariants manually (such as `"only constructed in X"`).
- Document every public item's purpose.
- Document current behavior only; any mismatch between docs and code is a finding regardless of which side is wrong.

## Tests

- Test only behavior whose failure indicates a real regression: decision points, corner cases, and critical public contracts. Omit implementation-mirroring tests, exhaustive per-variant boilerplate, and bug-fix tests that do not meet this bar; skip committed tests on one-off scripts.
- Test at module or package public boundaries, keeping cross-subsystem end-to-end tests minimal and targeting fast per-change test selection.
- Eliminate invalid states via types and exhaustive matches rather than testing for them.
- Never sleep, poll in loops, induce load, or depend on wall-clock timing in tests; drive time via fake clocks or channels, and run load/performance checks in a separate suite.
- Keep tests order-independent, thread-safe (randomized order by default), and isolated from host state, external processes, locks, user configs, and live services via temp directories and fakes.
- Test what this program sends and parses rather than third-party tool internals, and assert on actual responses rather than socket connection alone.
- Assert through owner methods rather than error strings or single-case accessors, without widening visibility or exporting test-only hooks. A test that needs another package's internals means the design or test boundary is wrong.
- Keep fakes faithful to production contracts. Keep test code smaller than the implementation it tests, and accept any outcome the spec allows. Skip a flaky test with a tracking reference, then make it deterministic or delete it (never retry or serialize it).
