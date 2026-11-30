//! Links the driver against this toolchain's compiler: the sysroot's library folder on the search path and in the binary's run path. Sets the cfg `release` to the toolchain's release, which picks the arms of `src/compat.rs`, and fails the build on a release outside [`trier_facts::releases`].

use std::io::Read as _;
use std::process::{Command, Stdio};

/// The most bytes of `rustc --print sysroot` read: one path.
const PRINTED: u64 = 4096;

#[expect(
    clippy::disallowed_methods,
    reason = "the build script asks rustc for its sysroot, outside the tool"
)]
fn main() {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    match sysroot(Command::new(rustc).args(["--print", "sysroot"])) {
        Ok(sysroot) => {
            println!("cargo:rustc-link-search=native={sysroot}/lib");
            println!("cargo:rustc-link-arg=-Wl,-rpath,{sysroot}/lib");
        }
        Err(error) => println!("cargo::warning=the toolchain's sysroot did not read: {error}"),
    }
    let values: Vec<String> = trier_facts::releases()
        .map(|release| format!("\"{release}\""))
        .collect();
    println!(
        "cargo::rustc-check-cfg=cfg(release, values({}))",
        values.join(", ")
    );
    println!("cargo::rerun-if-changed=build.rs");
    match release() {
        Ok(release) => println!("cargo::rustc-cfg=release=\"{release}\""),
        Err(error) => println!("cargo::error={error}"),
    }
}

/// The toolchain's release, once it is one the driver builds on.
fn release() -> Result<&'static str, String> {
    let version = rustc_version::version()
        .map_err(|error| format!("the toolchain's version did not read: {error}"))?;
    let release = format!("{}.{}", version.major, version.minor);
    trier_facts::releases()
        .find(|supported| *supported == release)
        .ok_or_else(|| {
            format!(
                "trier's driver does not build on Rust {version}: build it on a toolchain of {}",
                trier_facts::toolchains(),
            )
        })
}

/// The path `rustc` prints, as text.
fn sysroot(rustc: &mut Command) -> std::io::Result<String> {
    let mut child = rustc.stdout(Stdio::piped()).spawn()?;
    let mut printed = String::new();
    if let Some(stdout) = child.stdout.take() {
        stdout.take(PRINTED).read_to_string(&mut printed)?;
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(std::io::Error::other(format!("rustc ended with {status}")));
    }
    Ok(printed.trim().to_owned())
}
