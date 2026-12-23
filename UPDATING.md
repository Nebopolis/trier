# Updating for a new Rust release

`trier-driver` supports the last three stable Rust releases, listed in `STABLE` in [`crates/trier-facts/src/lib.rs`](crates/trier-facts/src/lib.rs), and each later release that is not stable yet, listed in `BETA` beside it. [`driver/build.rs`](driver/build.rs) sets `#[cfg(release = "<major>.<minor>")]` from the active toolchain and rejects unsupported versions. [`driver/src/compat.rs`](driver/src/compat.rs) isolates all `rustc_*` crate imports and release-specific `#[cfg(release = "...")]` items.

Every six weeks the `beta` toolchain moves from `<new-stable>` to `<new-beta>`, and `<new-stable>` is released a few days later. Each event has its own steps, run from the repository root.

## When `beta` moves to `<new-beta>`

CI's `driver (beta)` job passes even when a step fails, and shows the failure as an annotation on the run.

1. **Update the version list**: append `"<new-beta>"` to `BETA`.
2. **Install toolchains**: `beta`, and the last `beta` of `<new-stable>`, which rustup names by its date:
   ```sh
   rustup toolchain install beta beta-<date> --component rustc-dev,clippy,rustfmt
   ```
3. **Update `#[cfg]` conditions in [`driver/src/compat.rs`](driver/src/compat.rs)**: add `release = "<new-beta>"` to every `#[cfg(...)]` attribute that includes `release = "<new-stable>"`.
4. **Build `trier-driver` on `beta`**:
   ```sh
   RUSTC_BOOTSTRAP=trier_driver cargo +beta build --locked --manifest-path driver/Cargo.toml
   ```
   For each compiler API change, remove `release = "<new-beta>"` from the shared `#[cfg]` attribute and add a dedicated `#[cfg(release = "<new-beta>")]` definition in `compat.rs`. If an error occurs outside `compat.rs`, move the compiler call into a helper function or macro in `compat.rs`. Read the changed item in the toolchain's `lib/rustlib/rustc-src`, since a renamed field can also hold something else.
5. **Run the fixture test on `beta`**:
   ```sh
   RUSTC_BOOTSTRAP=trier_driver cargo +beta test --locked --manifest-path driver/Cargo.toml
   ```
   Fixture counts must remain identical across all supported releases. If `beta` produces different counts, adjust the `<new-beta>` implementation in `compat.rs` to record the same facts.
6. **Verify `cargo trier count` from the working tree**:
   `cargo-trier` runs `trier-driver-<commit>-<release>-<rustc-short-sha>` from its own binary directory and otherwise builds from the remote repository. Install both local binaries into a scratch `<root>` and stage the driver under that filename:
   ```sh
   cargo +beta install --locked --path crates/cargo-trier --root <root>
   RUSTC_BOOTSTRAP=trier_driver cargo +beta install --locked --path driver --root <root>
   release=$(rustc +beta -vV | sed -n 's/^release: //p')
   hash=$(rustc +beta -vV | sed -n 's/^commit-hash: \(.........\).*/\1/p')
   target="<root>/bin/trier-driver-$(git rev-parse HEAD)-$release-$hash"
   cp <root>/bin/trier-driver "$target.tmp" && mv "$target.tmp" "$target"
   RUSTUP_TOOLCHAIN=beta <root>/bin/cargo-trier trier count --out <file>
   ```
   Compare `<file>` against the output from the newest release in `STABLE`.
7. **Run tests and Clippy across all supported toolchains**:
   Run both commands for each release in `STABLE` and `BETA`:
   ```sh
   RUSTC_BOOTSTRAP=trier_driver cargo +<toolchain> test --locked --manifest-path driver/Cargo.toml
   RUSTC_BOOTSTRAP=trier_driver cargo +<toolchain> clippy --locked --manifest-path driver/Cargo.toml --all-targets -- -D warnings
   ```

If a later `beta` update changes internal compiler APIs before `<new-beta>` is stable, repeat steps 4 and 5.

## When `<new-stable>` is released

1. **Update the version lists**: move `"<new-stable>"` from `BETA` to the end of `STABLE`, and remove the oldest entry of `STABLE`.
2. **Update CI workflows**:
   - In [`.github/workflows/ci.yml`](.github/workflows/ci.yml), update the `driver` job matrix (`rust`) to drop the oldest release and add `"<new-stable>"` (keep `beta`). Update the `workspace` job toolchain to `<new-stable>`.
   - In [`.github/workflows/review.yml`](.github/workflows/review.yml), update the `review` job toolchain to `<new-stable>`.
3. **Drop the oldest release from [`driver/src/compat.rs`](driver/src/compat.rs)**: delete the items and `cfg` predicates that apply only to it.
4. **Install `<new-stable>`** as in step 2 above, and run step 7 above.
