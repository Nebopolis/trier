use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use cargo_metadata::CompilerMessage;
use cargo_metadata::diagnostic::{Diagnostic, DiagnosticLevel, DiagnosticSpan};

use crate::report::{Code, Compiler, Finding, Severity, Site};

/// Reads the compiler's messages in one workspace into findings: one per compiler diagnostic, once however many targets report it.
#[derive(Debug)]
pub(crate) struct Diagnostics {
    /// The root, which a site's path starts from.
    root: PathBuf,
    /// The workspace's folder from the root, which rustc's relative paths start from.
    workspace: PathBuf,
    /// Each diagnostic any run read, by a hash of it and its finding.
    ever: HashSet<u64>,
    /// Each diagnostic the current run read.
    run: HashSet<u64>,
}

/// A compiler diagnostic as a run reads it.
pub(crate) struct Read {
    pub(crate) finding: Finding,
    /// Whether the current run read it before.
    pub(crate) again: bool,
    /// Whether no run read it before.
    pub(crate) new: bool,
}

impl Diagnostics {
    pub(crate) fn new(root: &Path, workspace: &Path) -> Diagnostics {
        Diagnostics {
            root: root.to_path_buf(),
            workspace: workspace.to_path_buf(),
            ever: HashSet::new(),
            run: HashSet::new(),
        }
    }

    /// Starts a new run, which has read nothing yet.
    pub(crate) fn start_run(&mut self) {
        self.run.clear();
    }

    fn finding(&self, diagnostic: &Diagnostic, warning: Severity) -> Option<Finding> {
        let primary = diagnostic.spans.iter().find(|span| span.is_primary);
        // The rendered message still names a code that reads as neither a lint nor an error.
        let code: Option<Code> = (diagnostic.code.as_ref()).and_then(|code| code.code.parse().ok());
        if primary.is_none() && code.is_none() && is_closing_count(&diagnostic.message) {
            return None;
        }
        let severity = match diagnostic.level {
            DiagnosticLevel::Error | DiagnosticLevel::Ice => Severity::Error,
            DiagnosticLevel::Warning => warning,
            // What rustc notes after a compile's diagnostics, such as where an error's code is explained.
            DiagnosticLevel::FailureNote => return None,
            _ => Severity::Note,
        };
        let site = primary.and_then(|span| self.site(span));
        let message = diagnostic
            .rendered
            .as_deref()
            .unwrap_or(&diagnostic.message);
        Some(Finding::new(Compiler { code }, severity, site, message))
    }

    /// The span's place from the root, followed through macro expansions out of files outside it.
    fn site(&self, span: &DiagnosticSpan) -> Option<Site> {
        let file = Path::new(&span.file_name);
        Site::of_compiler(&self.root, &self.workspace, file, span.line_start)
            .or_else(|| self.site(&span.expansion.as_ref()?.span))
    }

    /// The finding `message` holds, a warning taking the severity `warning`, and when it was read before; none when it is rustc's closing count or note of a compile.
    pub(crate) fn read(&mut self, message: &CompilerMessage, warning: Severity) -> Option<Read> {
        let diagnostic = &message.message;
        let finding = self.finding(diagnostic, warning)?;
        // Each target that compiles a file reports its diagnostics whole, spans included, so two that differ in any field are two.
        let mut hasher = DefaultHasher::new();
        (&finding, diagnostic).hash(&mut hasher);
        let hash = hasher.finish();
        Some(Read {
            finding,
            again: !self.run.insert(hash),
            new: self.ever.insert(hash),
        })
    }
}

/// Whether `message` is rustc's closing count of a compile: `aborting due to N previous errors`, `N warnings emitted`, or both joined by `; `.
fn is_closing_count(message: &str) -> bool {
    let errors = |text: &str| counted(text, "aborting due to ", "previous error", "");
    let warnings = |text: &str| counted(text, "", "warning", " emitted");
    match message.split_once("; ") {
        Some((before, after)) => errors(before) && warnings(after),
        None => errors(message) || warnings(message),
    }
}

/// Whether `text` is `before`, a count, a space, `noun` with an `s` when the count is not 1, and `after`.
fn counted(text: &str, before: &str, noun: &str, after: &str) -> bool {
    let Some((count, rest)) = (text.strip_prefix(before)).and_then(|text| text.split_once(' '))
    else {
        return false;
    };
    let Ok(count) = count.parse::<u64>() else {
        return false;
    };
    let plural = if count == 1 { "" } else { "s" };
    rest == format!("{noun}{plural}{after}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diagnostic_reads_graded_with_its_site_once_and_only_its_closing_count_is_dropped() {
        let lint = br#"{"reason":"compiler-message","package_id":"path+file:///r/crates/w/a#0.1.0","manifest_path":"/r/crates/w/a/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"a","src_path":"/r/crates/w/a/src/lib.rs","edition":"2024","doc":true,"doctest":true,"test":true},"message":{"rendered":"warning: unused","$message_type":"diagnostic","children":[],"code":{"code":"clippy::needless_return","explanation":null},"level":"warning","message":"unused","spans":[{"byte_end":1,"byte_start":0,"column_end":2,"column_start":1,"expansion":null,"file_name":"a/src/lib.rs","is_primary":true,"label":null,"line_end":3,"line_start":3,"suggested_replacement":null,"suggestion_applicability":null,"text":[]}]}}"#;
        let unspanned = br#"{"reason":"compiler-message","package_id":"path+file:///r/crates/w/a#0.1.0","manifest_path":"/r/crates/w/a/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"a","src_path":"/r/crates/w/a/src/lib.rs","edition":"2024","doc":true,"doctest":true,"test":true},"message":{"rendered":"error: linking with `cc` failed","$message_type":"diagnostic","children":[],"code":null,"level":"error","message":"linking with `cc` failed","spans":[]}}"#;
        let count = br#"{"reason":"compiler-message","package_id":"path+file:///r/crates/w/a#0.1.0","manifest_path":"/r/crates/w/a/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"a","src_path":"/r/crates/w/a/src/lib.rs","edition":"2024","doc":true,"doctest":true,"test":true},"message":{"rendered":"error: aborting due to 2 previous errors; 1 warning emitted","$message_type":"diagnostic","children":[],"code":null,"level":"error","message":"aborting due to 2 previous errors; 1 warning emitted","spans":[]}}"#;
        let [lint, unspanned, count] = [&lint[..], &unspanned[..], &count[..]]
            .map(|line| serde_json::from_slice::<CompilerMessage>(line).unwrap());
        let mut diagnostics = Diagnostics::new(Path::new("/r"), Path::new("crates/w"));
        let warning = Severity::Error;
        let at = trier_facts::Pos {
            file: PathBuf::from("crates/w/a/src/lib.rs"),
            line: 3,
            col: 1,
        };
        let first = Finding::new(
            Compiler {
                code: Some("clippy::needless_return".parse().unwrap()),
            },
            Severity::Error,
            Some(Site::from(at)),
            "warning: unused",
        );
        diagnostics.start_run();
        let read = diagnostics.read(&lint, warning).unwrap();
        assert_eq!(read.finding, first);
        assert!(!read.again && read.new);
        assert!(diagnostics.read(&lint, warning).unwrap().again);
        let mut beside = lint.clone();
        beside.message.spans[0].column_start = 9;
        assert!(diagnostics.read(&beside, warning).unwrap().new);
        diagnostics.start_run();
        let earlier = diagnostics.read(&lint, warning).unwrap();
        assert!(!earlier.again && !earlier.new);
        let unsited = Finding::new(
            Compiler::default(),
            Severity::Error,
            None,
            "error: linking with `cc` failed",
        );
        assert_eq!(
            diagnostics.read(&unspanned, warning).unwrap().finding,
            unsited
        );
        assert!(diagnostics.read(&count, warning).is_none());
    }
}
