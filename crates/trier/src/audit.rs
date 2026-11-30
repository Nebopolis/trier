//! The audit: clippy with the template's lint levels and disallowed lists applied from outside the repository, or its own where it carries them, and every measure's sites, under the paths asked for. It changes no file outside the build folder, except the driver of this program's commit that it installs beside the program when none fits.

use std::path::{Path, PathBuf};

use trier_facts::DefPath;
use trier_run::checkout::{Within, Workspace};
use trier_run::fault::Fault;
use trier_run::report::{Compiler, Finding, Severity, Site};
use trier_run::run::{CLIPPY, Found, Runs, Toolchain};

use crate::count::facts::Lookup;
use crate::count::{Counter, Selection};
use crate::lints::{LintTable, Rules};
use crate::report::{Check, Kind};
use crate::templates;

/// A note of where the audit took its levels or lists from.
fn source(path: &Path, said: &str) -> Finding<Check> {
    Finding::new(
        Check::from(Kind::Audit),
        Severity::Note,
        Some(Site::file(path)),
        said,
    )
}

/// Where the crates of the workspace of `runs` look up their disallowed lists, and the note of where the lists come from: the repository's own `clippy.toml` in the workspace's folder or above it, so each crate reads its nearest, else the built-in template, written into the workspace's build folder, which overrides the members' own.
fn lists(runs: &Runs<'_>) -> Result<(Lookup, Finding<Check>), Fault> {
    let root = runs.root();
    let workspace = runs.workspace();
    if let Some(own) = own_clippy(root, workspace) {
        let said = format!(
            "disallowed lists of workspace `{workspace}`: the repository's own, each crate's nearest clippy.toml"
        );
        return Ok((Lookup::Crate, source(&own, &said)));
    }
    let folder = runs.scratch("audit");
    write_lists(&folder)?;
    let files: Vec<String> = (Lookup::Crate.lists(runs.members().folders()).iter())
        .filter_map(|found| Some(trier_facts::in_checkout(root, found)?.display().to_string()))
        .collect();
    let overrides = if files.is_empty() {
        String::new()
    } else {
        format!("; it overrides the members' own {}", files.join(", "))
    };
    let said = format!(
        "disallowed lists of workspace `{workspace}`: the built-in templates/clippy.toml, as no clippy.toml sits in its folder or above it in the repository{overrides}"
    );
    let note = source(&workspace.folder().join(trier_facts::CLIPPY_TOML), &said);
    Ok((Lookup::In(folder), note))
}

/// Lints each workspace of `counter` and counts its checkout, the repository's root, and pushes into `found` each site under `paths`, all when none. A lint site is an error. Returns each listed trait path that names no trait any compile sees. With no driver of this program's commit that fits the toolchain, the driver is first built, which takes minutes; a build that fails is a fault that names its fix.
///
/// # Errors
/// A path asked for is not in the root, a program does not run, the driver does not build or still does not fit the toolchain, or the built driver cannot be installed beside the program.
pub fn run<F: Found<Check: From<Check>>>(
    counter: &Counter<'_>,
    paths: &[Within],
    found: &mut F,
) -> Result<Vec<DefPath>, Fault> {
    let root = counter.checkout();
    let selection = Selection::new(Vec::new(), Vec::new(), paths.to_vec());
    selection.paths_exist(root)?;
    let template = LintTable::template()?;
    let held = counter.each_runs(|runs| {
        let (lookup, note) = lists(runs)?;
        found.push(note.under());
        let manifest = runs.workspace().manifest();
        let levels = if let Some(own) = LintTable::of_manifest(&manifest.under(root))? {
            found.push(source(manifest.path(), "lint levels: the manifest's own").under());
            own
        } else {
            found.push(source(
                manifest.path(),
                "lint levels: the built-in templates/workspace-lints.toml, as the manifest sets none",
            ).under());
            template.clone()
        };
        clippy(runs, &Rules::new(levels, lookup.clone()), &selection, found)?;
        Ok(lookup)
    })?;
    counter.fitted(held)?.list(&selection, None, found)
}

/// Runs clippy in `runs` with `rules`, once it is installed, its warnings errors, and pushes into `found` each finding at a site `selection` takes, or at no site.
fn clippy<F: Found<Check: From<Check>>>(
    runs: &mut Runs<'_>,
    rules: &Rules,
    selection: &Selection,
    found: &mut F,
) -> Result<(), Fault> {
    Toolchain::of(&runs.folder())?.has(CLIPPY)?;
    let name = format!("{} clippy", runs.workspace());
    let failure = Compiler::default().into();
    let mut listed = Listed { selection, found };
    runs.step(
        &name,
        rules.clippy(runs),
        Severity::Error,
        failure,
        &mut listed,
    )?;
    Ok(())
}

/// What a clippy run reads into the caller's sink: each finding at a site the selection takes, or at no site.
struct Listed<'a, F> {
    selection: &'a Selection,
    found: &'a mut F,
}

impl<F: Found<Check: From<Check>>> Found for Listed<'_, F> {
    type Check = Check;

    fn push(&mut self, finding: Finding<Check>) {
        if (finding.site()).is_none_or(|site| self.selection.takes_path(site.path())) {
            self.found.push(finding.under());
        }
    }
}

/// The nearest `clippy.toml` or `.clippy.toml` in `workspace`'s folder or a folder above it, up to `root`, from the root: one that each of its crates finds, when there is one.
fn own_clippy(root: &Path, workspace: &Workspace) -> Option<PathBuf> {
    workspace.folder().ancestors().find_map(|folder| {
        let found = trier_facts::clippy_toml_in(&root.join(folder))?;
        Some(folder.join(found.file_name()?))
    })
}

/// Writes the template's lists into `folder` as its `clippy.toml`, leaving a file that already holds them, so cargo's fingerprints stay fresh.
fn write_lists(folder: &Path) -> Result<(), Fault> {
    let path = folder.join(trier_facts::CLIPPY_TOML);
    if std::fs::read_to_string(&path).is_ok_and(|held| held == templates::CLIPPY) {
        return Ok(());
    }
    std::fs::create_dir_all(folder).map_err(Fault::io(folder))?;
    std::fs::write(&path, templates::CLIPPY).map_err(Fault::io(&path))
}
