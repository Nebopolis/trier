//! Every start of a program, and the cargo runs that read what cargo prints: the one way this crate starts a program, so a program not installed is a fault that names its fix.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, BufRead as _, BufReader, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::thread;
use std::time::Instant;

use cargo_metadata::diagnostic::DiagnosticLevel;
use cargo_metadata::{Artifact, Message, Metadata, MetadataCommand, Package, PackageId};
use trier_facts::CrateName;

use crate::checkout::Workspace;
use crate::diagnostics::Diagnostics;
use crate::fault::{Fault, Fix, Requirement, TOOLCHAIN};
use crate::report::{Compiler, Excerpt, Finding, Severity};

/// The most bytes of a program's stdout that [`ask`] reads: four times `cargo metadata --no-deps` of a workspace of Servo's size.
const ASKED: usize = 1 << 20;

/// The flags of every cargo command over a whole workspace.
pub const WHOLE_WORKSPACE: [&str; 3] = ["--locked", "--workspace", "--all-features"];
/// The flag that has cargo print its messages as JSON, for the readers of each run.
pub const JSON: &str = "--message-format=json";
/// The flag of every target, which clippy and the driver's check share so their sites compare.
pub const ALL_TARGETS: &str = "--all-targets";

/// A program the tool starts: its file, a name looked up on the path or a path, how messages name it, and the fix that installs it.
#[derive(Debug)]
pub struct Program {
    file: PathBuf,
    named: String,
    /// The message that it is not installed.
    missing: String,
    installs: Fix,
}

impl Program {
    /// `name` on the path, which the fix of `installs` installs.
    pub fn on_path(name: &str, installs: &dyn Requirement) -> Program {
        Program::at(
            PathBuf::from(name),
            name.to_owned(),
            format!("{name} is not installed"),
            installs,
        )
    }

    /// The program at `file`, named `named` in messages, with `missing` the message that it is not there.
    #[must_use]
    pub fn at(
        file: PathBuf,
        named: String,
        missing: String,
        installs: &dyn Requirement,
    ) -> Program {
        Program {
            file,
            named,
            missing,
            installs: Fix::of(installs),
        }
    }

    /// A command that starts it.
    #[must_use]
    #[expect(
        clippy::disallowed_methods,
        reason = "the ban sends every start of a program through here"
    )]
    pub fn command(&self) -> Command {
        Command::new(&self.file)
    }

    /// Starts `command` of it, once the folder it runs in can be entered.
    ///
    /// # Errors
    /// The folder cannot be entered, or it does not start; the fault names its fix when it is not installed or does not run.
    pub fn start(&self, command: &mut Command) -> Result<Child, Fault> {
        if let Some(folder) = command.get_current_dir() {
            // Reaching `.` inside the folder needs the right to enter it, which the start needs too.
            std::fs::metadata(folder.join(".")).map_err(Fault::io(folder))?;
        }
        command.spawn().map_err(|error| self.unstarted(&error))
    }

    /// Waits for `child` of it to end.
    ///
    /// # Errors
    /// The wait fails.
    pub fn wait(&self, child: &mut Child) -> Result<ExitStatus, Fault> {
        child
            .wait()
            .map_err(|error| Fault::new(format!("the wait for {self} to end failed: {error}")))
    }

    /// The fault of a start of it that failed with `error`: not installed when it is not found, installed wrongly when the system will not run it, else not started.
    fn unstarted(&self, error: &io::Error) -> Fault {
        /// Linux's errno for a file that is not an executable format.
        const ENOEXEC: i32 = 8;
        let named = &self.named;
        if error.kind() == io::ErrorKind::NotFound {
            Fault::unmet(&self.installs, &self.missing)
        } else if error.kind() == io::ErrorKind::PermissionDenied
            || error.raw_os_error() == Some(ENOEXEC)
        {
            let message = format!("{named} is there and does not run: {error}");
            Fault::unmet(&self.installs, message)
        } else {
            Fault::new(format!("{named} did not start: {error}"))
        }
    }
}

/// How messages name it.
impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.named)
    }
}

/// `cargo`, for every cargo command and `cargo metadata` alike.
#[must_use]
pub fn cargo() -> Program {
    Program::on_path("cargo", &TOOLCHAIN)
}

/// `program` with `args`, as a person would type it.
#[must_use]
pub fn written(program: &Program, args: &[OsString]) -> String {
    let mut line = program.file.to_string_lossy().into_owned();
    for arg in args {
        line.push(' ');
        line.push_str(&arg.to_string_lossy());
    }
    line
}

/// What `program` printed on stdout for `args` in `folder`, at most [`ASKED`] bytes of text, as `read` reads it; its stderr passes through. When it fails, or prints what `read` does not read, a fault with the end of its stderr or what it printed: that `meets` is not met when the run checks that requirement, else that it failed in `folder`.
///
/// # Errors
/// The program does not start, fails, prints too much, or prints what `read` does not read.
pub fn ask<T>(
    program: &Program,
    args: impl IntoIterator<Item: AsRef<OsStr>>,
    folder: &Path,
    meets: Option<&dyn Requirement>,
    read: impl FnOnce(&str) -> Option<T>,
) -> Result<T, Fault> {
    ask_with(program, args, &[], folder, meets, read)
}

/// [`ask`] with the variables `env` set for the program.
///
/// # Errors
/// As [`ask`].
pub fn ask_with<T>(
    program: &Program,
    args: impl IntoIterator<Item: AsRef<OsStr>>,
    env: &[(&str, &str)],
    folder: &Path,
    meets: Option<&dyn Requirement>,
    read: impl FnOnce(&str) -> Option<T>,
) -> Result<T, Fault> {
    let args: Vec<OsString> = (args.into_iter())
        .map(|arg| arg.as_ref().to_owned())
        .collect();
    let (status, mut told, printed) = run(program, &args, env, folder, |stdout| {
        let mut printed = String::new();
        stdout
            .take(u64::try_from(ASKED + 1).unwrap_or(u64::MAX))
            .read_to_string(&mut printed)?;
        Ok(printed)
    })?;
    if printed.len() > ASKED {
        let named = &program.named;
        return Err(Fault::new(format!(
            "{named} printed more than {ASKED} bytes"
        )));
    }
    if status.success() {
        if let Some(answer) = read(&printed) {
            return Ok(answer);
        }
        told = Excerpt::tail();
        told.push(printed.as_bytes());
    }
    Err(failed(program, &args, folder, meets, &told))
}

/// [`ask`] for a program that may print much: `read` takes each line of its stdout as it comes, decoded lossily and without its line end, and there is no limit on the total. A `read` that returns none ends the read with a fault that holds that line.
///
/// # Errors
/// The program does not start, fails, or prints what `read` does not read.
pub fn ask_lines(
    program: &Program,
    args: impl IntoIterator<Item: AsRef<OsStr>>,
    folder: &Path,
    meets: Option<&dyn Requirement>,
    mut read: impl FnMut(&str) -> Option<()>,
) -> Result<(), Fault> {
    let args: Vec<OsString> = (args.into_iter())
        .map(|arg| arg.as_ref().to_owned())
        .collect();
    let (status, mut told, refused) = run(program, &args, &[], folder, |stdout| {
        let mut stdout = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            line.clear();
            if stdout.read_until(b'\n', &mut line)? == 0 {
                return Ok(None);
            }
            if line.pop_if(|last| *last == b'\n').is_some() {
                line.pop_if(|last| *last == b'\r');
            }
            let text = String::from_utf8_lossy(&line);
            if read(&text).is_none() {
                return Ok(Some(text.into_owned()));
            }
        }
    })?;
    if let Some(line) = &refused {
        told = Excerpt::tail();
        told.push(line.as_bytes());
    }
    if status.success() && refused.is_none() {
        return Ok(());
    }
    Err(failed(program, &args, folder, meets, &told))
}

/// Starts `program` with `args` and the variables `env` in `folder`, gives its stdout to `read`, and waits for it. The pipe closes when `read` returns, so a program that is not read on ends rather than blocks. Gives the status, what it printed to stderr, and what `read` made.
fn run<T>(
    program: &Program,
    args: &[OsString],
    env: &[(&str, &str)],
    folder: &Path,
    read: impl FnOnce(ChildStdout) -> io::Result<T>,
) -> Result<(ExitStatus, Excerpt, T), Fault> {
    let mut command = program.command();
    command
        .envs(env.iter().copied())
        .current_dir(folder)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = program.start(&mut command)?;
    let told = Told::tee(&mut child);
    let read_out = child.stdout.take().map(read);
    let status = program.wait(&mut child)?;
    let told = told.end();
    let named = &program.named;
    match read_out {
        Some(Ok(out)) => Ok((status, told, out)),
        Some(Err(error)) => Err(Fault::new(format!(
            "what {named} printed did not read: {error}"
        ))),
        None => Err(Fault::new(format!("{named} has no stdout to read"))),
    }
}

/// The fault that `program` failed with `args` in `folder`, with `told` after it: that `meets` is not met when the run checks that requirement.
fn failed(
    program: &Program,
    args: &[OsString],
    folder: &Path,
    meets: Option<&dyn Requirement>,
    told: &Excerpt,
) -> Fault {
    let line = written(program, args);
    match meets {
        Some(requirement) => Fault::unmet(
            requirement,
            format!("`{line}` failed{}", told.after_colon()),
        ),
        None => Fault::new(format!(
            "`{line}` failed in {}{}",
            folder.display(),
            told.after_colon()
        )),
    }
}

/// The packages of the workspace at `folder`, from `cargo metadata --no-deps` read by `cargo_metadata`.
///
/// # Errors
/// `cargo metadata` fails, or what it prints does not read.
pub fn metadata(folder: &Path) -> Result<Metadata, Fault> {
    let args = ["metadata", "--format-version", "1", "--no-deps"];
    let printed = ask(&cargo(), args, folder, None, |printed| {
        Some(printed.to_owned())
    })?;
    MetadataCommand::parse(printed).map_err(|error| {
        Fault::new(format!(
            "`cargo {}` in {}: {error}",
            args.join(" "),
            folder.display()
        ))
    })
}

/// This program's own file.
///
/// # Errors
/// The system does not name it.
pub fn this_program() -> Result<PathBuf, Fault> {
    std::env::current_exe().map_err(Fault::io("/proc/self/exe"))
}

/// This program's name, as its file names it: the start of each progress line, and the folder of its scratch folders in a build folder.
fn program_name() -> String {
    let named = this_program()
        .ok()
        .and_then(|file| Some(file.file_name()?.to_owned()));
    named.map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// Tells `line` on stderr as a line of progress, after this program's name.
pub fn tell(line: impl fmt::Display) {
    eprintln!("{}: {line}", program_name());
}

/// The variables the caller sets on each cargo run, such as its jobs, test threads and debug info. With none, cargo's own defaults hold.
#[derive(Debug, Clone, Default)]
pub struct Budget(Vec<(OsString, OsString)>);

impl Budget {
    /// Each of `vars` set on each cargo run.
    #[must_use]
    pub fn new(vars: Vec<(OsString, OsString)>) -> Budget {
        Budget(vars)
    }

    /// `cargo` in `folder` with the budget's variables set.
    #[must_use]
    pub fn cargo(&self, folder: &Path) -> Command {
        let mut cargo = cargo().command();
        cargo
            .current_dir(folder)
            .envs(self.0.iter().map(|(var, value)| (var, value)));
        cargo
    }
}

/// Whatever outside the runs can kill their processes, such as a memory limit, which the runs ask after each cargo run.
pub trait Killer {
    /// How many processes it has killed so far.
    fn kills(&self) -> u64;

    /// The fault that it killed a process of the run `name`, which printed `tail` last.
    fn killed(&self, name: &str, tail: &Excerpt) -> Fault;
}

/// Nothing outside the runs kills their processes.
impl Killer for () {
    fn kills(&self) -> u64 {
        0
    }

    fn killed(&self, name: &str, tail: &Excerpt) -> Fault {
        signalled(name, tail)
    }
}

/// The fault that a signal ended `name`, which printed `tail` last.
fn signalled(name: &str, tail: &Excerpt) -> Fault {
    Fault::new(format!("a signal ended {name}{}", tail.after_colon()))
}

/// A child's stderr, copied to this process's stderr as it comes on a thread of its own, with its end kept.
pub struct Told(Option<thread::JoinHandle<Excerpt>>);

impl Told {
    /// Takes `child`'s stderr, when it is piped.
    pub fn tee(child: &mut Child) -> Told {
        Told((child.stderr.take()).map(|stderr| thread::spawn(move || tee(stderr))))
    }

    /// The end of the stderr, once the child closed it.
    #[must_use]
    pub fn end(self) -> Excerpt {
        match self.0 {
            Some(copying) => copying.join().unwrap_or_else(|_| Excerpt::tail()),
            None => Excerpt::tail(),
        }
    }
}

/// Copies `from` to this process's stderr as it comes, keeping its end.
fn tee(mut from: impl Read) -> Excerpt {
    let mut kept = Excerpt::tail();
    let mut chunk = [0u8; 8192];
    let mut echo = true;
    while let Ok(read @ 1..) = from.read(&mut chunk) {
        // A closed stderr ends the echo, and the tail still holds the end.
        echo = echo && std::io::stderr().write_all(&chunk[..read]).is_ok();
        kept.push(&chunk[..read]);
    }
    kept
}

/// A program's version, as the first line it prints for its version or `rustc -vV`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version(String);

impl Version {
    /// The first line of `printed`, trimmed, when it holds any text.
    #[must_use]
    pub fn read(printed: &str) -> Option<Version> {
        let first = printed.lines().next()?.trim();
        (!first.is_empty()).then(|| Version(first.to_owned()))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a compiler prints for `rustc -vV`, read. It shows as its first line.
#[derive(Debug, Clone)]
pub struct Verbose {
    /// Its first line, as `rustc -V` prints it.
    version: Version,
    /// The target it runs on, from its `host:` line.
    host: String,
    /// The compiler its `release:` and `commit-hash:` lines name.
    compiler: trier_facts::Compiler,
    /// Each line of the answer as printed, which a driver built against this compiler prints alike.
    lines: BTreeSet<String>,
}

impl Verbose {
    /// The answer `printed`, when it has a first line, a `host:` line and a compiler.
    #[must_use]
    pub fn read(printed: &str) -> Option<Verbose> {
        let version = Version::read(printed)?;
        let host = (printed.lines()).find_map(|line| line.strip_prefix("host: "))?;
        Some(Verbose {
            version,
            host: host.trim().to_owned(),
            compiler: printed.parse().ok()?,
            lines: printed.lines().map(str::to_owned).collect(),
        })
    }

    /// The compiler this answer names.
    #[must_use]
    pub fn compiler(&self) -> &trier_facts::Compiler {
        &self.compiler
    }

    /// What the toolchain's `rustc` prints in `folder` for `-vV`.
    ///
    /// # Errors
    /// `rustc` does not run or prints no answer; the fault names the toolchain's fix.
    pub fn of_rustc(folder: &Path) -> Result<Verbose, Fault> {
        let rustc = Program::on_path("rustc", &TOOLCHAIN);
        ask(&rustc, ["-vV"], folder, Some(&TOOLCHAIN), Verbose::read)
    }

    /// Nothing when this, a driver's answer, is the toolchain's answer `toolchain`, else that the driver does not fit the toolchain, which `installs` meets.
    ///
    /// # Errors
    /// The answers differ.
    pub fn fits(&self, toolchain: &Verbose, installs: &dyn Requirement) -> Result<(), Fault> {
        if self.lines == toolchain.lines {
            return Ok(());
        }
        Err(Fault::unmet(
            installs,
            format!(
                "the driver was built against another compiler than the toolchain here: `rustc -vV` of the driver has {}, and of the toolchain {}",
                self.lines_apart(toolchain),
                toolchain.lines_apart(self)
            ),
        ))
    }

    /// Each line of its answer that `other`'s lacks, in backticks.
    fn lines_apart(&self, other: &Verbose) -> String {
        let apart: Vec<String> = (self.lines.difference(&other.lines))
            .map(|line| format!("`{line}`"))
            .collect();
        apart.join(", ")
    }
}

impl fmt::Display for Verbose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.version.fmt(f)
    }
}

/// A rustup component, by the name rustup lists it under, which `rustup component add` installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Component(&'static str);

impl Component {
    /// The component rustup names `name`.
    #[must_use]
    pub const fn new(name: &'static str) -> Component {
        Component(name)
    }
}

impl Requirement for Component {
    fn fix(&self) -> Cow<'static, str> {
        Cow::Owned(format!("rustup component add {}", self.0))
    }
}

impl fmt::Display for Component {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// The `clippy` component, which [`Runs::clippy`] runs.
pub const CLIPPY: Component = Component::new("clippy");

/// The toolchain of a folder: its `rustc -vV`, and the names of the components rustup lists as installed.
#[derive(Debug)]
pub struct Toolchain {
    verbose: Verbose,
    components: BTreeSet<String>,
}

impl Toolchain {
    /// The toolchain of `folder`. rustup lists each component with the host after its name.
    ///
    /// # Errors
    /// `rustc -vV` or rustup's list fails; the fault names the toolchain's fix.
    pub fn of(folder: &Path) -> Result<Toolchain, Fault> {
        let verbose = Verbose::of_rustc(folder)?;
        let suffix = format!("-{}", verbose.host);
        let rustup = Program::on_path("rustup", &TOOLCHAIN);
        let args = ["component", "list", "--installed"];
        let components = ask(&rustup, args, folder, Some(&TOOLCHAIN), |listed| {
            Some(
                (listed.lines())
                    .map(str::trim)
                    .map(|line| line.strip_suffix(&suffix).unwrap_or(line).to_owned())
                    .collect(),
            )
        })?;
        Ok(Toolchain {
            verbose,
            components,
        })
    }

    /// What its `rustc -vV` prints.
    #[must_use]
    pub fn verbose(&self) -> &Verbose {
        &self.verbose
    }

    /// Nothing when `component` is installed, else the fault that it is not.
    ///
    /// # Errors
    /// The component is not installed; the fault names its fix.
    pub fn has(&self, component: Component) -> Result<(), Fault> {
        if self.components.contains(component.0) {
            Ok(())
        } else {
            Err(Fault::unmet(
                &component,
                format!("{component} is not installed"),
            ))
        }
    }
}

/// What a cargo run's stdout holds, each line read once by the runner and handed on by its kind. Each kind is declined unless the reader takes it.
pub trait Reader {
    /// A compiler diagnostic of a member as each compile reports it, and whether it is new: no run of the workspace read it before.
    fn diagnostic(&mut self, _finding: Finding, _new: bool) {}

    /// A line that is not one of cargo's messages; whether the reader takes it, which keeps it from this process's stderr.
    fn line(&mut self, _line: &[u8]) -> bool {
        false
    }

    /// An artifact cargo built of `member`, a member of the workspace.
    fn artifact(&mut self, _artifact: &Artifact, _member: &Package) {}
}

/// The reader of a run whose findings and artifacts no one needs, whose compiler errors reach the person through its fault.
impl Reader for () {}

/// What takes a run's findings, such as those of a [`Runs::step`]: a [`Report`](crate::report::Report) that keeps one page of them, or a sink of the caller's that keeps them all.
pub trait Found {
    /// The checks its findings come from.
    type Check: From<Compiler>;

    /// Takes a finding.
    fn push(&mut self, finding: Finding<Self::Check>);

    /// The finding that `line`, a line that is not one of cargo's messages, makes; none when it makes none, and the line then passes to this process's stderr.
    fn line(&mut self, _line: &[u8]) -> Option<Finding<Self::Check>> {
        None
    }
}

/// A step's reader: each new diagnostic and each finding a line makes, counted and handed to what takes them.
struct Stepping<'f, F> {
    found: &'f mut F,
    errors: usize,
    findings: usize,
}

impl<F: Found> Stepping<'_, F> {
    /// Counts `finding`, and hands it on.
    fn take(&mut self, finding: Finding<F::Check>) {
        self.errors += usize::from(finding.is_error());
        self.findings += 1;
        self.found.push(finding);
    }
}

/// A compiler diagnostic once, when it is new, and each line that makes a finding.
impl<F: Found> Reader for Stepping<'_, F> {
    fn diagnostic(&mut self, finding: Finding, new: bool) {
        if new {
            self.take(finding.under());
        }
    }

    fn line(&mut self, line: &[u8]) -> bool {
        let made = self.found.line(line);
        made.map(|finding| self.take(finding)).is_some()
    }
}

/// The members of one workspace, from `cargo metadata --no-deps`, by package.
#[derive(Debug)]
pub struct Members(BTreeMap<PackageId, Package>);

impl Members {
    /// The members of `packages`.
    fn of(packages: Vec<Package>) -> Members {
        Members(
            (packages.into_iter())
                .map(|package| (package.id.clone(), package))
                .collect(),
        )
    }

    /// The member whose package is `id`, none for a package outside the workspace.
    pub(crate) fn get(&self, id: &PackageId) -> Option<&Package> {
        self.0.get(id)
    }

    /// Each member's package.
    pub fn iter(&self) -> impl Iterator<Item = &Package> {
        self.0.values()
    }

    /// Each member's folder.
    pub fn folders(&self) -> impl Iterator<Item = &Path> {
        (self.0.values()).filter_map(|package| package.manifest_path.as_std_path().parent())
    }

    /// Each member's library or proc macro, with its crate's name.
    pub fn libraries(&self) -> impl Iterator<Item = (&Package, CrateName)> {
        self.0.values().flat_map(|package| {
            (package.targets.iter())
                .filter(|target| target.is_lib() || target.is_proc_macro())
                .map(move |target| (package, CrateName::from(target.name.as_str())))
        })
    }
}

/// How a cargo run's program ended, before the kill check.
struct Streamed {
    status: ExitStatus,
    /// The end of what it printed on stdout that no reader took, else of its stderr.
    tail: Excerpt,
    /// The head of the compiler's errors, each once however many targets report it; none when it reported none.
    errors: Option<Excerpt>,
}

/// The cargo runs in one workspace under one root, in whichever checkout, each with the caller's budget, asking `killer` after each run: the workspace's members and build folder from its one `cargo metadata`, and each compiler diagnostic read once across them.
pub struct Runs<'k> {
    root: PathBuf,
    workspace: Workspace,
    killer: &'k dyn Killer,
    budget: &'k Budget,
    members: Members,
    target: PathBuf,
    diagnostics: Diagnostics,
}

impl<'k> Runs<'k> {
    /// The runs of `workspace` under `root`, each with `budget`, asking `killer` after each run, once `cargo metadata` listed its members and build folder.
    ///
    /// # Errors
    /// `cargo metadata` fails in the workspace's folder.
    pub fn new(
        root: &Path,
        workspace: &Workspace,
        budget: &'k Budget,
        killer: &'k dyn Killer,
    ) -> Result<Runs<'k>, Fault> {
        let metadata = metadata(&workspace.under(root))?;
        Ok(Runs {
            root: root.to_path_buf(),
            workspace: workspace.clone(),
            killer,
            budget,
            members: Members::of(metadata.packages),
            target: metadata.target_directory.into_std_path_buf(),
            diagnostics: Diagnostics::new(root, workspace.folder()),
        })
    }

    /// The root the workspace is under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The workspace.
    #[must_use]
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// The workspace's folder under the root.
    #[must_use]
    pub fn folder(&self) -> PathBuf {
        self.workspace.under(&self.root)
    }

    /// The folder the command `command` works in apart from the checkout's files: `<this program>/<command>` in the workspace's build folder, which `cargo metadata` names.
    #[must_use]
    pub fn scratch(&self, command: &str) -> PathBuf {
        self.target.join(program_name()).join(command)
    }

    /// The workspace's members.
    #[must_use]
    pub fn members(&self) -> &Members {
        &self.members
    }

    /// `cargo` in the workspace's folder with the runs' budget.
    #[must_use]
    pub fn cargo(&self) -> Command {
        self.budget.cargo(&self.folder())
    }

    /// Clippy in the workspace over every target and feature, with its JSON messages: the flags that apply lint levels follow.
    #[must_use]
    pub fn clippy(&self) -> Command {
        let mut cargo = self.cargo();
        (cargo.arg("clippy").args(WHOLE_WORKSPACE)).args([ALL_TARGETS, JSON, "--"]);
        cargo
    }

    /// The run of [`Runs::ran`], before its kill check: each line of stdout read once, a compiler message into the diagnostics and each error kept once per run, a member's diagnostic and artifact to `reader`, and any other line offered to it.
    fn streamed(
        &mut self,
        mut command: Command,
        warning: Severity,
        reader: &mut impl Reader,
    ) -> Result<Streamed, Fault> {
        let program = cargo();
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = program.start(&mut command)?;
        let told = Told::tee(&mut child);
        let mut unread = Excerpt::tail();
        let mut errors: Option<Excerpt> = None;
        self.diagnostics.start_run();
        if let Some(stdout) = child.stdout.take() {
            let mut stdout = BufReader::new(stdout);
            let mut line = Vec::new();
            let mut echo = true;
            while let Ok(1..) = {
                line.clear();
                stdout.read_until(b'\n', &mut line)
            } {
                let taken = match serde_json::from_slice::<Message>(&line) {
                    Ok(Message::CompilerMessage(message)) => {
                        if let Some(read) = self.diagnostics.read(&message, warning) {
                            if let DiagnosticLevel::Error | DiagnosticLevel::Ice =
                                message.message.level
                                && !read.again
                            {
                                (errors.get_or_insert_with(Excerpt::head))
                                    .push(format!("{}\n", read.finding).as_bytes());
                            }
                            if self.members.get(&message.package_id).is_some() {
                                reader.diagnostic(read.finding, read.new);
                            }
                        }
                        true
                    }
                    Ok(Message::CompilerArtifact(artifact)) => {
                        if let Some(member) = self.members.get(&artifact.package_id) {
                            reader.artifact(&artifact, member);
                        }
                        true
                    }
                    Ok(_) => true,
                    Err(_) => reader.line(&line),
                };
                if !taken {
                    // A closed stderr ends the echo, and the tail still holds the end.
                    echo = echo && std::io::stderr().write_all(&line).is_ok();
                    unread.push(&line);
                }
            }
        }
        let status = program.wait(&mut child)?;
        let told = told.end();
        let tail = if unread.is_empty() { told } else { unread };
        Ok(Streamed {
            status,
            tail,
            errors,
        })
    }

    /// Runs `cargo`, named `name`, with a compiler warning taking the severity `warning`. Each line of its stdout is read once: a compiler message into the runs' diagnostics, and each kind handed to `reader`. A line `reader` declines, and all of stderr, go to this process's stderr and the kept tail. When it failed, what it shows: the head of the compiler's errors when it reported any, else the end of its output. A fault when the killer or a signal killed a process of it, whatever else the run gave.
    fn ran(
        &mut self,
        name: &str,
        cargo: Command,
        warning: Severity,
        reader: &mut impl Reader,
    ) -> Result<Option<Excerpt>, Fault> {
        tell(name);
        let kills = self.killer.kills();
        let ended = self.streamed(cargo, warning, reader);
        if self.killer.kills() > kills {
            let tail = ended.map_or_else(|_lost| Excerpt::tail(), |ended| ended.tail);
            return Err(self.killer.killed(name, &tail));
        }
        let Streamed {
            status,
            tail,
            errors,
        } = ended?;
        if status.code().is_none() {
            return Err(signalled(name, &tail));
        }
        Ok(errors.or_else(|| (!status.success()).then_some(tail)))
    }

    /// Runs `cargo`, named `name`, with a compiler warning taking the severity `warning`, and hands `found` each new compiler diagnostic of a member and each finding a line of its stdout makes. A failure with no error among those is an error of what it shows, under `failure`. Tells how long it took and how many findings it made. Whether it found an error.
    ///
    /// # Errors
    /// cargo does not start, or the killer or a signal ended a process of it.
    pub fn step<F: Found>(
        &mut self,
        name: &str,
        cargo: Command,
        warning: Severity,
        failure: F::Check,
        found: &mut F,
    ) -> Result<bool, Fault> {
        let started = Instant::now();
        let mut stepping = Stepping {
            found,
            errors: 0,
            findings: 0,
        };
        if let Some(shown) = self.ran(name, cargo, warning, &mut stepping)?
            && stepping.errors == 0
        {
            stepping.take(Finding::of_output(failure, shown));
        }
        tell(format_args!(
            "{name}: {:.1} s, {} findings",
            started.elapsed().as_secs_f64(),
            stepping.findings,
        ));
        Ok(stepping.errors > 0)
    }

    /// Runs `cargo`, named `name`, with a compiler warning a warning, each line of its stdout read once and each kind handed to `reader`; a fault when it failed, with the head of the compiler's errors when it reported any, else the end of its output.
    ///
    /// # Errors
    /// cargo does not start, the killer or a signal ended a process of it, or the run failed.
    pub fn run(
        &mut self,
        name: &str,
        cargo: Command,
        reader: &mut impl Reader,
    ) -> Result<(), Fault> {
        match self.ran(name, cargo, Severity::Warning, reader)? {
            None => Ok(()),
            Some(shown) => Err(Fault::new(format!(
                "{name} did not build{}",
                shown.after_colon()
            ))),
        }
    }
}
