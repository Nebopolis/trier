//! The built-in fixture counted with the driver this build made, by `cargo trier count` built from the same tree.

use std::path::Path;
use std::process::{Command, Stdio};

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the test builds and runs cargo trier count from outside the tool"
)]
fn the_fixture_holds_its_counts_with_this_driver() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let tool = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tool");
    let built = Command::new("cargo")
        .current_dir(&root)
        .args(["build", "--locked", "--bin", "cargo-trier", "--target-dir"])
        .arg(&tool)
        // The driver's build setting would otherwise reach the tool's build and change its fingerprint.
        .env_remove("RUSTC_BOOTSTRAP")
        .status()
        .unwrap();
    assert!(built.success(), "cargo build cargo-trier: {built}");
    let cargo_trier = tool.join("debug").join("cargo-trier");
    let printed = Command::new("rustc")
        .current_dir(&root)
        .arg("-vV")
        .output()
        .unwrap();
    assert!(printed.status.success(), "rustc -vV: {}", printed.status);
    let compiler: trier_facts::Compiler =
        String::from_utf8(printed.stdout).unwrap().parse().unwrap();
    // Both come from one tree, so the driver beside the tool is of the tool's commit and nothing installs.
    let installed = trier_facts::Commit::built().driver_beside(&cargo_trier, &compiler);
    // Renamed into place, as the tool installs, so an earlier run's linked bytes stay as they were.
    let staged = installed.with_file_name(format!("trier-driver.{}", std::process::id()));
    std::fs::copy(env!("CARGO_BIN_EXE_trier-driver"), &staged).unwrap();
    std::fs::rename(&staged, &installed).unwrap();
    let status = Command::new(&cargo_trier)
        .current_dir(&root)
        .args(["trier", "count", "crates/trier/fixture-outside"])
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "cargo trier count: {status}");
}
