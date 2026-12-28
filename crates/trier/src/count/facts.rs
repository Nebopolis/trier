use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use std::process::Command;

use cargo_metadata::{Artifact, Package, PackageName, TargetKind};
use sha2::Digest as _;
use toml_edit::Document;
use trier_facts::{
    BuildId, COMMIT_ARG, CONF_DIR_VAR, CasesTrait, Commit, Compile, Constructor, CrateFacts,
    CrateName, DRIVER_BIN, DefPath, toolchains,
};
use trier_run::checkout::Workspace;
use trier_run::fault::{Fault, Fix, Requirement};
use trier_run::run::{self, ALL_TARGETS, JSON, Program, Reader, Runs, Verbose, WHOLE_WORKSPACE};

use super::manifest::Manifest;
use super::{Layering, Traits};

/// The id of the build whose binary is the file at `path`: its SHA-256.
pub(super) fn digest(path: &Path) -> Result<BuildId, Fault> {
    let bytes = std::fs::read(path).map_err(Fault::io(path))?;
    Ok(BuildId::from(<[u8; 32]>::from(sha2::Sha256::digest(bytes))))
}

/// The id of the pair of the tool's build `tool` and the driver's build `driver`: the SHA-256 of the two ids, written one after the other.
pub(super) fn paired(tool: BuildId, driver: BuildId) -> BuildId {
    let digest = sha2::Sha256::digest(format!("{tool}{driver}"));
    BuildId::from(<[u8; 32]>::from(digest))
}

/// The repository that holds this program's commit, which the driver is built from.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The driver, installed beside the program that runs it, built from this program's commit against this toolchain's compiler, of a release in [`trier_facts::releases`]: the program builds and installs it itself, so a person installs only a toolchain the driver builds on, gives git access to the repository that holds the commit, and keeps the program's folder writable.
#[derive(Debug, Clone, Copy)]
pub struct DriverInstall;

/// The one driver this program runs.
pub const DRIVER: DriverInstall = DriverInstall;

impl Requirement for DriverInstall {
    fn fix(&self) -> Cow<'static, str> {
        Cow::Owned(format!(
            "run with a toolchain that has the `rustc-dev` component, of {}, with git access to {}, which must hold this program's commit {}, and with the folder of this program writable: the program builds its driver from there and installs it beside itself",
            toolchains(),
            REPOSITORY,
            Commit::built(),
        ))
    }
}

/// This program's path, with the fix of a fixture whose counts drift under its driver, which the caller words. The driver is the file beside the program that [`Commit::driver_beside`] names for the commit and a compiler.
#[derive(Debug, Clone)]
pub struct Installed {
    program: PathBuf,
    fixture: Fix,
}

impl Installed {
    /// This program's path, for the driver beside it, whose fixture's counts the fix of `fixture` makes hold.
    ///
    /// # Errors
    /// The system does not name this program's file.
    pub fn find(fixture: &dyn Requirement) -> Result<Installed, Fault> {
        Ok(Installed {
            program: run::this_program()?,
            fixture: Fix::of(fixture),
        })
    }

    /// The driver of `toolchain`'s compiler, once it prints [`Commit::built`] for [`COMMIT_ARG`] and `toolchain`'s answer for `rustc -vV` in the folder of `runs`; when it is missing, from another commit or for another compiler, first the driver of this commit, built with cargo in that folder and installed in its place.
    ///
    /// # Errors
    /// The driver does not build, or the one built does not fit; the fault names the toolchains it builds on. The built driver cannot be copied beside this program, whose folder must be writable.
    pub fn fitting(&self, runs: &mut Runs<'_>, toolchain: &Verbose) -> Result<Fitting, Fault> {
        let folder = runs.folder();
        let file = Commit::built().driver_beside(&self.program, toolchain.compiler());
        if Self::answers(&file, &folder, toolchain).is_err() {
            Self::install(&file, runs)?;
            Self::answers(&file, &folder, toolchain)
                .map_err(|fault| Fault::unmet(&DRIVER, fault))?;
        }
        Ok(Fitting {
            file,
            fixture: self.fixture.clone(),
        })
    }

    /// Nothing when the driver at `file` prints this program's commit and the answer of `toolchain` for `rustc -vV`, run as a member compile is, with the driver's own path before rustc's, which the driver drops.
    ///
    /// # Errors
    /// The driver is not there, does not run, or is of another commit or for another compiler.
    fn answers(file: &Path, folder: &Path, toolchain: &Verbose) -> Result<(), Fault> {
        let path = file.display();
        let driver = Program::at(
            file.to_path_buf(),
            format!("the driver at {path}"),
            format!("the driver is not at {path}"),
            &DRIVER,
        );
        let commit = run::ask(&driver, [COMMIT_ARG], folder, None, |printed| {
            printed.trim().parse::<Commit>().ok()
        })?;
        if commit != Commit::built() {
            return Err(Fault::new(format!(
                "the driver at {path} is of commit {commit}, not {}",
                Commit::built()
            )));
        }
        run::ask(
            &driver,
            [file.as_os_str(), "rustc".as_ref(), "-vV".as_ref()],
            folder,
            Some(&DRIVER),
            Verbose::read,
        )?
        .fits(toolchain, &DRIVER)
    }

    /// Builds the driver of this program's commit with cargo in the folder of `runs` and installs it in place of `file`, which a count running the old file keeps.
    ///
    /// # Errors
    /// The driver does not build, or the file cannot be replaced.
    fn install(file: &Path, runs: &mut Runs<'_>) -> Result<(), Fault> {
        let commit = Commit::built();
        let root = (runs.scratch("install")).join(file.file_name().unwrap_or_default());
        let name = format!(
            "the driver of trier {commit} (built from {REPOSITORY} into {}, which takes minutes)",
            file.display()
        );
        let mut cargo = runs.cargo();
        cargo
            .env("RUSTC_BOOTSTRAP", "trier_driver")
            .args(["install", "--locked", "--force", "--git", REPOSITORY])
            .args([DRIVER_BIN, "--rev"])
            .arg(commit.to_string())
            .arg("--root")
            .arg(&root);
        let installed = (runs.run(&name, cargo, &mut ()))
            .map_err(|fault| Fault::unmet(&DRIVER, fault))
            .and_then(|()| {
                let staged = file.with_file_name(format!("{DRIVER_BIN}.{}", std::process::id()));
                std::fs::copy(root.join("bin").join(DRIVER_BIN), &staged)
                    .and_then(|_| std::fs::rename(&staged, file))
                    .map_err(|error| {
                        // A failed copy or rename leaves its staged file behind, which only this process names.
                        std::fs::remove_file(&staged).ok();
                        Fault::unmet(&DRIVER, Fault::io(file)(error))
                    })
            });
        // The root holds a copy of the driver and cargo's records, which the install is done with.
        let removed = match std::fs::remove_dir_all(&root) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(Fault::io(&root)(error))
            }
            _ => Ok(()),
        };
        installed.and(removed)
    }
}

/// An installed driver's file, once it fits a toolchain, with the fix of its fixture's counts.
#[derive(Debug, Clone)]
pub struct Fitting {
    file: PathBuf,
    fixture: Fix,
}

impl Fitting {
    /// The driver linked into [`BuildId::link_folder`] of the SHA-256 of its bytes under `scratch`, by its own file name, so cargo, which fingerprints a wrapper's path and not its bytes, reruns it when it changes. The bytes hashed are the bytes linked: the file is staged in `scratch`, hashed there, and renamed into place, so a later install of the file that replaces it by rename cannot change them; a write in place into the file would.
    pub(super) fn linked(self, scratch: &Path) -> Result<Driver, Fault> {
        let Fitting { file, fixture } = self;
        let drivers = scratch.join("driver");
        let staged = drivers.join(format!("{DRIVER_BIN}.{}", std::process::id()));
        std::fs::create_dir_all(&drivers).map_err(Fault::io(&drivers))?;
        let placed = Self::stage(&file, &staged).and_then(|()| {
            let id = digest(&staged)?;
            let folder = id.link_folder(scratch);
            let path = folder.join(file.file_name().unwrap_or_default());
            std::fs::create_dir_all(&folder).map_err(Fault::io(&folder))?;
            if path.is_file() {
                std::fs::remove_file(&staged).map_err(Fault::io(&staged))?;
            } else {
                std::fs::rename(&staged, &path).map_err(Fault::io(&path))?;
            }
            Ok(Driver { path, id, fixture })
        });
        if placed.is_err() {
            std::fs::remove_file(&staged).ok();
        }
        placed
    }

    /// `file` hard-linked at `staged`, or copied there when it cannot be linked, with no file of an earlier run in the way.
    fn stage(file: &Path, staged: &Path) -> Result<(), Fault> {
        std::fs::remove_file(staged).ok();
        if std::fs::hard_link(file, staged).is_err() {
            std::fs::copy(file, staged).map_err(Fault::io(staged))?;
        }
        Ok(())
    }
}

impl fmt::Display for Fitting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.file.display())
    }
}

/// The driver's linked file, its build's id, and the fix of its fixture's counts.
pub(super) struct Driver {
    path: PathBuf,
    pub(super) id: BuildId,
    pub(super) fixture: Fix,
}

/// How a compile's target is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    /// A library or a proc macro.
    Lib,
    /// A binary or an example.
    Bin,
    /// A test or bench target.
    Test,
}

/// How a target of `kinds` is built, none for a build script.
fn sort(kinds: &[TargetKind]) -> Option<Sort> {
    if kinds.contains(&TargetKind::CustomBuild) {
        None
    } else if kinds
        .iter()
        .any(|kind| matches!(kind, TargetKind::Test | TargetKind::Bench))
    {
        Some(Sort::Test)
    } else if kinds
        .iter()
        .any(|kind| matches!(kind, TargetKind::Bin | TargetKind::Example))
    {
        Some(Sort::Bin)
    } else {
        Some(Sort::Lib)
    }
}

/// One member compile and its facts.
pub(super) struct Compiled {
    /// Its package's crate name.
    pub(super) krate: CrateName,
    pub(super) sort: Sort,
    pub(super) facts: CrateFacts,
}

impl Compiled {
    /// Whether this is a library's shipping compile, whose items other crates name.
    pub(super) fn is_lib(&self) -> bool {
        self.sort == Sort::Lib && self.facts.compile == Compile::Prod
    }

    /// Whether this compile ships: no `--test` build, and no test or bench target.
    pub(super) fn ships(&self) -> bool {
        self.sort != Sort::Test && self.facts.compile == Compile::Prod
    }

    /// The cases traits that the checkout wrote in a library's shipping compile: the one answer to which count, for the measures and the kinds.
    pub(super) fn cases_traits(&self) -> impl Iterator<Item = &CasesTrait> {
        (self.facts.cases_traits.iter()).filter(|found| self.is_lib() && found.origin.by_checkout())
    }

    /// The constructors around hidden parts that the checkout wrote in a shipping compile.
    pub(super) fn constructors(&self) -> impl Iterator<Item = &Constructor> {
        (self.facts.constructors.iter()).filter(|found| self.ships() && found.origin.by_checkout())
    }
}

/// What the measures count over: each member compile's facts, each member's manifest and layer, and the traits the settings list.
pub(super) struct Gathered<'l> {
    pub(super) compiles: Vec<Compiled>,
    pub(super) manifests: Vec<Manifest>,
    pub(super) layers: Layers<'l>,
    pub(super) traits: Traits,
}

impl<'l> Gathered<'l> {
    /// Nothing gathered yet, with the traits `traits` lists and the caller's `layers`.
    pub(super) fn new(traits: Traits, layers: Option<&'l dyn Layering>) -> Gathered<'l> {
        Gathered {
            compiles: Vec::new(),
            manifests: Vec::new(),
            layers: Layers {
                answer: layers,
                members: BTreeMap::new(),
            },
            traits,
        }
    }

    /// Each listed trait path that names no trait any compile sees, so it checks nothing.
    pub(super) fn unseen_traits(&self) -> Vec<DefPath> {
        let seen: BTreeSet<&DefPath> = (self.compiles.iter())
            .flat_map(|compiled| &compiled.facts.traits)
            .collect();
        (self.traits.paths().into_iter())
            .filter(|path| !seen.contains(path))
            .cloned()
            .collect()
    }
}

/// Each member crate's package and workspace, and the caller's answer to which share a layer; none share one when the caller gives no answer.
pub(super) struct Layers<'l> {
    answer: Option<&'l dyn Layering>,
    members: BTreeMap<CrateName, (PackageName, Workspace)>,
}

impl Layers<'_> {
    /// Records each member of `runs`.
    pub(super) fn place(&mut self, runs: &Runs<'_>) {
        for package in runs.members().iter() {
            let member = (package.name.clone(), runs.workspace().clone());
            (self.members).insert(CrateName::from(package.name.as_str()), member);
        }
    }

    /// Whether the crates `one` and `other` are in one layer.
    pub(super) fn share(&self, one: &CrateName, other: &CrateName) -> bool {
        let member = |krate| {
            self.members
                .get(krate)
                .map(|(name, workspace)| (name, workspace))
        };
        match (self.answer, member(one), member(other)) {
            (Some(answer), Some(one), Some(other)) => answer.share(one, other),
            _ => false,
        }
    }
}

/// Where the lookup of each crate's `clippy.toml` starts, for clippy and the driver alike.
#[derive(Debug, Clone)]
pub(crate) enum Lookup {
    /// Where clippy's starts: `CLIPPY_CONF_DIR` when the caller sets it, else the crate's folder.
    AsClippy,
    /// The crate's folder, whatever the caller sets.
    Crate,
    /// This folder, which holds the lists to apply from outside the checkout.
    In(PathBuf),
}

impl Lookup {
    /// The value of [`CONF_DIR_VAR`] that clippy and the driver run with; none to run with it unset.
    fn conf_dir(&self) -> Option<PathBuf> {
        match self {
            Lookup::AsClippy => std::env::var_os(CONF_DIR_VAR).map(PathBuf::from),
            Lookup::Crate => None,
            Lookup::In(folder) => Some(folder.clone()),
        }
    }

    /// Sets [`CONF_DIR_VAR`] of `cargo` so clippy and the driver start their lookup where this says.
    pub(crate) fn conf_dir_of<'c>(&self, cargo: &'c mut Command) -> &'c mut Command {
        match self.conf_dir() {
            Some(folder) => cargo.env(CONF_DIR_VAR, folder),
            None => cargo.env_remove(CONF_DIR_VAR),
        }
    }

    /// The `clippy.toml` each crate whose folder is in `folders` reads, each once. A count names them in [`trier_facts::LISTS_VAR`].
    pub(crate) fn lists<'f>(
        &self,
        folders: impl IntoIterator<Item = &'f Path>,
    ) -> BTreeSet<PathBuf> {
        let conf_dir = self.conf_dir();
        (folders.into_iter())
            .filter_map(|folder| trier_facts::clippy_toml(conf_dir.as_deref(), folder))
            .collect()
    }
}

/// The facts file of each member compile cargo built, once each, with its crate and how it is built.
struct FactsFiles {
    /// The build of the driver the compiles run, which names the folder of their facts.
    build: BuildId,
    seen: BTreeSet<PathBuf>,
    facts: Vec<(CrateName, Sort, PathBuf)>,
}

impl Reader for FactsFiles {
    fn artifact(&mut self, artifact: &Artifact, member: &Package) {
        if let Some(sort) = sort(&artifact.target.kind)
            && let Some(file) = artifact.filenames.first()
        {
            let facts = CrateFacts::file(self.build, file.as_std_path());
            if self.seen.insert(facts.clone()) {
                let krate = CrateName::from(member.name.as_str());
                self.facts.push((krate, sort, facts));
            }
        }
    }
}

/// The program that the line `printed` of `cargo config get --show-origin build.rustc-wrapper` names. As in cargo, a path that is not absolute starts at the folder that holds the config file's own folder, and a bare name is looked up on `PATH`.
fn configured_cache(printed: &str) -> Option<OsString> {
    let (_, origin) = printed.trim_end().rsplit_once(" # ")?;
    let config: Document<&str> = Document::parse(printed).ok()?;
    let named = config.get("build")?.get("rustc-wrapper")?.as_str()?;
    if !named.contains('/') {
        return Some(named.into());
    }
    let start = Path::new(origin).parent()?.parent()?;
    Some(start.join(named).into())
}

/// The compiler cache cargo is set to use for the workspace in `folder`: `RUSTC_WRAPPER` when set and not empty, else `CARGO_BUILD_RUSTC_WRAPPER`, else `build.rustc-wrapper` of cargo's config. Empty when none is set.
fn cache(folder: &Path) -> OsString {
    for name in ["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER"] {
        if let Some(set) = std::env::var_os(name)
            && !set.is_empty()
        {
            return set;
        }
    }
    // Stable cargo has no `config get`; the bootstrap variable lets it run.
    let configured = run::ask_with(
        &run::cargo(),
        [
            "-Zunstable-options",
            "config",
            "get",
            "--show-origin",
            "build.rustc-wrapper",
        ],
        &[("RUSTC_BOOTSTRAP", "1")],
        folder,
        None,
        configured_cache,
    );
    // A key that is not set is a failure of the command, and means no cache.
    configured.unwrap_or_default()
}

/// The facts of every member compile of the workspace of `runs`, from `cargo check` with the driver as the members' compiler, `lookup` for its lists and the traits `into` lists, and the members' manifests.
pub(super) fn gather(
    runs: &mut Runs<'_>,
    lookup: &Lookup,
    driver: &Driver,
    into: &mut Gathered<'_>,
) -> Result<(), Fault> {
    let inherited = Manifest::workspace_allowed(runs.root(), &runs.folder().join("Cargo.toml"))?;
    for package in runs.members().iter() {
        into.manifests.push(Manifest::read(
            runs.root(),
            package.manifest_path.as_std_path(),
            CrateName::from(package.name.as_str()),
            &inherited,
        )?);
    }
    let mut named = OsString::new();
    for list in lookup.lists(runs.members().folders()) {
        named.push(list.as_os_str());
        named.push("\n");
    }
    let trait_lines: Vec<String> = (into.traits.paths().into_iter())
        .map(ToString::to_string)
        .collect();
    let mut check = runs.cargo();
    (lookup.conf_dir_of(&mut check))
        .arg("check")
        .args(WHOLE_WORKSPACE)
        .args([ALL_TARGETS, JSON])
        .env("RUSTC_WORKSPACE_WRAPPER", &driver.path)
        // Members bypass the compiler cache, whose hit would skip the driver and leave no facts. The driver runs the cache for every other crate.
        .env("RUSTC_WRAPPER", &driver.path)
        .env(trier_facts::CACHE_VAR, cache(&runs.folder()))
        .env(trier_facts::ROOT_VAR, runs.root())
        .env(trier_facts::LISTS_VAR, named)
        .env(trier_facts::TRAITS_VAR, trait_lines.join("\n"));
    let mut found = FactsFiles {
        build: driver.id,
        seen: BTreeSet::new(),
        facts: Vec::new(),
    };
    let name = format!("{} facts", runs.folder().display());
    runs.run(&name, check, &mut found)?;
    for (krate, sort, path) in found.facts {
        let facts = CrateFacts::read(&path).map_err(|error| {
            Fault::new(format!(
                "{} did not read as the facts this driver build writes: {error}",
                path.display()
            ))
        })?;
        into.compiles.push(Compiled { krate, sort, facts });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::configured_cache;

    #[test]
    fn a_relative_cache_starts_above_the_folder_of_its_config() {
        for (named, found) in [
            (".cargo/bin/kache", "/home/a/.cargo/bin/kache"),
            ("/opt/kache", "/opt/kache"),
            ("kache", "kache"),
        ] {
            let printed =
                format!("build.rustc-wrapper = \"{named}\" # /home/a/.cargo/kache.toml\n");
            assert_eq!(configured_cache(&printed), Some(found.into()));
        }
    }
}
