use std::collections::BTreeMap;
use std::ops::Add;
use std::path::Path;

use serde::{Deserialize, Serialize};
use trier_facts::CrateName;

use super::facts::Gathered;
use trier_run::fault::Fault;

/// A count of lines of each kind: a file's, a crate's, or the net change between two of a file's texts.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Lines {
    code: i64,
    docs: i64,
    tests: i64,
    blank: i64,
}

/// What a file is, from its path: a test file, a doc file, data (lock files, data, config, images), Rust source whose lines differ in kind, or other source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum File {
    Tests,
    Docs,
    Data,
    Rust,
    Source,
}

impl File {
    /// The kind of the file at `path`, from the root. A test inside a source file is not seen here: [`Walk`] sees it in a Rust file. A Rust file whose stem is `tests` is a test file.
    pub(crate) fn of(path: &Path) -> File {
        const TEST_FOLDERS: [&str; 9] = [
            "tests",
            "benches",
            "test",
            "__tests__",
            "spec",
            "specs",
            "testdata",
            "fixture",
            "fixtures",
        ];
        const DOC_EXTENSIONS: [&str; 4] = ["md", "markdown", "rst", "adoc"];
        const DOC_NAMES: [&str; 4] = ["README", "LICENSE", "CHANGELOG", "CONTRIBUTING"];
        const DATA_EXTENSIONS: [&str; 14] = [
            "lock", "json", "jsonl", "yaml", "yml", "toml", "csv", "svg", "png", "jpg", "jpeg",
            "gif", "ico", "snap",
        ];
        let name = path.file_name().map(|name| name.to_string_lossy());
        let name = name.as_deref().unwrap_or_default();
        let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
        let extension = extension.to_ascii_lowercase();
        let extension = extension.as_str();
        let in_test_folder = (path.parent().into_iter().flat_map(Path::components)).any(|part| {
            TEST_FOLDERS
                .iter()
                .any(|folder| part.as_os_str() == *folder)
        });
        if in_test_folder
            || (extension == "rs" && stem == "tests")
            || ["_test", "_spec", "Test", "Tests"]
                .iter()
                .any(|end| stem.ends_with(end))
            || stem.starts_with("test_")
            || name.contains(".test.")
            || name.contains(".spec.")
        {
            File::Tests
        } else if DOC_EXTENSIONS.contains(&extension)
            || DOC_NAMES.iter().any(|start| name.starts_with(start))
        {
            File::Docs
        } else if name == "go.sum" || DATA_EXTENSIONS.contains(&extension) {
            File::Data
        } else if extension == "rs" {
            File::Rust
        } else {
            File::Source
        }
    }

    /// Whether the kind of a line needs the file's text: a Rust file's lines differ in kind.
    pub(crate) fn needs_text(self) -> bool {
        self == File::Rust
    }

    /// The kind of a line of this file from whether it is `blank`. A Rust file's line that is not blank is code here.
    fn plain(self, blank: bool) -> Kind {
        match self {
            File::Tests => Kind::Tests,
            File::Docs => Kind::Docs,
            File::Data => Kind::Data,
            File::Rust | File::Source if blank => Kind::Blank,
            File::Rust | File::Source => Kind::Code,
        }
    }

    /// A walk down the lines of this file, to give each its kind.
    pub(crate) fn walk(self) -> Walk {
        Walk {
            file: self,
            open: None,
        }
    }
}

/// What a line of a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Code,
    Docs,
    Tests,
    Blank,
    /// A line of a data file.
    Data,
}

/// The lines of one file in order, each given its kind. In a Rust file, a `#[cfg(test)]` item from its attribute to its closing brace or semicolon is test lines, a doc comment is `///` or `//!`, and a plain comment is code.
pub(crate) struct Walk {
    file: File,
    /// The braces open inside a `#[cfg(test)]` item, counted with any in its strings; none outside one.
    open: Option<usize>,
}

impl Walk {
    /// The kind of the next line of the file.
    pub(crate) fn kind(&mut self, line: &str) -> Kind {
        let line = line.trim();
        if self.file != File::Rust {
            return self.file.plain(line.is_empty());
        }
        if self.open.is_none() && line.starts_with("#[cfg(test)]") {
            self.open = Some(0);
        }
        let kind = if self.open.is_some() {
            Kind::Tests
        } else if line.starts_with("///") || line.starts_with("//!") {
            Kind::Docs
        } else {
            self.file.plain(line.is_empty())
        };
        if let Some(before) = self.open {
            let (opens, closes) = (line.matches('{').count(), line.matches('}').count());
            let after = (before + opens).saturating_sub(closes);
            let ended = after == 0 && (opens + closes > 0 || line.ends_with(';'));
            self.open = (!ended).then_some(after);
        }
        kind
    }
}

impl Lines {
    /// The lines of `text`, the Rust file at `path`, counted by the kind [`Walk`] gives each. A file that `File::of` takes for tests is all test lines. A line of a data file, if one reaches it, is in no count, so `kinds()` holds only code, docs, tests and blank lines.
    #[must_use]
    pub fn of(path: &Path, text: &str) -> Lines {
        let mut lines = Lines::default();
        let mut walk = File::of(path).walk();
        for line in text.lines() {
            match walk.kind(line) {
                Kind::Code => lines.code += 1,
                Kind::Docs => lines.docs += 1,
                Kind::Tests => lines.tests += 1,
                Kind::Blank => lines.blank += 1,
                Kind::Data => {}
            }
        }
        lines
    }

    /// The lines of `text`, a file that only tests compile: every line is a test line.
    pub(crate) fn tests(text: &str) -> Lines {
        Lines {
            code: 0,
            docs: 0,
            tests: i64::try_from(text.lines().count()).unwrap_or(i64::MAX),
            blank: 0,
        }
    }

    /// The lines of code, docs, tests and blank lines, in that order.
    #[must_use]
    pub fn kinds(self) -> [i64; 4] {
        [self.code, self.docs, self.tests, self.blank]
    }

    /// Each kind of these lines and `other`'s, put together by `f`.
    #[must_use]
    pub fn with(self, other: Lines, f: impl Fn(i64, i64) -> i64) -> Lines {
        Lines {
            code: f(self.code, other.code),
            docs: f(self.docs, other.docs),
            tests: f(self.tests, other.tests),
            blank: f(self.blank, other.blank),
        }
    }

    /// The code lines of `text`, the Rust file at `path`, in order: each line [`Lines::of`] counts as code. It decides by the path and the text alone, so a file that only test compiles read counts as code here, and a caller that knows the compiles leaves it out.
    #[must_use]
    pub fn code_lines<'t>(path: &Path, text: &'t str) -> Vec<&'t str> {
        let mut walk = File::of(path).walk();
        (text.lines())
            .filter(|line| walk.kind(line) == Kind::Code)
            .collect()
    }
}

/// The lines of each crate's Rust files, the files that hold its modules and items, by kind, each file once however many compiles read it: a file a shipping compile reads counts as [`Lines::of`] counts it, and a file only test compiles read is all test lines. The files are read under `root`, the checkout's top. A trend: no measure counts it.
pub(super) fn per_crate(
    gathered: &Gathered<'_>,
    root: &Path,
) -> Result<BTreeMap<CrateName, Lines>, Fault> {
    // Each crate's files, and whether a shipping compile reads each.
    let mut files: BTreeMap<&CrateName, BTreeMap<&Path, bool>> = BTreeMap::new();
    for compiled in &gathered.compiles {
        let read = files.entry(&compiled.krate).or_default();
        let rust = (compiled.facts.files.iter())
            .filter(|file| file.extension().is_some_and(|ext| ext == "rs"));
        for file in rust {
            *read.entry(file.as_path()).or_default() |= compiled.ships();
        }
    }
    (files.into_iter())
        .map(|(krate, read)| {
            let mut lines = Lines::default();
            for (file, shipped) in read {
                let path = root.join(file);
                let text = std::fs::read_to_string(&path).map_err(Fault::io(&path))?;
                let counted = if shipped {
                    Lines::of(file, &text)
                } else {
                    Lines::tests(&text)
                };
                lines = lines.with(counted, Add::add);
            }
            Ok((krate.clone(), lines))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_line_counts_as_one_kind() {
        let text = "//! A.\n\nfn a() {} // b\n#[cfg(test)]\nmod tests {\n    fn c() {}\n\n}\n/// D.\nfn e() {}\n";
        let kinds = |path| Lines::of(Path::new(path), text).kinds();
        assert_eq!(kinds("src/a.rs"), [2, 2, 5, 1]);
        assert_eq!(kinds("a/tests/a.rs"), [0, 0, 10, 0]);
    }

    #[test]
    fn code_lines_are_the_lines_counted_as_code() {
        let text = "//! A.\n\nfn a() {} // b\n#[cfg(test)]\nmod tests {\n    fn c() {}\n\n}\n/// D.\nfn e() {}\n";
        let path = Path::new("src/a.rs");
        assert_eq!(
            Lines::code_lines(path, text),
            ["fn a() {} // b", "fn e() {}"]
        );
        assert_eq!(Lines::code_lines(Path::new("a/tests/a.rs"), text).len(), 0);
    }

    #[test]
    fn a_file_is_a_test_before_it_is_data_or_docs() {
        let of = |path| File::of(Path::new(path));
        assert_eq!(of("crates/a/tests/case.json"), File::Tests);
        assert_eq!(of("docs/test/notes.md"), File::Tests);
        assert_eq!(of("web/app.test.ts"), File::Tests);
        assert_eq!(of("crates/a/src/x/tests.rs"), File::Tests);
        assert_eq!(of("README"), File::Docs);
        assert_eq!(of("Cargo.lock"), File::Data);
        assert_eq!(of("crates/a/src/lib.rs"), File::Rust);
        assert_eq!(of("run.sh"), File::Source);
    }
}
