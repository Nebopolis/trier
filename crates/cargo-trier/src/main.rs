//! CLI entry point for `cargo trier`: audits Cargo workspaces, summarizes structural metrics per crate, and reports git change sizes. Prints a paginated JSON report on stdout and human-readable output on stderr. Exits 0 on pass, 1 on error findings, and 2 when no verdict is produced.

#![forbid(unsafe_code)]

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use clap::{Args, Parser, Subcommand};
use trier::count::facts::Installed;
use trier::count::measures::Measure;
use trier::count::{Counter, Counting, Workspaces};
use trier::history::History;
use trier::report::Check;
use trier_facts::Commit;
use trier_run::checkout::{Within, Workspace};
use trier_run::fault::{Fault, Need};
use trier_run::report::Report;
use trier_run::run::{self, Budget};

/// The fixture's counts, as the driver records them with this toolchain.
const FIXTURE: Need = Need::new(
    "fixture",
    "use a toolchain that this release of trier supports, or a release of trier whose driver supports this toolchain",
);

/// Cargo's view of the program: `cargo trier` reaches it as `cargo-trier trier`.
#[derive(Debug, Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum Cargo {
    Trier(Trier),
}

/// The version `--version` prints: the package's, and the first ten digits of the commit this build is from.
static VERSION: LazyLock<String> =
    LazyLock::new(|| format!("{} ({:.10})", env!("CARGO_PKG_VERSION"), Commit::built()));

/// Audit Cargo workspaces, summarize structural metrics per crate, and report git change sizes.
#[derive(Debug, Args)]
#[command(version = VERSION.as_str())]
struct Trier {
    /// Skip the first N findings in report order.
    #[arg(long, global = true, default_value_t = 0)]
    from: u32,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run Clippy and report lint violations and structural anti-patterns without modifying the repository.
    Audit {
        /// Filter reported sites to this file or directory, relative to the current directory (repeatable).
        #[arg(long = "path", value_parser = within)]
        paths: Vec<Within>,
        /// Workspace directories to audit, relative to the current directory (defaults to current directory).
        workspaces: Vec<PathBuf>,
    },
    /// Summarize structural metrics, cross-crate method-call ratio, and line counts per crate.
    Count {
        /// Write the counts table as JSON to this path.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Workspace directories to count, relative to the current directory (defaults to current directory).
        workspaces: Vec<PathBuf>,
    },
    /// Summarize source, test, and documentation line changes across recent git commits. Run from the repository root.
    History {
        /// Include only commits after this git revision (for example, `origin/main`) and report total branch diff size.
        #[arg(long)]
        base: Option<String>,
        /// Maximum number of commits to list.
        #[arg(long, default_value = "30")]
        limit: NonZeroU32,
        /// Write history output as JSON to this path.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Filter commits to those touching these files or directories (defaults to entire repository).
        #[arg(value_parser = within)]
        paths: Vec<Within>,
    },
}

/// A path argument, read as a path that stays inside the root.
fn within(text: &str) -> Result<Within, Fault> {
    Within::try_from(PathBuf::from(text))
}

/// The workspaces in `folders`, from the current folder `root`, or the one at the root when none.
fn workspaces(root: &Path, folders: &[PathBuf]) -> Result<Workspaces, Fault> {
    let mut named = folders.iter().map(|folder| Workspace::named(root, folder));
    let first = named.next().transpose()?.unwrap_or_else(Workspace::root);
    Ok(Workspaces::new(first, named.collect::<Result<_, _>>()?))
}

/// Runs `work` with what counts the workspaces in `folders` of the current folder: the default counting settings, cargo's own jobs, and no layers.
fn counted(
    folders: &[PathBuf],
    work: impl FnOnce(&Counter<'_>) -> Result<(), Fault>,
) -> Result<(), Fault> {
    let root = std::env::current_dir().map_err(Fault::io("."))?;
    let workspaces = workspaces(&root, folders)?;
    let driver = Installed::find(&FIXTURE)?;
    let counting = Counting::new(Measure::all().to_vec(), Vec::new(), Vec::new());
    let budget = Budget::default();
    work(&Counter::new(
        &root,
        &workspaces,
        &budget,
        &(),
        &driver,
        &counting,
        None,
    ))
}

fn main() -> ExitCode {
    let Cargo::Trier(Trier { from, command }) = Cargo::parse();
    trier_run::report::run(from, |report: &mut Report<Check>| match command {
        Command::Audit { paths, workspaces } => counted(&workspaces, |counter| {
            trier::audit::run(counter, &paths, report)?;
            Ok(())
        }),
        Command::Count { out, workspaces } => counted(&workspaces, |counter| {
            let table = counter.fit()?.table(Measure::all())?;
            for row in table.rows() {
                run::tell(format!("count: {row}"));
            }
            table.tell_totals("count");
            if let Some(out) = &out {
                table.write(out)?;
                run::tell(format!("count: wrote {}", out.display()));
            }
            Ok(())
        }),
        Command::History {
            base,
            limit,
            out,
            paths,
        } => {
            let root = std::env::current_dir().map_err(Fault::io("."))?;
            let history = History::read(&root, &paths, base.as_deref(), limit)?;
            history.tell();
            if let Some(out) = &out {
                history.write(out)?;
                run::tell(format!("history: wrote {}", out.display()));
            }
            Ok(())
        }
    })
}
