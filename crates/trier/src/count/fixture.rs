use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use clap::ValueEnum as _;
use trier_facts::{CrateName, DefPath, LintName, Name, Segment};

use trier_run::checkout::Workspace;
use trier_run::fault::{Fault, Fix};
use trier_run::report::{Finding, Site};
use trier_run::run::{Budget, Killer, Reader, Runs};

use super::facts::{self, Driver, Fitting, Gathered, Lookup};
use super::kinds::{CodeKind, Kinds};
use super::lines::{self, Lines};
use super::{AnswerShare, Forbidden, Key, Measure, Row, Traits, measures, tally};
use crate::lints::{Level, LintTable, Rules};

/// The fixture workspace's files, in its folder `fixture`, and the files of the macros from outside its checkout, beside it.
const FILES: [(&str, &str); 12] = [
    (
        "fixture/Cargo.toml",
        include_str!("../../fixture/Cargo.toml"),
    ),
    (
        "fixture/Cargo.lock",
        include_str!("../../fixture/Cargo.lock"),
    ),
    (
        "fixture/clippy.toml",
        include_str!("../../fixture/clippy.toml"),
    ),
    (
        "fixture/fixture-a/Cargo.toml",
        include_str!("../../fixture/fixture-a/Cargo.toml"),
    ),
    (
        "fixture/fixture-a/src/lib.rs",
        include_str!("../../fixture/fixture-a/src/lib.rs"),
    ),
    (
        "fixture/fixture-a/src/main.rs",
        include_str!("../../fixture/fixture-a/src/main.rs"),
    ),
    (
        "fixture/fixture-a/src/sorted.rs",
        include_str!("../../fixture/fixture-a/src/sorted.rs"),
    ),
    (
        "fixture/fixture-a/tests/named.rs",
        include_str!("../../fixture/fixture-a/tests/named.rs"),
    ),
    (
        "fixture/fixture-b/Cargo.toml",
        include_str!("../../fixture/fixture-b/Cargo.toml"),
    ),
    (
        "fixture/fixture-b/src/lib.rs",
        include_str!("../../fixture/fixture-b/src/lib.rs"),
    ),
    (
        "fixture-outside/Cargo.toml",
        include_str!("../../fixture-outside/Cargo.toml"),
    ),
    (
        "fixture-outside/src/lib.rs",
        include_str!("../../fixture-outside/src/lib.rs"),
    ),
];

/// The marker the fixture's count lists, as the settings' own-impl markers would.
const MARKER: &str = "fixture_a::derived::Walk";

/// The trait and the package the fixture's count forbids its impls in, as a forbidden impl of the settings would.
const FORBIDDEN: (&str, &str) = ("fixture_a::Deep", "fixture-b");

/// The fixture's counts, as each toolchain must record them: measure, lint, crate and count.
const EXPECTED: &[(Measure, Option<&str>, &str, u64)] = &[
    (
        Measure::SwitchOffs,
        Some("clippy::pedantic"),
        "fixture_a",
        1,
    ),
    (
        Measure::SwitchOffs,
        Some("unreachable_patterns"),
        "fixture_a",
        1,
    ),
    (
        Measure::SwitchOffs,
        Some("unused_variables"),
        "fixture_a",
        3,
    ),
    // A renamed lint counts under the name the attribute writes.
    (
        Measure::SwitchOffs,
        Some("unused_doc_comment"),
        "fixture_a",
        1,
    ),
    (Measure::SwitchOffs, Some("unused_mut"), "fixture_a", 1),
    (Measure::SwitchOffs, Some("dead_code"), "fixture_a", 1),
    (Measure::SwitchOffs, Some("non_snake_case"), "fixture_a", 1),
    // The workspace's table allows a lint for the member that takes it, and the other member's own table allows one and warns of another.
    (
        Measure::SwitchOffs,
        Some("clippy::needless_return"),
        "fixture_a",
        1,
    ),
    (Measure::SwitchOffs, Some("unused_mut"), "fixture_b", 1),
    // Clippy flags the reads that an outside macro places on the source and that an attribute macro writes at its own places, and a checkout macro's read in each of its two expansions, in each of two repetitions and at each of three depths.
    (Measure::DisallowedUses, None, "fixture_a", 11),
    // Clippy flags the read that a macro of the other member writes.
    (Measure::DisallowedUses, None, "fixture_b", 1),
    // A `panic!` of the source in an outside attribute's item counts; one an outside macro places on the source does not.
    (Measure::Panics, None, "fixture_a", 4),
    // A checkout macro's `panic!` counts.
    (Measure::Panics, None, "fixture_b", 1),
    // The exported macro counts in both, though the other crate calls it. A module the other crate names only in a list import's prefix does not.
    // The structs, functions, methods, enums and variants of the cases-trait, domain-trait, wrapper, answer, constructor and forward cases are public items no other crate names, but for the traits the other crate implements, whose methods it implements too. The other crate's forward is one more in its own row.
    (Measure::PublicUnusedOutside, None, "fixture_a", 89),
    (Measure::PublicUnusedOutside, None, "fixture_b", 43),
    // Of those, the ones the crate itself names, such as the structs its impls and signatures name, do not count here.
    (Measure::PublicUnused, None, "fixture_a", 64),
    (Measure::PublicUnused, None, "fixture_b", 27),
    // The other crate reads six fields of the fixture's older types, two fields of the parts' types (one a variant's), an id's field, and calls two getters. A field only the crate itself, only a test or only an assignment of the other crate touches, a getter only a test calls, one only the crate calls, and a method that computes do not count.
    (Measure::PartsReadOutside, None, "fixture_a", 11),
    // A comparison of the other crate's map key, a read of its field, two calls of its lookups and an index by its `Index` impl's id. A pattern that reads a one-field struct no table of its crate is keyed by, the ids' uses in their own crate, and a test target's use do not count.
    (Measure::IdsReadOutside, None, "fixture_b", 5),
    // Three matches of the other member's enum with a catch-all arm, one of them an `@` of a wildcard, one `matches!` in a checkout macro, one in a method of a trait impl for a reference, an `if let` and a comparison. The matches of `fixture_a`'s enum in its own test target and `sorted` module do not count, and neither do the whole matches, which have their own row.
    (Measure::EnumMatchesOutsideCrate, None, "fixture_b", 7),
    // Three matches of the other member's enum with an arm for each variant and no catch-all arm: one that builds its twin, one that reads a number, and one over a borrow.
    (Measure::WholeEnumMatchesOutsideCrate, None, "fixture_b", 3),
    // A fold whose every method gives one case of its own enum, and a visitor that writes one method and leaves the rest to the provided bodies, count. A fold that builds from its arguments in two of three methods, and an impl of a trait of one method, do not.
    (Measure::ForeignVisitorImpls, None, "fixture_b", 2),
    // Forwards: three older functions; calls with a parameter, a literal or a constant, a borrow of a field and a method call, with a deref, through `?`, of an associated function, of items a feature and `not(test)` keep; a field borrow in parentheses, through a deref, and a method call on an argument-free call; seven accessors that hide fields, five of the parts' type; and in the other crate a call of the first crate's function. A constructor call, a call whose receiver or argument is a call or a call with an argument, a body of two statements, a call of a local, a macro's call, a trait's default body, a trait impl's, a test's and `main` do not.
    (Measure::Forwards, None, "fixture_a", 21),
    (Measure::Forwards, None, "fixture_b", 1),
    // The struct whose methods test three variants of its hidden enum counts, the one whose two methods each test one variant of a two-variant enum with every variant named, the one whose enum sits behind an `Rc`, and the one whose methods test two variants, one into a `Result`. The one whose one method tests one variant, the one around a two-variant enum with no methods, and the two whose methods each state a fact of every variant, of three variants and of two, do not.
    (Measure::WrapperEnums, None, "fixture_a", 4),
    // Tests of one variant by `matches!`, `if let`, matches that name every variant and give yes and no, and a free function, and a method of the one-method struct, count. A grouping of two variants, a test of the rest against one variant, an answer of a public enum, a function no one outside names, a method that returns a number, and a projection of each variant into an `Option` do not. A test of one variant into a `Result`, by a `match` or an `if let` with a constant, `()` or a unit variant for the rest, and a projection of each of two variants into `Ok` or `Err`, one to one, `Ok` first or `Err` first, count. A projection of three variants into `Ok` and `Err`, one of two arms with an or-pattern, one with `Ok` from one variant and `Err` of a field from each of the other two, one of two variants into `Ok`, one that computes its `Ok`, a test with a guard, in a free function and in a wrapper's method, and a function that returns the owner's own public enum, a verdict, do not.
    (Measure::RestatingAnswers, None, "fixture_a", 15),
    // Two folds, a visitor and a trait whose arms pass borrows, derefs and clones of their bindings, by method and by path, count; its traits of one method, of one method called in every arm, of two methods called in every arm, and called from a match over `Option`, do not; nor does a domain trait that an interpreter calls with values it computed, in one arm or in all, though another match of the crate calls it with plain parts.
    (Measure::ForeignCasesImpls, None, "fixture_b", 4),
    // The older raw forms, and the string a fact method of the two-variant struct gives, and the one of the three-variant struct.
    (Measure::RawTextInPublic, None, "fixture_a", 9),
    // A static of the source in an outside attribute's item counts; one an outside macro places on the source does not.
    (Measure::GlobalState, None, "fixture_a", 4),
    // A checkout macro's catch-all counts; one an outside macro places on the source does not. The wildcards of the answer, wrapper and cases-trait cases over a checkout enum count, and an or-pattern with a wildcard in it.
    (Measure::CatchAllArms, None, "fixture_a", 9),
    (Measure::CatchAllArms, None, "fixture_b", 3),
    // Of three error types, one of them a checkout macro's, all but the first count.
    (Measure::ErrorTypes, None, "fixture_a", 2),
    // The `Display` and `Error` impls of the two hand-written error types count. A checkout macro's impls, and the `Display` of a type that is no error, do not.
    (Measure::HandWrittenErrors, None, "fixture_a", 4),
    // Four re-exports at the root, one outside it and an alias of another crate's type count. A re-export of a name a public signature names, one of a name with no other path, an alias of an own type, a private module's `pub use` that the root lifts, and a re-export an outside macro places on the source do not.
    (Measure::ReExports, None, "fixture_a", 6),
    // Each re-export and alias of another crate's item counts, a signature's name and another member's type included. The re-export of an own name, and a private module's hop, do not.
    (Measure::ForeignReExports, None, "fixture_a", 7),
    (Measure::ForeignReExports, None, "fixture_b", 1),
    // An item left out of every compile counts, and one in a module only the test compile keeps; the modules only the test compile keeps, and an item behind a feature's `not`, do not.
    (Measure::CfgDeadItems, None, "fixture_a", 2),
    // A literal that copies three fields counts; one that copies two, and a constructor of one field, do not.
    (Measure::FieldCopies, None, "fixture_b", 1),
    // An enum and its twin in the other crate count, each in its own crate, and two twins in one crate count each; a small enum that shares two names does not.
    (Measure::TwinEnums, None, "fixture_a", 1),
    (Measure::TwinEnums, None, "fixture_b", 3),
    // Two public types of one name count, and two public traits of one name, each in its own crate.
    (Measure::SameNameTypes, None, "fixture_a", 2),
    (Measure::SameNameTypes, None, "fixture_b", 2),
    // A hand-written impl of a trait that takes the marker through another counts in the crate that defines the trait. A checkout macro's impls, impls of the marker and of a trait without it, and the other crate's impls do not.
    (Measure::OwnImpls, None, "fixture_a", 1),
    // An impl of the forbidden trait counts in the crate the rule names. Impls of it in other crates, and of a trait that takes it as a supertrait, do not.
    (Measure::ForbiddenImpls, None, "fixture_b", 1),
    (Measure::NoWorkspaceLints, None, "fixture_b", 1),
    (Measure::UncommentedDependencies, None, "fixture_b", 1),
];

/// The fixture's uses at crate edges, which the answer share counts: the checkout, then each crate, with its method calls, field reads, getter calls, matches and constructions. All are uses of `fixture_a`'s items in `fixture_b`: three method calls, four constructions (a tuple struct, a struct variant and two of a unit variant), and the reads and matches `parts-read-outside`, `enum-matches-outside-crate` and `whole-enum-matches-outside-crate` count, with each field a match binds counted as a read. A call through a trait, a field only its own crate reads and a test target's use do not count.
const EXPECTED_USES: &[(&str, [u32; 5])] = &[
    ("checkout", [3, 17, 2, 10, 4]),
    ("fixture_b", [3, 17, 2, 10, 4]),
];

/// The fixture's lines per crate: code, docs, tests and blank lines. `fixture_a`'s tests are its `#[cfg(test)]` module, its `sorted` module, which only the test compile reads, and its test target.
const EXPECTED_LINES: &[(&str, [i64; 4])] = &[
    ("fixture_a", [777, 207, 72, 191]),
    ("fixture_b", [241, 40, 0, 63]),
];

/// The fixture's lines of code of each kind per file, in the order of `CodeKind`: second statements, cases, hidden parts, forwards.
const EXPECTED_KINDS: &[(&str, [i64; 4])] = &[
    // The enum, the struct and the trait of the second statements of `Kind`, `Record` and `Deep`; the cases traits and the functions that call them; the accessors, constructors, wrapper and answers that hide; the forwards that hide nothing.
    ("fixture-a/src/lib.rs", [14, 43, 113, 42]),
    ("fixture-a/src/main.rs", [0; 4]),
    ("fixture-a/src/sorted.rs", [0; 4]),
    ("fixture-a/tests/named.rs", [0; 4]),
    // The twins, the same-name types and the copying literal; the impls of the cases traits; the one forward.
    ("fixture-b/src/lib.rs", [22, 40, 0, 3]),
];

/// A marker of the settings that names no trait, which the count reports as unseen.
const MISSING_MARKER: &str = "fixture_a::derived::Missing";

/// The lints clippy flags a use of a `clippy.toml` entry with, which `disallowed-uses` counts.
const DISALLOWED: [&str; 3] = [
    "clippy::disallowed_methods",
    "clippy::disallowed_types",
    "clippy::disallowed_macros",
];

/// `written`, a lint's name this file writes, read as one; a fault that names it when it is not.
fn lint(written: &str) -> Result<LintName, Fault> {
    written
        .parse()
        .map_err(|error| Fault::new(format!("{}: `{written}` is {error}", file!())))
}

/// Writes the fixture into `scratch` and returns its root, the folder of its one workspace, leaving each file that already holds its text, so cargo's fingerprints stay fresh.
fn write(scratch: &Path) -> Result<PathBuf, Fault> {
    for (name, text) in FILES {
        let path = scratch.join(name);
        if std::fs::read_to_string(&path).is_ok_and(|held| held == text) {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(Fault::io(parent))?;
        }
        std::fs::write(&path, text).map_err(Fault::io(&path))?;
    }
    Ok(scratch.join("fixture"))
}

/// The fixture as the driver counted it: the runs of its workspace, the facts gathered there, and the fix the caller words for a drift.
pub struct Fixture<'k> {
    runs: Runs<'k>,
    gathered: Gathered<'static>,
    fix: Fix,
}

impl<'k> Fixture<'k> {
    /// The built-in fixture written into `scratch` and counted with `installed`, each cargo run with `budget` and asking `killer` after it, once it holds its counts; else the fault that names the fix.
    ///
    /// # Errors
    /// A file cannot be written, the count does not build, or a count of the fixture drifted.
    pub fn counted(
        installed: Fitting,
        scratch: &Path,
        budget: &'k Budget,
        killer: &'k dyn Killer,
    ) -> Result<Fixture<'k>, Fault> {
        Fixture::holding(scratch, &installed.linked(scratch)?, budget, killer)
    }

    /// Writes the fixture into `scratch` and gathers its facts with the linked `driver`, under its own lists only; the fixture, once its counts hold those expected, else the fault with the driver's fixture fix.
    pub(super) fn holding(
        scratch: &Path,
        driver: &Driver,
        budget: &'k Budget,
        killer: &'k dyn Killer,
    ) -> Result<Fixture<'k>, Fault> {
        let (path, krate) = FORBIDDEN;
        let traits = Traits {
            markers: vec![DefPath::from(MARKER), DefPath::from(MISSING_MARKER)],
            forbidden: vec![Forbidden {
                path: DefPath::from(path),
                crates: vec![CrateName::from(krate)],
            }],
        };
        let mut gathered = Gathered::new(traits, None);
        let mut runs = Runs::new(&write(scratch)?, &Workspace::root(), budget, killer)?;
        facts::gather(&mut runs, &Lookup::Crate, driver, &mut gathered)?;
        let fix = driver.fixture.clone();
        let (rows, sites) = tally(Measure::all(), &gathered);
        hold(&rows, &fix)?;
        hold_within(&sites, &fix)?;
        hold_uses(&AnswerShare::of(&gathered), &fix)?;
        hold_lines(&lines::per_crate(&gathered, runs.root())?, &fix)?;
        hold_kinds(&Kinds::of(runs.root(), &gathered)?, &fix)?;
        hold_unseen(&gathered.unseen_traits(), &[MISSING_MARKER], &fix)?;
        Ok(Fixture {
            runs,
            gathered,
            fix,
        })
    }

    /// Runs clippy over the fixture with each disallowed lint at `forbid`, in the runs that counted it, and holds the places it flags, each as often as the fixture's compiles report it, equal to the places of the uses the driver records in those compiles that `disallowed-uses` counts, each as often as the compiles hold it; how many flags agree. The fixture's counts hold how `disallowed-uses` merges the compiles.
    ///
    /// # Errors
    /// Clippy does not build the fixture, or the places it flags differ from the driver's.
    pub fn clippy_agrees(&mut self) -> Result<usize, Fault> {
        let lints = (DISALLOWED.iter())
            .map(|written| lint(written))
            .collect::<Result<Vec<LintName>, Fault>>()?;
        let rules = Rules::new(LintTable::at(Level::Forbid, lints.clone()), Lookup::Crate);
        let mut flagged = Flagged {
            lints: &lints,
            sites: Vec::new(),
        };
        let clippy = rules.clippy(&self.runs);
        let name = format!("{} clippy", self.runs.folder().display());
        self.runs.run(&name, clippy, &mut flagged)?;
        let flagged = flagged.sites;
        let counted: Vec<Site> = (measures::flagged_places(&self.gathered))
            .map(|at| Site::from(at.clone()))
            .collect();
        let mut balance: BTreeMap<&Site, i64> = BTreeMap::new();
        for site in &counted {
            *balance.entry(site).or_default() += 1;
        }
        for site in &flagged {
            *balance.entry(site).or_default() -= 1;
        }
        // A place the driver records more often than clippy flags it has a balance above 0.
        let only = |sign: i64| -> Vec<String> {
            (balance.iter())
                .filter(|(_, held)| held.signum() == sign)
                .map(|(site, _)| site.to_string())
                .collect()
        };
        let sides = [
            ("the driver records uses clippy does not flag", only(1)),
            ("clippy flags uses the driver does not record", only(-1)),
        ];
        let told: Vec<String> = (sides.into_iter())
            .filter(|(_, sites)| !sites.is_empty())
            .map(|(said, sites)| format!("{said} at {}", sites.join(", ")))
            .collect();
        if told.is_empty() {
            return Ok(flagged.len());
        }
        Err(Fault::unmet(
            &self.fix,
            format!(
                "in the fixture's compiles, the places clippy flags differ from the disallowed uses the driver records: {}",
                told.join("; ")
            ),
        ))
    }
}

/// The places clippy flags with one of `lints`, once for each compile that reports one.
struct Flagged<'l> {
    lints: &'l [LintName],
    sites: Vec<Site>,
}

impl Reader for Flagged<'_> {
    fn diagnostic(&mut self, finding: Finding, _new: bool) {
        if finding
            .check()
            .lint()
            .is_some_and(|lint| self.lints.contains(lint))
            && let Some(site) = finding.site()
        {
            self.sites.push(site.clone());
        }
    }
}

/// Holds the fixture's uses at crate edges against those expected; a drift gives no verdict, with `fix`.
fn hold_uses(found: &AnswerShare, fix: &Fix) -> Result<(), Fault> {
    let found = found.counts();
    let expected: Vec<(String, [u32; 5])> = (EXPECTED_USES.iter())
        .map(|(krate, uses)| ((*krate).to_owned(), *uses))
        .collect();
    if found == expected {
        return Ok(());
    }
    Err(Fault::unmet(
        fix,
        format!(
            "the fixture's uses at crate edges drifted, so this toolchain changed what the driver records: expected {expected:?}; found {found:?}"
        ),
    ))
}

/// Holds the listed paths the fixture's compiles do not see to `expected`; a drift gives no verdict, with `fix`.
fn hold_unseen(found: &[DefPath], expected: &[&str], fix: &Fix) -> Result<(), Fault> {
    let expected: Vec<DefPath> = expected.iter().map(|path| DefPath::from(*path)).collect();
    if found == expected {
        return Ok(());
    }
    Err(Fault::unmet(
        fix,
        format!(
            "the fixture's listed paths that name nothing drifted, so this toolchain changed what the driver records: expected {expected:?}; found {found:?}"
        ),
    ))
}

/// Holds the fixture's lines of each kind, per file, against those expected; a drift gives no verdict, with `fix`.
fn hold_kinds(found: &Kinds, fix: &Fix) -> Result<(), Fault> {
    let drift: Vec<String> = (EXPECTED_KINDS.iter())
        .filter_map(|(file, expected)| {
            let held = found.in_file(Path::new(file));
            let seen: Vec<i64> = held.each().map(|(_, lines)| lines).collect();
            (seen != *expected).then(|| format!("{file}: expected {expected:?}; found {seen:?}"))
        })
        .collect();
    if drift.is_empty() {
        return Ok(());
    }
    Err(Fault::unmet(
        fix,
        format!(
            "the fixture's lines of each kind drifted, so this toolchain changed what the driver records ({}): {}",
            CodeKind::value_variants()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            drift.join("; ")
        ),
    ))
}

/// Holds the fixture's lines per crate against those expected; a drift gives no verdict, with `fix`.
fn hold_lines(found: &BTreeMap<CrateName, Lines>, fix: &Fix) -> Result<(), Fault> {
    let found: Vec<(String, [i64; 4])> = (found.iter())
        .map(|(krate, lines)| (krate.to_string(), lines.kinds()))
        .collect();
    let expected: Vec<(String, [i64; 4])> = (EXPECTED_LINES.iter())
        .map(|(krate, lines)| ((*krate).to_owned(), *lines))
        .collect();
    if found == expected {
        return Ok(());
    }
    Err(Fault::unmet(
        fix,
        format!(
            "the fixture's lines per crate drifted, so this toolchain changed which files the driver records: expected {expected:?}; found {found:?}"
        ),
    ))
}

/// The holding item of each fixture site that has one, which a listing against a base knows the site by: measure, crate and path, as each toolchain must record them. Each row is one site, so a row repeats for sites held by one item.
fn expected_within() -> Vec<(Measure, &'static str, DefPath)> {
    use Measure::{
        EnumMatchesOutsideCrate as Matches, ForeignCasesImpls as Cases,
        ForeignVisitorImpls as Visitors, Forwards, RestatingAnswers as Restating,
        WholeEnumMatchesOutsideCrate as Whole, WrapperEnums as Wrappers,
    };
    let plain = DefPath::from;
    vec![
        (Matches, "fixture_b", plain("compared")),
        (Matches, "fixture_b", plain("compared")),
        (Matches, "fixture_b", plain("other")),
        (
            Matches,
            "fixture_b",
            by_trait("&Probe", "Peek", Some("peek")),
        ),
        (Matches, "fixture_b", plain("paired")),
        (Matches, "fixture_b", plain("tagged")),
        (Matches, "fixture_b", plain("via_macro")),
        (Cases, "fixture_b", by_trait("Doubled", "Fold", None)),
        (Cases, "fixture_b", by_trait("IsUnit", "Look", None)),
        (Cases, "fixture_b", by_trait("Other", "Shapes", None)),
        (Cases, "fixture_b", by_trait("Shaped", "Fold", None)),
        (Visitors, "fixture_b", by_trait("IsUnit", "Look", None)),
        (Visitors, "fixture_b", by_trait("Shaped", "Fold", None)),
        (Forwards, "fixture_a", inherent(&[], "Parts", "first")),
        (Forwards, "fixture_a", inherent(&[], "Parts", "inside")),
        (Forwards, "fixture_a", inherent(&[], "Parts", "items")),
        (Forwards, "fixture_a", inherent(&[], "Parts", "name")),
        (Forwards, "fixture_a", inherent(&[], "Parts", "sum")),
        (Forwards, "fixture_a", inherent(&[], "Typed", "written")),
        (Forwards, "fixture_a", inherent(&[], "Wrap", "get")),
        (Forwards, "fixture_a", plain("nonzero")),
        (Forwards, "fixture_a", plain("read_text")),
        (Forwards, "fixture_a", inherent(&["shaped"], "Rec", "bits")),
        (Forwards, "fixture_a", inherent(&["shaped"], "Rec", "inner")),
        (Forwards, "fixture_a", plain("shaped::borrowed")),
        (Forwards, "fixture_a", plain("shaped::dereferenced")),
        (Forwards, "fixture_a", plain("shaped::featured")),
        (Forwards, "fixture_a", plain("shaped::limited")),
        (Forwards, "fixture_a", plain("shaped::made")),
        (Forwards, "fixture_a", plain("shaped::returned")),
        (Forwards, "fixture_a", plain("shaped::simple")),
        (Forwards, "fixture_a", plain("shaped::tried")),
        (Forwards, "fixture_a", plain("shaped::untested")),
        (Forwards, "fixture_a", plain("takes")),
        (Forwards, "fixture_b", plain("forwarded")),
        (Restating, "fixture_a", inherent(&[], "Gear", "is_fast")),
        (Restating, "fixture_a", inherent(&[], "Gear", "slow")),
        (Restating, "fixture_a", inherent(&[], "Lamp", "is_on")),
        (Restating, "fixture_a", inherent(&[], "Latch", "is_left")),
        (Restating, "fixture_a", inherent(&[], "Latch", "is_right")),
        (Restating, "fixture_a", inherent(&[], "Lever", "is_fast")),
        (Restating, "fixture_a", inherent(&[], "Lever", "slow_level")),
        (Restating, "fixture_a", inherent(&[], "Shared", "is_north")),
        (Restating, "fixture_a", inherent(&[], "Shared", "is_south")),
        (Restating, "fixture_a", plain("fast")),
        (Restating, "fixture_a", plain("fast_speed")),
        (Restating, "fixture_a", plain("first")),
        (Restating, "fixture_a", plain("late")),
        (Restating, "fixture_a", plain("settled")),
        (Restating, "fixture_a", plain("started")),
        (Whole, "fixture_b", plain("by_ref")),
        (Whole, "fixture_b", plain("code")),
        (Whole, "fixture_b", plain("mirrored")),
        (Wrappers, "fixture_a", plain("Gear")),
        (Wrappers, "fixture_a", plain("Latch")),
        (Wrappers, "fixture_a", plain("Lever")),
        (Wrappers, "fixture_a", plain("Shared")),
    ]
}

/// A function in an inherent impl of the type `of`, under the modules `modules`.
fn inherent(modules: &[&str], of: &str, f: &str) -> DefPath {
    impl_path(modules, of, None, Some(f))
}

/// The impl of the trait `implements` for the type `of`, or its function `f`.
fn by_trait(of: &str, implements: &str, f: Option<&str>) -> DefPath {
    impl_path(&[], of, Some(implements), f)
}

fn impl_path(modules: &[&str], of: &str, implements: Option<&str>, f: Option<&str>) -> DefPath {
    (modules.iter().map(|name| Segment::Name(Name::from(*name))))
        .chain([Segment::Impl {
            of: Name::from(of),
            implements: implements.map(Name::from),
        }])
        .chain(f.map(|name| Segment::Name(Name::from(name))))
        .collect()
}

/// How often the fixture's sites of `measure` in `krate` are held by the item at `within`.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Holding {
    measure: Measure,
    krate: CrateName,
    within: DefPath,
    count: u64,
}

impl fmt::Display for Holding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Holding {
            measure,
            krate,
            within,
            count,
        } = self;
        write!(f, "{measure} {krate} {within:?} x{count}")
    }
}

/// Each holding item among `items`, with how often it occurs.
fn holdings(items: impl Iterator<Item = (Measure, CrateName, DefPath)>) -> BTreeSet<Holding> {
    let mut counts = BTreeMap::new();
    for item in items {
        *counts.entry(item).or_insert(0) += 1;
    }
    (counts.into_iter())
        .map(|((measure, krate, within), count)| Holding {
            measure,
            krate,
            within,
            count,
        })
        .collect()
}

/// Holds the holding items of the fixture's sites against those expected, and that no site of a measure expected to have one lacks it; a drift gives no verdict, with `fix`.
fn hold_within(sites: &[measures::Sited], fix: &Fix) -> Result<(), Fault> {
    let expected = holdings(
        (expected_within().into_iter())
            .map(|(measure, krate, within)| (measure, krate.into(), within)),
    );
    let held: BTreeSet<Measure> = expected.iter().map(|holding| holding.measure).collect();
    let bare: Vec<String> = (sites.iter())
        .filter(|site| held.contains(&site.key.measure) && site.within.is_none())
        .map(|site| format!("{} at {}", site.key.measure, site.at))
        .collect();
    if !bare.is_empty() {
        return Err(Fault::unmet(
            fix,
            format!(
                "a site of a measure that names its holding item has none, so a measure builds its sites without `held`: {}",
                bare.join("; ")
            ),
        ));
    }
    let found = holdings(sites.iter().filter_map(|site| {
        let within = site.within.clone()?;
        Some((site.key.measure, site.key.krate.clone(), within))
    }));
    drift(&found, &expected, "holding items", fix)
}

/// Holds `found` against `expected`, each shown as text; a drift gives no verdict, with `fix`, and names `what` drifted.
fn drift<T: Ord + fmt::Display>(
    found: &BTreeSet<T>,
    expected: &BTreeSet<T>,
    what: &str,
    fix: &Fix,
) -> Result<(), Fault> {
    let drift: Vec<String> = (expected.difference(found))
        .map(|item| format!("expected {item}"))
        .chain(
            found
                .difference(expected)
                .map(|item| format!("found {item}")),
        )
        .collect();
    if drift.is_empty() {
        return Ok(());
    }
    Err(Fault::unmet(
        fix,
        format!(
            "the fixture's {what} drifted, so this toolchain changed what the driver records: {}",
            drift.join("; ")
        ),
    ))
}

/// Holds the fixture's counts against those expected; a drift gives no verdict, with `fix`.
fn hold(rows: &BTreeSet<Row>, fix: &Fix) -> Result<(), Fault> {
    let expected = (EXPECTED.iter())
        .map(|(measure, written, krate, count)| {
            Ok(Row {
                key: Key {
                    measure: *measure,
                    lint: written.map(lint).transpose()?,
                    krate: (*krate).into(),
                },
                count: *count,
            })
        })
        .collect::<Result<BTreeSet<Row>, Fault>>()?;
    drift(rows, &expected, "counts", fix)
}
