# Updating for a new Rust release

`trier-driver` supports the last three stable Rust releases and `beta`, listed in `STABLE` and `BETA` in [`crates/trier-facts/src/lib.rs`](crates/trier-facts/src/lib.rs). [`driver/build.rs`](driver/build.rs) sets `#[cfg(release = "<major>.<minor>")]` from the active toolchain and rejects unsupported versions. [`driver/src/compat.rs`](driver/src/compat.rs) isolates all `rustc_*` crate imports and release-specific `#[cfg(release = "...")]` items.

When a six-week release promotes `beta` to `<new-stable>` and advances `beta` to `<new-beta>`, run these steps from the repository root:

1. **Update version lists and CI workflows**:
   - In [`crates/trier-facts/src/lib.rs`](crates/trier-facts/src/lib.rs), append `"<new-stable>"` to `STABLE`, remove the oldest entry, and set `BETA` to `"<new-beta>"`.
   - In [`.github/workflows/ci.yml`](.github/workflows/ci.yml), update the `driver` job matrix (`rust`) to drop the oldest release and add `"<new-stable>"` (keep `beta`). Update the `workspace` job toolchain to `<new-stable>`.
   - In [`.github/workflows/review.yml`](.github/workflows/review.yml), update the `review` job toolchain to `<new-stable>`.
2. **Install toolchains**:
   ```sh
   rustup toolchain install <new-stable> beta --component rustc-dev,clippy,rustfmt
   ```
3. **Update `#[cfg]` conditions in [`driver/src/compat.rs`](driver/src/compat.rs)**:
   - Add `release = "<new-beta>"` to every `#[cfg(...)]` attribute that includes `release = "<new-stable>"`.
   - Delete items and `cfg` predicates that apply only to the dropped release.
4. **Build `trier-driver` on `beta`**:
   ```sh
   RUSTC_BOOTSTRAP=trier_driver cargo +beta build --locked --manifest-path driver/Cargo.toml
   ```
   For each compiler API change, remove `release = "<new-beta>"` from the shared `#[cfg]` attribute and add a dedicated `#[cfg(release = "<new-beta>")]` definition in `compat.rs`. If an error occurs outside `compat.rs`, move the compiler call into a helper function or macro in `compat.rs`.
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
   Compare `<file>` against the output from `<new-stable>`.
7. **Run tests and Clippy across all supported toolchains**:
   Run both commands for each release in `STABLE` and for `beta`:
   ```sh
   RUSTC_BOOTSTRAP=trier_driver cargo +<toolchain> test --locked --manifest-path driver/Cargo.toml
   RUSTC_BOOTSTRAP=trier_driver cargo +<toolchain> clippy --locked --manifest-path driver/Cargo.toml --all-targets -- -D warnings
   ```

## Mid-cycle `beta` updates

CI's `driver (beta)` job passes even when a step fails, and shows the failure as an annotation on the run.

If a subsequent `beta` update changes internal compiler APIs before the next stable release, repeat steps 4 and 5 for `<new-beta>`.
