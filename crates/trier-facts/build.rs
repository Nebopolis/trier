//! Reads the commit this build is from, git's `HEAD` in the crate's checkout, into `TRIER_COMMIT`, and reruns when `HEAD` moves.

use std::process::Command;

/// The paths git keeps `HEAD` in, each as `git rev-parse --git-path` names it.
const HEAD_PATHS: [&str; 3] = ["HEAD", "logs/HEAD", "packed-refs"];

fn main() {
    match commit() {
        Ok(commit) => println!("cargo::rustc-env=TRIER_COMMIT={commit}"),
        Err(error) => println!(
            "cargo::error=trier builds only from a git checkout, to know its commit: {error}"
        ),
    }
    println!("cargo::rerun-if-changed=build.rs");
    let branch = git(&["symbolic-ref", "-q", "HEAD"]).ok();
    for path in HEAD_PATHS.into_iter().chain(branch.as_deref()) {
        if let Ok(named) = git(&["rev-parse", "--git-path", path]) {
            // The script runs in the manifest's folder, where git printed the path from.
            if std::path::Path::new(&named).exists() {
                println!("cargo::rerun-if-changed={named}");
            }
        }
    }
}

/// The checkout's `HEAD` commit.
fn commit() -> Result<String, String> {
    let commit = git(&["rev-parse", "HEAD"])?;
    let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if commit.len() == 40 && commit.bytes().all(hex) {
        Ok(commit)
    } else {
        Err(format!(
            "git printed {commit:?} for HEAD, not 40 lowercase hex digits"
        ))
    }
}

/// What git prints for `args` in the crate's folder, without its final newline.
#[expect(
    clippy::disallowed_methods,
    reason = "the build script asks git for its commit, outside the tool"
)]
fn git(args: &[&str]) -> Result<String, String> {
    let folder = std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| ".".into());
    let output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .output()
        .map_err(|error| format!("git did not run: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {} ended with {}: {}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned())
}
