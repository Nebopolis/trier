//! trier's rustc driver, run by cargo as both `RUSTC_WRAPPER` and `RUSTC_WORKSPACE_WRAPPER`: it compiles each member crate as rustc does, runs every other crate's compile through the compiler cache `TRIER_CACHE` names or through rustc, and after analysis writes the crate's [`trier_facts::CrateFacts`] to [`trier_facts::CrateFacts::file`], in a folder beside the compile's metadata that is named for the driver's build. Given only [`trier_facts::COMMIT_ARG`], it prints the commit it was built from.
//!
//! It reads only what is compiled into it, the checkout's top from `TRIER_ROOT`, the listed traits from `TRIER_TRAITS`, and the `clippy.toml` clippy reads for the crate. These go into the compile's dep-info, with `CLIPPY_CONF_DIR` and `TRIER_LISTS`, the list of every `clippy.toml` the members read, so cargo's fingerprint covers every input of the facts.

#![feature(rustc_private)]

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use compat::middle::ty::TyCtxt;
use compat::session::EarlyDiagCtxt;
use compat::span::Symbol;

/// The compiler's crates, and the arms of each place where the supported releases differ.
mod compat;
/// The facts builder and its places.
mod facts;
/// The crate's items, their raw forms and the trait items its impls implement.
mod items;
/// The lists the driver follows: `clippy.toml`'s entries and the panicking items compiled in.
mod lists;
/// The crate's `allow` and `expect` attributes, read from its syntax tree before the compiler lowers it. From 1.102 lowering keeps a renamed lint's new name only, and drops a lint whose tool is not running, such as each of clippy's.
mod switch_offs;
/// The walk of the crate's bodies and signatures: references, sites and panics.
mod walk;

/// The value of the environment variable `name`, which goes into the compile's dep-info, so cargo reruns the driver when it changes.
fn read_env(sess: &compat::session::Session, name: &str) -> Option<OsString> {
    let value = std::env::var_os(name);
    sess.env_depinfo.lock().insert((
        Symbol::intern(name),
        (value.as_ref()).map(|value| Symbol::intern(&value.to_string_lossy())),
    ));
    value
}

/// The driver's callbacks: its inputs, read once the session exists, and what it reads before lowering.
struct Driver {
    /// The checkout's top.
    root: Option<PathBuf>,
    /// The `clippy.toml` nearest the crate.
    clippy: Option<PathBuf>,
    /// The listed trait paths, one per line; none listed when the variable is unset.
    traits: String,
    /// The crate's `allow` and `expect` attributes.
    switch_offs: Vec<switch_offs::SwitchOffAttr>,
}

impl compat::driver::Callbacks for Driver {
    fn after_crate_root_parsing(
        &mut self,
        compiler: &compat::interface::interface::Compiler,
        _krate: &mut compat::ast::Crate,
    ) -> compat::driver::Compilation {
        let sess = &compiler.sess;
        self.root = read_env(sess, trier_facts::ROOT_VAR).map(PathBuf::from);
        let conf_dir = read_env(sess, trier_facts::CONF_DIR_VAR).map(PathBuf::from);
        self.traits = (read_env(sess, trier_facts::TRAITS_VAR))
            .map_or_else(String::new, |traits| traits.to_string_lossy().into_owned());
        // The lists of every member are named here, so a `clippy.toml` added where none was reruns the driver.
        read_env(sess, trier_facts::LISTS_VAR);
        let crate_dir = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
        self.clippy = crate_dir
            .and_then(|crate_dir| trier_facts::clippy_toml(conf_dir.as_deref(), &crate_dir));
        if let Some(clippy) = &self.clippy {
            sess.file_depinfo
                .lock()
                .insert(Symbol::intern(&clippy.display().to_string()));
        }
        compat::driver::Compilation::Continue
    }

    fn after_expansion(
        &mut self,
        _compiler: &compat::interface::interface::Compiler,
        tcx: TyCtxt<'_>,
    ) -> compat::driver::Compilation {
        self.switch_offs = switch_offs::read(tcx);
        compat::driver::Compilation::Continue
    }

    fn after_analysis(
        &mut self,
        _compiler: &compat::interface::interface::Compiler,
        tcx: TyCtxt<'_>,
    ) -> compat::driver::Compilation {
        if let Some(root) = &self.root {
            let switch_offs = std::mem::take(&mut self.switch_offs);
            write(tcx, root, self.clippy.as_deref(), &self.traits, switch_offs);
        }
        compat::driver::Compilation::Continue
    }
}

/// Gathers the crate's facts and writes them in the folder for this driver's build beside the compile's metadata; a failure to write fails the compile.
fn write(
    tcx: TyCtxt<'_>,
    root: &Path,
    clippy: Option<&Path>,
    traits: &str,
    switch_offs: Vec<switch_offs::SwitchOffAttr>,
) {
    let outputs = tcx.output_filenames(());
    let compat::session::config::OutFileName::Real(metadata) =
        compat::session::output::filename_for_metadata(tcx.sess, outputs)
    else {
        return;
    };
    let written = own_id().and_then(|id| Ok((id, lists::Lists::read(tcx, clippy, traits)?)));
    let written = written.and_then(|(id, lists)| {
        let mut facts = facts::Builder::new(tcx, root, lists);
        items::gather(&mut facts);
        switch_offs::record(&mut facts, switch_offs);
        walk::walk(&mut facts);
        let path = trier_facts::CrateFacts::file(id, &metadata);
        (facts.built.write(&path)).map_err(|error| Fault(format!("{}: {error}", path.display())))
    });
    if let Err(fault) = written {
        tcx.dcx().fatal(format!("trier-driver: {fault}"));
    }
}

/// The driver's build id, which [`trier_facts::BuildId::of_link`] reads from the folder its binary is in.
///
/// # Errors
/// The driver's path cannot be read, or its folder's name is not a build's id.
fn own_id() -> Result<trier_facts::BuildId, Fault> {
    let exe = std::env::current_exe()
        .map_err(|error| Fault(format!("the driver's own path: {}", error.kind())))?;
    trier_facts::BuildId::of_link(&exe).map_err(|error| {
        Fault(format!(
            "{}: the folder is {error}; run the driver through a count, which links it into a folder named by its id",
            exe.display(),
        ))
    })
}

/// Why the driver wrote no facts for a compile, with the file it concerns: the driver's one error.
#[derive(Debug)]
struct Fault(String);

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Fault {}

/// Whether `arg` names this binary: cargo runs a member's compile as `<RUSTC_WRAPPER> <RUSTC_WORKSPACE_WRAPPER> <rustc> <args>`, and both wrappers are the driver.
fn names_self(arg: &OsString) -> bool {
    let canonical = |path: &Path| path.canonicalize().ok();
    let own = std::env::current_exe().ok().and_then(|exe| canonical(&exe));
    own.is_some() && own == canonical(Path::new(arg))
}

/// Runs the compile of a crate that is no member as the compiler cache [`trier_facts::CACHE_VAR`] names would, else as its rustc: `rest` is `<rustc> <args>`. Exits with the program's exit code.
#[expect(
    clippy::disallowed_methods,
    reason = "the driver is its own crate and cannot use the tool's run::command"
)]
fn pass_through(rest: &[OsString]) -> ExitCode {
    let cache = std::env::var_os(trier_facts::CACHE_VAR).filter(|cache| !cache.is_empty());
    let (program, args) = match (&cache, rest) {
        (Some(cache), rest) => (cache, rest),
        (None, [rustc, args @ ..]) => (rustc, args),
        (None, []) => return ExitCode::FAILURE,
    };
    match std::process::Command::new(program).args(args).status() {
        Ok(status) => status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from),
        Err(error) => {
            eprintln!(
                "trier-driver: {} did not start: {error}",
                Path::new(program).display()
            );
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let given: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let [arg] = given.as_slice()
        && arg == trier_facts::COMMIT_ARG
    {
        println!("{}", trier_facts::Commit::built());
        return ExitCode::SUCCESS;
    }
    // Not a member's compile: the first argument is the next wrapper or the rustc, not the driver.
    if !given.first().is_some_and(names_self) {
        return pass_through(&given);
    }
    let early_dcx = EarlyDiagCtxt::new(compat::ErrorOutputType::default());
    let mut args = compat::driver::args::raw_args(&early_dcx);
    // The member's compile is `<driver> <driver> <rustc> <args>`: the outer wrapper, then the driver as the inner one, which is the rustc.
    args.drain(1..3.min(args.len()));
    // A count needs no lint verdict, so a site of a denied lint does not stop the facts of the crates that depend on it.
    if !args.iter().any(|arg| arg.starts_with("--cap-lints")) {
        args.push("--cap-lints=warn".to_owned());
    }
    let mut driver = Driver {
        root: None,
        clippy: None,
        traits: String::new(),
        switch_offs: Vec::new(),
    };
    compat::driver::catch_with_exit_code(|| compat::run_compiler(&args, &mut driver))
}
