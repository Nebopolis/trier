//! The one report form: each finding with its severity, site and check, one page of them, and the run's verdict as it is printed. A program's checks hold [`Compiler`] as one of theirs, so its findings and the compiler's read alike.

use std::borrow::Cow;
use std::fmt;
use std::io::Write as _;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Serialize;
use serde::ser::SerializeStruct as _;
use trier_facts::{LintName, Malformed, Pos};

use crate::fault::{Fault, Fix};
use crate::run::{Found, tell};

/// The most findings one page of a report shows.
const KEPT: usize = 64;
/// The most bytes an excerpt holds: of one finding's message, and of a program's output kept for a fault.
const EXCERPT: usize = 2048;

/// How much a finding matters: only errors fail a run. A report lists errors first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// It fails the run.
    Error,
    /// It is reported and fails nothing.
    Warning,
    /// It says what the run found or did.
    Note,
}

impl Severity {
    /// Its name, which the JSON and stderr share.
    fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }
}

impl Serialize for Severity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// A diagnostic's code as the compiler or clippy prints it: a lint's name, or an error's code.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Code {
    /// The lint that fired, such as `clippy::needless_return`.
    Lint(LintName),
    /// The compiler's error, such as `E0308`.
    Error(ErrorCode),
}

impl std::str::FromStr for Code {
    type Err = Malformed;

    /// An error's code when the text is `E` and four digits, else a lint's name.
    fn from_str(written: &str) -> Result<Code, Malformed> {
        let digits = written.strip_prefix('E').unwrap_or_default();
        if digits.len() == 4 && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            Ok(Code::Error(ErrorCode(written.to_owned())))
        } else {
            written.parse().map(Code::Lint)
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Code::Lint(name) => write!(f, "{name}"),
            Code::Error(ErrorCode(code)) => f.write_str(code),
        }
    }
}

impl Serialize for Code {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A compiler error's code: `E` and four digits.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ErrorCode(String);

/// At most [`EXCERPT`] bytes of some text: its head or its tail, cut at a character, with a count of the bytes left out. A push holds at most twice the limit while it lands.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Excerpt {
    held: Vec<u8>,
    left_out: usize,
    keeps: End,
}

/// Which end of the text an excerpt keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum End {
    Head,
    Tail,
}

impl Excerpt {
    /// An empty excerpt that keeps the first bytes pushed.
    pub(crate) fn head() -> Excerpt {
        Excerpt {
            held: Vec::new(),
            left_out: 0,
            keeps: End::Head,
        }
    }

    /// An empty excerpt that keeps the last bytes pushed.
    #[must_use]
    pub fn tail() -> Excerpt {
        Excerpt {
            keeps: End::Tail,
            ..Excerpt::head()
        }
    }

    /// Takes `bytes` after what was pushed, keeping only the end the excerpt keeps.
    pub fn push(&mut self, bytes: &[u8]) {
        match self.keeps {
            End::Head => {
                let room = EXCERPT.saturating_sub(self.held.len()).min(bytes.len());
                self.held.extend_from_slice(&bytes[..room]);
                self.left_out = self.left_out.saturating_add(bytes.len() - room);
            }
            End::Tail => {
                let (passed, kept) = bytes.split_at(bytes.len().saturating_sub(EXCERPT));
                self.held.extend_from_slice(kept);
                let over = self.held.len().saturating_sub(EXCERPT);
                self.held.drain(..over);
                self.left_out = (self.left_out)
                    .saturating_add(passed.len())
                    .saturating_add(over);
            }
        }
    }

    /// Whether nothing was pushed.
    pub(crate) fn is_empty(&self) -> bool {
        self.held.is_empty() && self.left_out == 0
    }

    /// The text after a colon, trimmed at its end, as a message ends with what a program printed; nothing when nothing was pushed.
    #[must_use]
    pub fn after_colon(&self) -> impl fmt::Display + '_ {
        AfterColon(self)
    }

    /// The text held, cut at a character, and the count of bytes left out at the end that was cut.
    fn cut(&self) -> (Cow<'_, str>, usize) {
        let whole = match self.keeps {
            End::Head => match std::str::from_utf8(&self.held) {
                Err(error) if error.error_len().is_none() => &self.held[..error.valid_up_to()],
                Ok(_) | Err(_) => &self.held,
            },
            End::Tail => {
                // A UTF-8 continuation byte is 0b10xx_xxxx.
                let start = (self.held.iter())
                    .take_while(|byte| *byte & 0xc0 == 0x80)
                    .count();
                &self.held[start..]
            }
        };
        let left_out = self.left_out + (self.held.len() - whole.len());
        (String::from_utf8_lossy(whole), left_out)
    }
}

/// The text held, cut at a character, with the count of bytes left out at the end that was cut.
impl fmt::Display for Excerpt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (text, left_out) = self.cut();
        match (left_out, self.keeps) {
            (0, _) => f.write_str(&text),
            (_, End::Head) => write!(f, "{text} […{left_out} bytes left out]"),
            (_, End::Tail) => write!(f, "[…{left_out} bytes left out] {text}"),
        }
    }
}

/// An excerpt after a colon.
struct AfterColon<'e>(&'e Excerpt);

impl fmt::Display for AfterColon<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return Ok(());
        }
        write!(f, ": {}", self.0.to_string().trim_end())
    }
}

/// A finding's message: the text held, and apart from it the count of bytes left out.
impl Serialize for Excerpt {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (text, left_out) = self.cut();
        let mut message = serializer.serialize_struct("Excerpt", 2)?;
        message.serialize_field("message", &text)?;
        message.serialize_field("bytes_left_out", &left_out)?;
        message.end()
    }
}

/// The check of a compiler or clippy diagnostic, with its code when it has one; with none, also the check of a build that failed with no diagnostic of its own. A program's checks tag it `compiler`.
#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Compiler {
    pub(crate) code: Option<Code>,
}

impl Compiler {
    /// The lint that fired, for a diagnostic of a lint.
    #[must_use]
    pub fn lint(&self) -> Option<&LintName> {
        match &self.code {
            Some(Code::Lint(name)) => Some(name),
            Some(Code::Error(_)) | None => None,
        }
    }
}

/// Its code, or `compiler` when it has none.
impl fmt::Display for Compiler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.code {
            Some(code) => write!(f, "{code}"),
            None => f.write_str("compiler"),
        }
    }
}

/// Where a finding points: a path from the root, and a line from 1 when one is known.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Site {
    path: PathBuf,
    line: Option<NonZeroU32>,
}

impl Site {
    /// The file at `path` with no line.
    pub fn file(path: impl Into<PathBuf>) -> Site {
        Site {
            path: path.into(),
            line: None,
        }
    }

    /// Its path from the root.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Its line from 1, when one is known.
    #[must_use]
    pub fn line(&self) -> Option<NonZeroU32> {
        self.line
    }

    /// The site of a file the compiler or rustdoc names while building the workspace at `workspace` from `root`: an absolute name from `root` by [`trier_facts::in_checkout`], a relative one from the workspace's folder; none outside `root`.
    pub fn of_compiler(root: &Path, workspace: &Path, file: &Path, line: usize) -> Option<Site> {
        let path = if file.is_absolute() {
            trier_facts::in_checkout(root, file)?.to_path_buf()
        } else {
            workspace.join(file)
        };
        Some(Site {
            path,
            line: u32::try_from(line).ok().and_then(NonZeroU32::new),
        })
    }
}

/// The site of a fact's position: its file and line, without its column.
impl From<Pos> for Site {
    fn from(at: Pos) -> Site {
        Site {
            path: at.file,
            line: NonZeroU32::new(at.line),
        }
    }
}

impl fmt::Display for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())?;
        match self.line {
            Some(line) => write!(f, ":{line}"),
            None => Ok(()),
        }
    }
}

/// One finding: what a check of `C` said, how much it matters, and where. Findings order by severity, then site, then check, the order every report lists them in.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Finding<C = Compiler> {
    severity: Severity,
    site: Option<Site>,
    #[serde(flatten)]
    check: C,
    #[serde(flatten)]
    message: Excerpt,
    /// The fix of a requirement not met, held apart from the message so no length of the message cuts it.
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<Fix>,
}

impl<C> Finding<C> {
    /// A finding whose message is the head of `message`.
    pub fn new(check: C, severity: Severity, site: Option<Site>, message: &str) -> Finding<C> {
        let mut head = Excerpt::head();
        head.push(message.as_bytes());
        Finding {
            check,
            severity,
            site,
            message: head,
            fix: None,
        }
    }

    /// This finding with `fix` held apart from its message.
    #[must_use]
    pub fn fixed(self, fix: Option<&Fix>) -> Finding<C> {
        Finding {
            fix: fix.cloned(),
            ..self
        }
    }

    /// An error whose message is `output`, the tail of a program's output, which ends with what went wrong.
    pub fn of_output(check: C, output: Excerpt) -> Finding<C> {
        Finding {
            check,
            severity: Severity::Error,
            site: None,
            message: output,
            fix: None,
        }
    }

    /// Whether it fails the run.
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// How much it matters.
    pub fn severity(&self) -> Severity {
        self.severity
    }

    /// Where it points, when it points at a place.
    pub fn site(&self) -> Option<&Site> {
        self.site.as_ref()
    }

    /// The check it comes from.
    pub fn check(&self) -> &C {
        &self.check
    }

    /// What it says, without its fix.
    pub fn message(&self) -> &Excerpt {
        &self.message
    }

    /// This finding under the check `D` that holds `C` as one of its own.
    pub fn under<D>(self) -> Finding<D>
    where
        C: Into<D>,
    {
        Finding {
            severity: self.severity,
            site: self.site,
            check: self.check.into(),
            message: self.message,
            fix: self.fix,
        }
    }
}

impl<C: fmt::Display> fmt::Display for Finding<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}[{}]", self.severity.name(), self.check)?;
        if let Some(site) = &self.site {
            write!(f, " {site}")?;
        }
        write!(f, ": {}", with_fix(&self.message, self.fix.as_ref()))
    }
}

/// `fault`, then the fix of the requirement it says is not met when it says one.
#[must_use]
pub fn fixed(fault: &Fault) -> impl fmt::Display + '_ {
    with_fix(fault, fault.fix())
}

/// `message`, then `fix` when there is one, for a finding and a fault alike. A report's JSON holds the fix apart, as `fix`.
fn with_fix<'m>(message: &'m dyn fmt::Display, fix: Option<&'m Fix>) -> impl fmt::Display + 'm {
    /// A message and its fix.
    struct Fixed<'m>(&'m dyn fmt::Display, Option<&'m Fix>);

    impl fmt::Display for Fixed<'_> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{}", self.0)?;
            match self.1 {
                Some(fix) => write!(f, "; fix: {fix}"),
                None => Ok(()),
            }
        }
    }

    Fixed(message, fix)
}

/// A count of findings by severity, kept or not.
#[derive(Debug, Default, Serialize)]
struct Counts {
    errors: u32,
    warnings: u32,
    notes: u32,
}

/// One page of a run's findings in their order: at most [`KEPT`] findings after the first `from`. It holds only the findings up to its end, so its memory follows the page asked for, not the run.
#[derive(Debug)]
struct Page<C> {
    /// How many findings, in order, come before the page.
    from: u32,
    /// The least findings pushed so far, in order, at most `from + KEPT`.
    held: Vec<Finding<C>>,
    /// How many findings were pushed.
    pushed: u32,
}

impl<C: Ord> Page<C> {
    /// The page after the first `from` findings in order.
    fn starting(from: u32) -> Page<C> {
        Page {
            from,
            held: Vec::new(),
            pushed: 0,
        }
    }

    /// The most findings held: those before the page and the page's own.
    fn end(&self) -> usize {
        usize::try_from(self.from)
            .unwrap_or(usize::MAX)
            .saturating_add(KEPT)
    }

    /// Ranks `finding` among those held, and keeps only the first [`Page::end`] of them.
    fn push(&mut self, finding: Finding<C>) {
        self.pushed = self.pushed.saturating_add(1);
        let at = self.held.partition_point(|held| *held <= finding);
        if at < self.end() {
            self.held.insert(at, finding);
            self.held.truncate(self.end());
        }
    }

    /// The findings on the page, in order.
    fn shown(&self) -> &[Finding<C>] {
        let from = usize::try_from(self.from).unwrap_or(usize::MAX);
        self.held.get(from..).unwrap_or_default()
    }

    /// How many findings come after the page.
    fn left_out(&self) -> u32 {
        let held = u32::try_from(self.held.len()).unwrap_or(u32::MAX);
        self.pushed.saturating_sub(held)
    }

    /// The `from` of the next page; none when this is the last.
    fn next_from(&self) -> Option<u32> {
        let shown = u32::try_from(self.shown().len()).unwrap_or(u32::MAX);
        (self.left_out() > 0).then(|| self.from.saturating_add(shown))
    }
}

/// A run's findings of the checks `C` while it runs, one page of them kept, so its memory follows the page asked for, not the run. It serializes as the report form gives it: the counts, the page's place, and its findings.
#[derive(Debug)]
pub struct Report<C> {
    page: Page<C>,
    counts: Counts,
}

impl<C: Ord> Report<C> {
    /// An empty report that keeps the page after the first `from` findings in order.
    #[must_use]
    pub fn new(from: u32) -> Report<C> {
        Report {
            page: Page::starting(from),
            counts: Counts::default(),
        }
    }

    /// Counts `finding`, and keeps it when it falls on the page.
    pub fn push<F: Into<C>>(&mut self, finding: Finding<F>) {
        let count = match finding.severity {
            Severity::Error => &mut self.counts.errors,
            Severity::Warning => &mut self.counts.warnings,
            Severity::Note => &mut self.counts.notes,
        };
        *count = count.saturating_add(1);
        self.page.push(finding.under());
    }

    /// The findings on the page, in order.
    #[must_use]
    pub fn findings(&self) -> &[Finding<C>] {
        self.page.shown()
    }

    /// How many findings come after the page.
    #[must_use]
    pub fn left_out(&self) -> u32 {
        self.page.left_out()
    }

    /// The `from` of the next page; none when this is the last.
    #[must_use]
    pub fn next_from(&self) -> Option<u32> {
        self.page.next_from()
    }

    /// Whether any finding pushed is an error, so the run failed.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.counts.errors > 0
    }

    /// How many errors, warnings and notes were pushed, in words.
    #[must_use]
    pub fn counts(&self) -> impl fmt::Display + '_ {
        let Counts {
            errors,
            warnings,
            notes,
        } = &self.counts;
        format!("{errors} errors, {warnings} warnings, {notes} notes")
    }
}

impl<C: Ord + From<Compiler>> Found for Report<C> {
    type Check = C;

    fn push(&mut self, finding: Finding<C>) {
        Report::push(self, finding);
    }
}

impl<C: Ord + Serialize> Serialize for Report<C> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        /// The report as it is written.
        #[derive(Serialize)]
        struct Written<'r, C> {
            #[serde(flatten)]
            counts: &'r Counts,
            /// How many findings, in order, come before this page.
            from: u32,
            /// How many come after it.
            left_out: u32,
            /// The `from` that lists the next page; none on the last.
            next_from: Option<u32>,
            findings: &'r [Finding<C>],
        }

        Written {
            counts: &self.counts,
            from: self.page.from,
            left_out: self.left_out(),
            next_from: self.next_from(),
            findings: self.findings(),
        }
        .serialize(serializer)
    }
}

/// What a run decided.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Verdict {
    Passed,
    Findings,
    #[serde(rename = "no-verdict")]
    Undecided,
}

/// The report as it is printed: the verdict, the page, and the fault with its fix when there is no verdict.
#[derive(Serialize)]
struct Printed<'r, C: Ord + Serialize> {
    verdict: Verdict,
    #[serde(flatten)]
    report: &'r Report<C>,
    fault: Option<String>,
    /// The fix of the requirement the fault says is not met, held apart from it as a finding's is.
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<&'r Fix>,
}

/// Runs `work` into a report that keeps the page after the first `from` findings, and prints how it ended: the page's findings and the counts on stderr, and the report as one line of JSON on stdout. Its exit code is 0 when it passed, 1 on findings, and 2 with no verdict or when the JSON is not written.
pub fn run<C: Ord + Serialize + fmt::Display>(
    from: u32,
    work: impl FnOnce(&mut Report<C>) -> Result<(), Fault>,
) -> ExitCode {
    let mut report = Report::new(from);
    let fault = work(&mut report).err();
    for finding in report.findings() {
        eprintln!("{finding}");
    }
    if let Some(next) = report.next_from() {
        tell(format!(
            "{} more findings left out; run again with --from {next} for the next page",
            report.left_out()
        ));
    }
    if let Some(fault) = &fault {
        tell_no_verdict(fault);
    }
    let verdict = match &fault {
        Some(_) => Verdict::Undecided,
        None if report.failed() => Verdict::Findings,
        None => Verdict::Passed,
    };
    let said = match verdict {
        Verdict::Passed => "passed",
        Verdict::Findings => "findings",
        Verdict::Undecided => "no verdict",
    };
    tell(format!("{said}: {}", report.counts()));
    let printed = Printed {
        verdict,
        report: &report,
        fault: fault.as_ref().map(ToString::to_string),
        fix: fault.as_ref().and_then(Fault::fix),
    };
    let mut out = std::io::stdout().lock();
    let written = serde_json::to_writer(&mut out, &printed)
        .ok()
        .and_then(|()| writeln!(out).ok());
    match (written, verdict) {
        (Some(()), Verdict::Passed) => ExitCode::SUCCESS,
        (Some(()), Verdict::Findings) => ExitCode::from(1),
        (None, _) | (Some(()), Verdict::Undecided) => ExitCode::from(2),
    }
}

/// Prints on stderr that `fault` left the run with no verdict.
fn tell_no_verdict(fault: &Fault) {
    tell(format!("no verdict: {}", fixed(fault)));
}

/// Ends a run that prints no report with no verdict for `fault`: it says so on stderr, and exits 2.
pub fn unreported(fault: &Fault) -> ExitCode {
    tell_no_verdict(fault);
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_keeps_its_page_and_counts_the_rest() {
        let mut report = Report::<Compiler>::new(0);
        for _ in 0..KEPT + 3 {
            report.push(Finding::new(
                Compiler::default(),
                Severity::Error,
                None,
                "x",
            ));
        }
        report.push(Finding::new(Compiler::default(), Severity::Note, None, "y"));
        assert_eq!(report.findings().len(), KEPT);
        assert_eq!(report.left_out(), 4);
        assert_eq!(report.counts.errors, u32::try_from(KEPT + 3).unwrap());
        assert!(report.failed());
    }

    #[test]
    fn a_page_holds_its_place_in_order_whatever_order_findings_come_in() {
        let finding = |line: u32| {
            let site = Site {
                path: PathBuf::from("a.rs"),
                line: NonZeroU32::new(line),
            };
            Finding::new(Compiler::default(), Severity::Error, Some(site), "x")
        };
        let mut page = Page::starting(u32::try_from(KEPT).unwrap());
        for line in (1..=u32::try_from(KEPT * 3).unwrap()).rev() {
            page.push(finding(line));
        }
        let shown = page.shown();
        assert_eq!(shown.len(), KEPT);
        assert_eq!(shown[0], finding(u32::try_from(KEPT).unwrap() + 1));
        assert_eq!(page.left_out(), u32::try_from(KEPT).unwrap());
        assert_eq!(page.next_from(), Some(u32::try_from(KEPT * 2).unwrap()));
    }

    #[test]
    fn an_excerpt_is_cut_at_a_character_and_counts_the_rest() {
        // Each `é` is two bytes, so the limit splits one `é` at each end.
        let text = format!("a{}b", "é".repeat(EXCERPT / 2));
        let mut head = Excerpt::head();
        let mut tail = Excerpt::tail();
        for piece in text.as_bytes().chunks(3) {
            head.push(piece);
            tail.push(piece);
        }
        let mut whole = Excerpt::tail();
        whole.push(text.as_bytes());
        assert_eq!(whole, tail);
        let (head, head_left_out) = head.cut();
        let (tail, tail_left_out) = tail.cut();
        assert!(!head.contains('\u{fffd}') && !tail.contains('\u{fffd}'));
        assert!(head.ends_with('é') && tail.starts_with('é'));
        assert_eq!((head_left_out, tail_left_out), (3, 3));
    }
}
