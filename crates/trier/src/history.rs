//! The size of past changes to some paths, from git's log: each change's lines of code, tests, docs, blank lines and other files, and how much of it fell outside the paths. It reads files only through git and needs no build.

use std::ffi::OsStr;
use std::fmt;
use std::num::NonZeroU32;
use std::path::Path;

use serde::Serialize;
use trier_run::checkout::Within;
use trier_run::fault::{Fault, Need};
use trier_run::run::{self, Program};

use crate::count::lines::{File, Kind};

/// git, which the history reads its commits from.
const GIT: Need = Need::new("git", "install git");

/// Lines added and removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
struct Churn {
    added: u32,
    removed: u32,
}

impl Churn {
    /// Adds `more` to this churn.
    fn add(&mut self, more: Churn) {
        self.added = self.added.saturating_add(more.added);
        self.removed = self.removed.saturating_add(more.removed);
    }
}

impl fmt::Display for Churn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "+{}/-{}", self.added, self.removed)
    }
}

/// Lines of each kind, and of data files (lock files, data, config, images) as other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
struct ByKind {
    code: Churn,
    tests: Churn,
    docs: Churn,
    blank: Churn,
    other: Churn,
}

impl ByKind {
    /// The churn of `kind`.
    fn slot(&mut self, kind: Kind) -> &mut Churn {
        match kind {
            Kind::Code => &mut self.code,
            Kind::Tests => &mut self.tests,
            Kind::Docs => &mut self.docs,
            Kind::Blank => &mut self.blank,
            Kind::Data => &mut self.other,
        }
    }
}

/// The measured size of a change or of a whole branch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
struct Size {
    /// Files changed, binary files included.
    files: u32,
    /// The whole change, every file.
    lines: ByKind,
    /// Lines in files outside the named paths: zero when no path is named.
    outside: Churn,
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ByKind {
            code,
            tests,
            docs,
            blank,
            other,
        } = self.lines;
        write!(
            f,
            "code {code}, tests {tests}, docs {docs}, blank {blank}, other {other}, outside {}, {} files",
            self.outside, self.files
        )
    }
}

/// What the log names of a change, before its size is measured.
#[derive(Debug, PartialEq, Eq)]
struct Header {
    /// The full hash.
    commit: String,
    /// The author date, as git prints `%as`.
    date: String,
    subject: String,
}

/// One change on the branch: a commit, or a merge measured against its first parent.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Change {
    /// The full hash.
    commit: String,
    /// The author date, as git prints `%as`.
    date: String,
    subject: String,
    #[serde(flatten)]
    size: Size,
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let short = self.commit.get(..12).unwrap_or(&self.commit);
        write!(f, "{short} {} {}: {}", self.date, self.size, self.subject)
    }
}

/// A change whose patch or file texts did not read, so it is left out of the summary.
#[derive(Debug, Serialize)]
struct Skipped {
    /// The full hash.
    commit: String,
    subject: String,
    reason: String,
}

impl fmt::Display for Skipped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let short = self.commit.get(..12).unwrap_or(&self.commit);
        write!(f, "{short} skipped, {}: {}", self.reason, self.subject)
    }
}

/// What the whole branch after `base` came to: its size, or why it did not read.
#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Branch {
    Measured(Size),
    Skipped { skipped: String },
}

impl fmt::Display for Branch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Branch::Measured(size) => write!(f, "{size}"),
            Branch::Skipped { skipped } => write!(f, "skipped, {skipped}"),
        }
    }
}

/// The median and 75th percentile of a set of counts, by nearest rank.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Spread {
    median: u32,
    p75: u32,
}

impl Spread {
    /// The spread of `counts`, or none when there are none.
    fn of(mut counts: Vec<u32>) -> Option<Spread> {
        counts.sort_unstable();
        let at = |percent: usize| {
            let rank = (counts.len() * percent).div_ceil(100);
            counts.get(rank.checked_sub(1)?).copied()
        };
        Some(Spread {
            median: at(50)?,
            p75: at(75)?,
        })
    }
}

/// The spread of the lines added and of the lines removed.
#[derive(Debug, Serialize)]
struct Sizes {
    added: Spread,
    removed: Spread,
}

impl Sizes {
    /// The sizes of `lines`, or none when there are none.
    fn of(lines: impl Iterator<Item = Churn> + Clone) -> Option<Sizes> {
        Some(Sizes {
            added: Spread::of(lines.clone().map(|lines| lines.added).collect())?,
            removed: Spread::of(lines.map(|lines| lines.removed).collect())?,
        })
    }
}

impl fmt::Display for Sizes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (added, removed) = (&self.added, &self.removed);
        write!(
            f,
            "+{} (+{}) -{} (-{})",
            added.median, added.p75, removed.median, removed.p75
        )
    }
}

/// What the changes come to: their number, and the spread of the lines of code, tests and docs, and of the lines outside the paths.
#[derive(Debug, Serialize)]
struct Summary {
    changes: u32,
    code: Sizes,
    tests: Sizes,
    docs: Sizes,
    outside: Sizes,
}

impl Summary {
    /// The summary of `changes`, or none when there are none.
    fn of(changes: &[Change]) -> Option<Summary> {
        let sizes = |pick: fn(&Change) -> Churn| Sizes::of(changes.iter().map(pick));
        Some(Summary {
            changes: u32::try_from(changes.len()).ok()?,
            code: sizes(|change| change.size.lines.code)?,
            tests: sizes(|change| change.size.lines.tests)?,
            docs: sizes(|change| change.size.lines.docs)?,
            outside: sizes(|change| change.size.outside)?,
        })
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "changes: {}; median (75th percentile) lines: code {}, tests {}, docs {}, outside {}",
            self.changes, self.code, self.tests, self.docs, self.outside
        )
    }
}

/// The changes that touched the named paths, newest first, and their summary.
#[derive(Debug, Serialize)]
pub struct History {
    paths: Vec<Within>,
    /// What the whole branch after `base` comes to as one change. None without a base.
    branch: Option<Branch>,
    changes: Vec<Change>,
    /// The changes that did not read, which `summary` leaves out.
    skipped: Vec<Skipped>,
    /// None when no change matched.
    summary: Option<Summary>,
}

/// git, run in the root of the repository.
struct Git<'a> {
    program: Program,
    root: &'a Path,
}

impl Git<'_> {
    /// What git prints for `args`.
    fn print(&self, args: impl IntoIterator<Item: AsRef<OsStr>>) -> Result<String, Fault> {
        run::ask(&self.program, args, self.root, None, |printed| {
            Some(printed.to_owned())
        })
    }

    /// The size of `what`, with the files under `paths` counted as inside.
    fn measure(&self, what: &Measured<'_>, paths: &[Within]) -> Result<Size, Fault> {
        let args = what.patch();
        let mut parser = Parser::default();
        run::ask_lines(&self.program, &args, self.root, None, |line| {
            parser.push(line)
        })?;
        let files = parser.finish().ok_or_else(|| {
            Fault::new(format!(
                "what `git {}` printed is not a diff that reads",
                args.join(" ")
            ))
        })?;
        let (old, new) = what.revs();
        size(&files, paths, |side, path, file| {
            let rev = match side {
                Side::Old => &old,
                Side::New => &new,
            };
            let mut walk = file.walk();
            let mut kinds = Vec::new();
            let target = format!("{rev}:{path}");
            run::ask_lines(
                &self.program,
                ["show", target.as_str()],
                self.root,
                None,
                |line| {
                    kinds.push(walk.kind(line));
                    Some(())
                },
            )?;
            Ok(kinds)
        })
    }
}

/// What is measured: a commit, or a branch from its base.
enum Measured<'a> {
    /// A commit, against its first parent.
    Commit(&'a str),
    /// What `HEAD` adds to `base` since `fork`, their merge base.
    Branch { base: &'a str, fork: &'a str },
}

impl Measured<'_> {
    /// The arguments of the git command that prints its patch.
    fn patch(&self) -> Vec<String> {
        let (command, target) = match self {
            Measured::Commit(commit) => ("show", (*commit).to_owned()),
            Measured::Branch { base, .. } => ("diff", format!("{base}...HEAD")),
        };
        let mut args: Vec<String> = ["-c", "core.quotePath=false", command]
            .map(str::to_owned)
            .into();
        if matches!(self, Measured::Commit(_)) {
            args.extend(
                ["--format=", "--first-parent", "--diff-merges=first-parent"].map(str::to_owned),
            );
        }
        args.extend(
            [
                "-U0",
                "-M",
                "--no-color",
                "--no-ext-diff",
                "--src-prefix=a/",
                "--dst-prefix=b/",
            ]
            .map(str::to_owned),
        );
        args.push(target);
        args
    }

    /// The revisions of the old text and of the new. A root commit has no parent, and adds every file, so no old text is read of it.
    fn revs(&self) -> (String, String) {
        match self {
            Measured::Commit(commit) => (format!("{commit}^1"), (*commit).to_owned()),
            Measured::Branch { fork, .. } => ((*fork).to_owned(), "HEAD".to_owned()),
        }
    }
}

impl History {
    /// The last `limit` changes in the repository at `root` that touched `paths`, or every path when none is named, after `base` when given.
    ///
    /// # Errors
    /// `root` is not the root of a git repository, git fails, or what it prints does not read.
    pub fn read(
        root: &Path,
        paths: &[Within],
        base: Option<&str>,
        limit: NonZeroU32,
    ) -> Result<History, Fault> {
        let git = Git {
            program: Program::on_path("git", &GIT),
            root,
        };
        let prefix = git.print(["rev-parse", "--show-prefix"])?;
        let prefix = prefix.trim_end();
        if !prefix.is_empty() {
            return Err(Fault::new(format!(
                "run this from the repository's root; the current folder is {prefix} inside it"
            )));
        }
        let mut args = vec![
            "log".to_owned(),
            "--first-parent".to_owned(),
            "-z".to_owned(),
            "--format=%x1e%H%x1f%as%x1f%s".to_owned(),
            "-n".to_owned(),
            limit.to_string(),
        ];
        args.extend(base.map(|base| format!("{base}..HEAD")));
        if !paths.is_empty() {
            args.push("--".to_owned());
            args.extend(paths.iter().map(ToString::to_string));
        }
        let headers = run::ask(&git.program, &args, root, None, headers)?;
        let (mut changes, mut skipped) = (Vec::new(), Vec::new());
        for header in headers {
            match git.measure(&Measured::Commit(&header.commit), paths) {
                Ok(size) => changes.push(Change {
                    commit: header.commit,
                    date: header.date,
                    subject: header.subject,
                    size,
                }),
                Err(fault) => skipped.push(Skipped {
                    commit: header.commit,
                    subject: header.subject,
                    reason: fault.to_string(),
                }),
            }
        }
        // No pathspec, so the files outside the paths count too.
        let branch = base
            .map(|base| {
                let fork = git.print(["merge-base", base, "HEAD"])?;
                let fork = fork.trim_end();
                Ok::<_, Fault>(match git.measure(&Measured::Branch { base, fork }, paths) {
                    Ok(size) => Branch::Measured(size),
                    Err(fault) => Branch::Skipped {
                        skipped: fault.to_string(),
                    },
                })
            })
            .transpose()?;
        Ok(History {
            paths: paths.to_vec(),
            branch,
            summary: Summary::of(&changes),
            changes,
            skipped,
        })
    }

    /// Tells each change and the summary on stderr, as progress of `history`.
    pub fn tell(&self) {
        for change in &self.changes {
            run::tell(format!("history: {change}"));
        }
        for skipped in &self.skipped {
            run::tell(format!("history: {skipped}"));
        }
        if let Some(branch) = &self.branch {
            run::tell(format!("history: branch as one change: {branch}"));
        }
        match &self.summary {
            Some(summary) => run::tell(format!("history: {summary}")),
            None => run::tell("history: no change matched"),
        }
    }

    /// Writes the paths, the branch, the changes, the skipped changes and the summary to `path` as JSON.
    ///
    /// # Errors
    /// The file cannot be written.
    pub fn write(&self, path: &Path) -> Result<(), Fault> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|error| Fault::new(format!("{} as a history: {error}", path.display())))?;
        std::fs::write(path, json + "\n").map_err(Fault::io(path))
    }
}

/// The headers of the changes git printed for the log above, or none when it printed another form.
fn headers(printed: &str) -> Option<Vec<Header>> {
    if printed.is_empty() {
        return Some(Vec::new());
    }
    (printed.strip_suffix('\0')?.split('\0'))
        .map(|record| {
            let mut header = record.strip_prefix('\x1e')?.splitn(3, '\x1f');
            let (commit, date, subject) = (header.next()?, header.next()?, header.next()?);
            Some(Header {
                commit: commit.to_owned(),
                date: date.to_owned(),
                subject: subject.to_owned(),
            })
        })
        .collect()
}

/// A line that a diff changed.
#[derive(Debug, PartialEq, Eq)]
struct Changed {
    /// Its line number in the text on its side, from 1.
    number: usize,
    /// Its text, without the diff's `-` or `+`.
    text: String,
}

/// One file of a diff: its names on each side, none for a side where it does not exist or when the diff names none, and the lines removed from the old text and added to the new.
#[derive(Debug, Default, PartialEq, Eq)]
struct FileDiff {
    old: Option<String>,
    new: Option<String>,
    removed: Vec<Changed>,
    added: Vec<Changed>,
}

/// The header lines of a diff that name nothing the counting needs.
const IGNORED: [&str; 9] = [
    "index ",
    "old mode ",
    "new mode ",
    "deleted file mode ",
    "new file mode ",
    "similarity index ",
    "rename from ",
    "rename to ",
    "Binary files ",
];

/// A reader of the diff that git printed with `-U0`, with `a/` and `b/` before each name, one line at a time. A binary file, an empty file and a rename with no change have no changed lines.
#[derive(Debug, Default)]
struct Parser {
    files: Vec<FileDiff>,
    /// In a hunk: the lines left to read on each side, and the number of the next line of each.
    removed_left: usize,
    added_left: usize,
    removed_at: usize,
    added_at: usize,
}

impl Parser {
    /// Reads the next `line`, or none when it is not a line of such a diff.
    fn push(&mut self, line: &str) -> Option<()> {
        if line.starts_with("\\ ") {
            return Some(());
        }
        // The hunk's own counts tell a changed line from a header, since a removed line `-- x` reads `--- x`.
        if self.removed_left + self.added_left > 0 {
            let file = self.files.last_mut()?;
            let (changed, left, at) = match line.chars().next()? {
                '-' => (
                    &mut file.removed,
                    &mut self.removed_left,
                    &mut self.removed_at,
                ),
                '+' => (&mut file.added, &mut self.added_left, &mut self.added_at),
                _ => return None,
            };
            if *left == 0 {
                return None;
            }
            changed.push(Changed {
                number: *at,
                text: line.get(1..)?.to_owned(),
            });
            *left -= 1;
            *at += 1;
        } else if let Some(name) = line.strip_prefix("--- ") {
            let name = name_in(name, "a/")?;
            self.files.last_mut()?.old = (name != NOT_THERE).then_some(name);
        } else if let Some(name) = line.strip_prefix("+++ ") {
            let name = name_in(name, "b/")?;
            self.files.last_mut()?.new = (name != NOT_THERE).then_some(name);
        } else if let Some(hunk) = line.strip_prefix("@@ -") {
            let file = self.files.last()?;
            file.old.as_ref().or(file.new.as_ref())?;
            let (ranges, _) = hunk.split_once(" @@")?;
            let (removed, added) = ranges.split_once(" +")?;
            (self.removed_at, self.removed_left) = range(removed)?;
            (self.added_at, self.added_left) = range(added)?;
        } else if line.starts_with("diff --git ") {
            self.files.push(FileDiff::default());
        } else if !IGNORED.iter().any(|header| line.starts_with(header)) {
            return None;
        }
        Some(())
    }

    /// The files read, or none when the last hunk is short of lines.
    fn finish(self) -> Option<Vec<FileDiff>> {
        (self.removed_left + self.added_left == 0).then_some(self.files)
    }
}

/// What git names a file on a side where it does not exist.
const NOT_THERE: &str = "/dev/null";

/// The name in a `---` or `+++` line, or `/dev/null`. None when the name does not read, as a name git quotes does not: git ends a name that holds a space with a tab.
fn name_in(name: &str, side: &str) -> Option<String> {
    let name = name.trim_end_matches('\t');
    if name == NOT_THERE {
        return Some(name.to_owned());
    }
    name.strip_prefix(side).map(str::to_owned)
}

/// The first line and the number of lines of a hunk's side, as `a,b` or `a`, which is one line.
fn range(text: &str) -> Option<(usize, usize)> {
    match text.split_once(',') {
        Some((first, count)) => Some((first.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// A side of a file's change: the old text or the new.
#[derive(Debug, Clone, Copy)]
enum Side {
    Old,
    New,
}

/// The size of the diff `files`, with the files under `paths` counted as inside. `kinds` gives the kind of each line of a file's text on a side, and is asked only for a file whose line kinds need its text, with a changed line on that side. Each side takes its file's kind from its own name.
fn size(
    files: &[FileDiff],
    paths: &[Within],
    mut kinds: impl FnMut(Side, &str, File) -> Result<Vec<Kind>, Fault>,
) -> Result<Size, Fault> {
    let mut size = Size::default();
    for file in files {
        size.files += 1;
        let Some(path) = file.new.as_deref().or(file.old.as_deref()).map(Path::new) else {
            continue;
        };
        let inside = paths.is_empty() || paths.iter().any(|within| within.holds(path));
        let sides = [
            (Side::Old, &file.old, &file.removed),
            (Side::New, &file.new, &file.added),
        ];
        for (side, name, changed) in sides {
            if changed.is_empty() {
                continue;
            }
            let kind = File::of(name.as_deref().map_or(path, Path::new));
            let text = if kind.needs_text() {
                let name = name.as_deref().ok_or_else(|| {
                    Fault::new(format!(
                        "a diff changes lines of {} on a side it lacks",
                        path.display()
                    ))
                })?;
                Some(kinds(side, name, kind)?)
            } else {
                None
            };
            let mut walk = kind.walk();
            let one = match side {
                Side::Old => Churn {
                    added: 0,
                    removed: 1,
                },
                Side::New => Churn {
                    added: 1,
                    removed: 0,
                },
            };
            for line in changed {
                let found = match &text {
                    Some(text) => (line.number.checked_sub(1))
                        .and_then(|index| text.get(index))
                        .copied(),
                    None => Some(walk.kind(&line.text)),
                };
                let found = found.ok_or_else(|| {
                    Fault::new(format!(
                        "a diff changes line {} past a file's end",
                        line.number
                    ))
                })?;
                size.lines.slot(found).add(one);
                if !inside {
                    size.outside.add(one);
                }
            }
        }
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn within(path: &str) -> Within {
        Within::try_from(PathBuf::from(path)).unwrap()
    }

    fn churn(added: u32, removed: u32) -> Churn {
        Churn { added, removed }
    }

    fn parse(printed: &str) -> Option<Vec<FileDiff>> {
        let mut parser = Parser::default();
        for line in printed.lines() {
            parser.push(line)?;
        }
        parser.finish()
    }

    #[test]
    fn a_log_is_headers_and_another_form_is_no_read() {
        let headers =
            headers("\x1eaaa\x1f2026-11-20\x1fFix it\0\x1ebbb\x1f2026-11-19\x1fNext\0").unwrap();
        assert_eq!(headers.len(), 2);
        assert_eq!(headers[0].subject, "Fix it");
        assert_eq!(headers[1].commit, "bbb");
        assert_eq!(super::headers(""), Some(Vec::new()));
        assert_eq!(super::headers("aaa\x1fd\x1fs\0"), None);
    }

    #[test]
    fn a_diff_reads_by_its_hunk_counts() {
        let printed = "diff --git a/a b/a\n\
            index 1..2 100644\n\
            --- a/a\n\
            +++ b/a\n\
            @@ -3,2 +3 @@ fn context\n\
            --- x\n\
            -old\n\
            \\ No newline at end of file\n\
            +new\n\
            diff --git a/old name b/new name\n\
            similarity index 90%\n\
            rename from old name\n\
            rename to new name\n\
            --- a/old name\t\n\
            +++ b/new name\t\n\
            @@ -0,0 +1,2 @@\n\
            +p\n\
            +\n\
            diff --git a/logo.png b/logo.png\n\
            Binary files a/logo.png and b/logo.png differ\n\
            diff --git a/gone b/gone\n\
            deleted file mode 100644\n\
            --- a/gone\n\
            +++ /dev/null\n\
            @@ -1 +0,0 @@\n\
            -z\n";
        let files = parse(printed).unwrap();
        assert_eq!(files.len(), 4);
        let line = |number, text: &str| Changed {
            number,
            text: text.to_owned(),
        };
        assert_eq!(files[0].removed, [line(3, "-- x"), line(4, "old")]);
        assert_eq!(files[0].added, [line(3, "new")]);
        let names = |file: &FileDiff| (file.old.clone(), file.new.clone());
        assert_eq!(
            names(&files[1]),
            (Some("old name".to_owned()), Some("new name".to_owned()))
        );
        assert_eq!(files[1].added, [line(1, "p"), line(2, "")]);
        assert_eq!(files[2], FileDiff::default());
        assert_eq!(names(&files[3]), (Some("gone".to_owned()), None));
        assert_eq!(parse("diff --git a/a b/a\nstray\n"), None);
        assert_eq!(
            parse("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,0 @@\n-x\n"),
            None
        );
    }

    #[test]
    fn a_changed_line_counts_as_its_kind_in_the_text_on_its_side() {
        // The test module's body changes, and a line of code goes in above it.
        let old = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n";
        let new = "fn a() {}\nfn b() {}\n#[cfg(test)]\nmod tests {\n    fn u() {}\n}\n";
        let printed = "diff --git a/crates/a/src/lib.rs b/crates/a/src/lib.rs\n\
            --- a/crates/a/src/lib.rs\n\
            +++ b/crates/a/src/lib.rs\n\
            @@ -1,0 +2 @@\n\
            +fn b() {}\n\
            @@ -4 +5 @@\n\
            -    fn t() {}\n\
            +    fn u() {}\n\
            diff --git a/README.md b/README.md\n\
            --- a/README.md\n\
            +++ b/README.md\n\
            @@ -0,0 +1,2 @@\n\
            +# A\n\
            +\n\
            diff --git a/Cargo.lock b/Cargo.lock\n\
            --- a/Cargo.lock\n\
            +++ b/Cargo.lock\n\
            @@ -0,0 +1 @@\n\
            +x\n\
            diff --git a/crates/a/src/z.sh b/crates/a/src/z.sh\n\
            --- a/crates/a/src/z.sh\n\
            +++ b/crates/a/src/z.sh\n\
            @@ -0,0 +1,2 @@\n\
            +ls\n\
            +\n\
            diff --git a/crates/a/old.md b/crates/a/new.sh\n\
            --- a/crates/a/old.md\n\
            +++ b/crates/a/new.sh\n\
            @@ -1 +1 @@\n\
            -# x\n\
            +ls\n";
        let files = parse(printed).unwrap();
        let size = size(&files, &[within("crates")], |side, path, file| {
            assert_eq!(path, "crates/a/src/lib.rs");
            let mut walk = file.walk();
            let text = match side {
                Side::Old => old,
                Side::New => new,
            };
            Ok(text.lines().map(|line| walk.kind(line)).collect())
        })
        .unwrap();
        assert_eq!(size.files, 5);
        let expected = ByKind {
            code: churn(3, 0),
            tests: churn(1, 1),
            docs: churn(2, 1),
            blank: churn(1, 0),
            other: churn(1, 0),
        };
        assert_eq!(size.lines, expected);
        assert_eq!(size.outside, churn(3, 0));
    }

    #[test]
    fn the_spread_is_by_nearest_rank() {
        assert_eq!(
            Spread::of(vec![4, 1, 3, 2]),
            Some(Spread { median: 2, p75: 3 })
        );
        assert_eq!(Spread::of(Vec::new()), None);
    }
}
