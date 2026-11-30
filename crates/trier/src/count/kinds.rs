//! The kinds of code that growth tells apart, and each counted file's lines of code of each kind, from the sites of the measures that span lines and the facts of cases traits and constructors.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use clap::ValueEnum as _;
use serde::Serialize;
use trier_facts::Span;
use trier_run::fault::Fault;

use super::facts::Gathered;
use super::lines::{File, Kind};
use super::measures::Measure;

/// A kind of code line that growth tells apart from the rest of the code. A line in the spans of several kinds counts as the first of them in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum CodeKind {
    /// A line of a `twin-enums` enum, a `same-name-types` type or a `field-copies` literal.
    SecondStatements,
    /// A line of a cases trait or of a function that calls it from a match, in a library, or of a `foreign-cases-impls` or `foreign-visitor-impls` impl.
    Cases,
    /// A line of a `wrapper-enums` struct or of its methods that test one variant of its field, of a `restating-answers` function, of a `forwards` function that hides, or of a constructor around hidden parts.
    HiddenParts,
    /// A line of a `forwards` function that does not hide.
    Forwards,
}

/// The words a person reads for the kind.
impl fmt::Display for CodeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CodeKind::SecondStatements => "second statements",
            CodeKind::Cases => "cases traits and visitors",
            CodeKind::HiddenParts => "constructors and accessors around hidden parts",
            CodeKind::Forwards => "forwards",
        })
    }
}

/// The lines a counted site spans, and the kind of code they count as.
#[derive(Debug)]
pub(super) struct Grows {
    pub(super) kind: CodeKind,
    pub(super) spans: Vec<Span>,
}

/// Lines of code of each kind, none where a kind has no entry: a file's, or the net change between two counts of it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ByKind(BTreeMap<CodeKind, i64>);

impl ByKind {
    /// The lines of `kind`.
    #[must_use]
    pub fn get(&self, kind: CodeKind) -> i64 {
        self.0.get(&kind).copied().unwrap_or(0)
    }

    /// Each kind of these lines and `other`'s, put together by `f`.
    #[must_use]
    pub fn with(&self, other: &ByKind, f: impl Fn(i64, i64) -> i64) -> ByKind {
        let put = |kind: &CodeKind| {
            let lines = f(self.get(*kind), other.get(*kind));
            (lines != 0).then_some((*kind, lines))
        };
        ByKind(CodeKind::value_variants().iter().filter_map(put).collect())
    }

    /// Every kind, in the order of [`CodeKind`], with its lines.
    pub fn each(&self) -> impl Iterator<Item = (CodeKind, i64)> + '_ {
        (CodeKind::value_variants().iter()).map(|kind| (*kind, self.get(*kind)))
    }
}

/// Each file a count's shipping compiles read, with its lines of code of each kind; the rest of each file's code is of no kind here.
#[derive(Debug, Default)]
pub struct Kinds(BTreeMap<PathBuf, ByKind>);

impl Kinds {
    /// The kinds of the code lines of each file `gathered`'s shipping compiles read, read under `root`, the checkout's top: a code line as [`super::lines::Walk`] gives it takes the first [`CodeKind`] whose spans hold it, in the `grows` of every measure's sites, whichever measures the settings count, in the cases traits of `gathered`'s shipping library compiles and the constructors of its shipping compiles.
    pub(super) fn of(root: &Path, gathered: &Gathered<'_>) -> Result<Kinds, Fault> {
        let mut spans: BTreeMap<PathBuf, Vec<(CodeKind, u32, u32)>> = BTreeMap::new();
        let mut grow = |kind: CodeKind, span: &Span| {
            spans
                .entry(span.file.clone())
                .or_default()
                .push((kind, span.first, span.last));
        };
        for site in Measure::all().iter().flat_map(|m| m.sites(gathered)) {
            if let Some(grows) = &site.grows {
                grows.spans.iter().for_each(|span| grow(grows.kind, span));
            }
        }
        for compiled in &gathered.compiles {
            for found in compiled.cases_traits() {
                let spans = std::iter::once(&found.span).chain(&found.dispatch);
                spans.for_each(|span| grow(CodeKind::Cases, span));
            }
            for found in compiled.constructors() {
                grow(CodeKind::HiddenParts, &found.span);
            }
        }
        let files: BTreeSet<&Path> = (gathered.compiles.iter().filter(|compiled| compiled.ships()))
            .flat_map(|compiled| &compiled.facts.files)
            .map(PathBuf::as_path)
            .filter(|file| file.extension().is_some_and(|ext| ext == "rs"))
            .collect();
        let mut kinds = BTreeMap::new();
        for file in files {
            let Some(spans) = spans.get(file) else {
                continue;
            };
            let path = root.join(file);
            let text = std::fs::read_to_string(&path).map_err(Fault::io(&path))?;
            let mut walk = File::of(file).walk();
            let mut tally: BTreeMap<CodeKind, i64> = BTreeMap::new();
            for (line, text) in (1_u32..).zip(text.lines()) {
                if walk.kind(text) != Kind::Code {
                    continue;
                }
                let first = (spans.iter())
                    .filter(|(_, first, last)| (*first..=*last).contains(&line))
                    .map(|(kind, ..)| *kind)
                    .min();
                if let Some(kind) = first {
                    *tally.entry(kind).or_default() += 1;
                }
            }
            if !tally.is_empty() {
                kinds.insert(file.to_path_buf(), ByKind(tally));
            }
        }
        Ok(Kinds(kinds))
    }

    /// The lines of code of each kind in `file`, from the checkout's top; none of any kind for a file no shipping compile read.
    #[must_use]
    pub fn in_file(&self, file: &Path) -> &ByKind {
        static NONE: ByKind = ByKind(BTreeMap::new());
        self.0.get(file).unwrap_or(&NONE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_put_together_by_kind() {
        let one = ByKind(BTreeMap::from([
            (CodeKind::Cases, 3),
            (CodeKind::Forwards, 1),
        ]));
        let other = ByKind(BTreeMap::from([
            (CodeKind::Cases, 1),
            (CodeKind::SecondStatements, 2),
        ]));
        let net = one.with(&other, |after, before| after - before);
        let each: Vec<(CodeKind, i64)> = net.each().collect();
        assert_eq!(
            each,
            [
                (CodeKind::SecondStatements, -2),
                (CodeKind::Cases, 2),
                (CodeKind::HiddenParts, 0),
                (CodeKind::Forwards, 1),
            ]
        );
        assert_eq!(net, ByKind::default().with(&net, |_, net| net));
    }

    #[test]
    fn a_file_no_compile_read_has_no_kinds() {
        let none = Kinds::default();
        assert_eq!(none.in_file(Path::new("a.rs")), &ByKind::default());
    }
}
