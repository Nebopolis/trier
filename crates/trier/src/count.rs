//! The counts: each measure's sites and count per crate in a checkout, from the facts of the rustc driver, once the driver fits the toolchain and the fixture holds its counts.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Add;
use std::path::{Path, PathBuf};

use cargo_metadata::PackageName;
use serde::{Deserialize, Serialize};
use trier_facts::{BuildId, CrateName, DefPath};
use trier_run::checkout::{Within, Workspace};
use trier_run::fault::Fault;
use trier_run::report::Severity;
use trier_run::run::{self, Budget, Found, Killer, Runs, Verbose};

use crate::report::Check;

/// The answer share at crate edges, which a count reports and no measure counts.
pub mod answer;
/// The driver run and its facts read back.
pub mod facts;
/// The fixture of known counts, counted before every count.
pub mod fixture;
/// The kinds of code lines growth tells apart, which [`Fitted::kinds`] gives and no count or measure holds.
pub mod kinds;
/// The lines of each crate, which a count reports and no measure counts.
pub mod lines;
/// A member's manifest, read for its lint levels and the measures of what it declares.
pub(crate) mod manifest;
/// Each measure and the sites it counts.
pub mod measures;

use answer::AnswerShare;
use facts::{Driver, Gathered, Installed, Lookup};
use fixture::Fixture;
use kinds::Kinds;
use lines::Lines;
use measures::{Forbidden, Identity, Key, Measure, Sited, Traits};

/// The workspaces of a repository, in order, at least one: the first, which holds the scratch folders of a run over several, then the rest.
#[derive(Debug, Clone)]
pub struct Workspaces {
    first: Workspace,
    rest: Vec<Workspace>,
}

impl Workspaces {
    /// `first`, then `rest`.
    #[must_use]
    pub fn new(first: Workspace, rest: Vec<Workspace>) -> Workspaces {
        Workspaces { first, rest }
    }

    /// The first workspace listed.
    #[must_use]
    pub fn first(&self) -> &Workspace {
        &self.first
    }

    /// Each workspace, in order.
    pub fn iter(&self) -> impl Iterator<Item = &Workspace> {
        std::iter::once(&self.first).chain(&self.rest)
    }
}

/// The sites a listing keeps: of the measures, crates and paths asked for, each all when none is asked. A crate or path asked for must name a crate or path of the checkout.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// The measures counted; the settings' measures when empty.
    measures: Vec<Measure>,
    crates: Vec<CrateName>,
    paths: Vec<Within>,
}

impl Selection {
    /// The sites of `measures` in `crates` under `paths`, each all when empty.
    #[must_use]
    pub fn new(measures: Vec<Measure>, crates: Vec<CrateName>, paths: Vec<Within>) -> Selection {
        Selection {
            measures,
            crates,
            paths,
        }
    }

    /// The measures it asks for, or `counting`'s when it asks for none: the one choice of what a listing counts, on its checkout and on its base alike.
    pub(crate) fn measures<'s>(&'s self, counting: &'s Counting) -> &'s [Measure] {
        if self.measures.is_empty() {
            &counting.measures
        } else {
            &self.measures
        }
    }

    /// Whether a site at `path`, from the root, is under a path asked for.
    pub(crate) fn takes_path(&self, path: &Path) -> bool {
        self.paths.is_empty() || self.paths.iter().any(|within| within.holds(path))
    }

    /// A fault for the first path asked for that is not under `root`, the root in the checkout listed.
    pub(crate) fn paths_exist(&self, root: &Path) -> Result<(), Fault> {
        match (self.paths.iter()).find(|within| !within.under(root).exists()) {
            Some(missing) => Err(Fault::new(format!("the checkout holds no {missing}"))),
            None => Ok(()),
        }
    }
}

/// One count: what it counts, and how many sites.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Row {
    #[serde(flatten)]
    key: Key,
    count: u64,
}

impl Row {
    /// What it counts.
    #[must_use]
    pub fn key(&self) -> &Key {
        &self.key
    }

    /// How many sites.
    #[must_use]
    pub fn count(&self) -> u64 {
        self.count
    }
}

impl fmt::Display for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.key, self.count)
    }
}

/// What a count counts: the measures, the markers `own-impls` reads, and the traits `forbidden-impls` refuses in named crates.
#[derive(Debug, Clone)]
pub struct Counting {
    measures: Vec<Measure>,
    traits: Traits,
}

impl Counting {
    /// The count of `measures`, with the markers `own_impl_markers` for `own-impls`, and for `forbidden-impls` each trait of `forbidden_impls` with the crates it is refused in.
    #[must_use]
    pub fn new(
        measures: Vec<Measure>,
        own_impl_markers: Vec<DefPath>,
        forbidden_impls: Vec<(DefPath, Vec<CrateName>)>,
    ) -> Counting {
        let forbidden = (forbidden_impls.into_iter())
            .map(|(path, crates)| Forbidden { path, crates })
            .collect();
        Counting {
            measures,
            traits: Traits {
                markers: own_impl_markers,
                forbidden,
            },
        }
    }
}

/// The caller's layers, which `foreign-re-exports` asks: a re-export of an item from a crate of its own layer does not count.
pub trait Layering {
    /// Whether the member `one` of the workspace `of_one` and the member `other` of `of_other` are in one layer.
    fn share(&self, one: (&PackageName, &Workspace), other: (&PackageName, &Workspace)) -> bool;
}

/// The rows and sites of `measures` over `gathered`.
fn tally(measures: &[Measure], gathered: &Gathered<'_>) -> (BTreeSet<Row>, Vec<Sited>) {
    let mut counts: BTreeMap<Key, u64> = BTreeMap::new();
    let mut sites = Vec::new();
    for measure in measures {
        for site in measure.sites(gathered) {
            *counts.entry(site.key.clone()).or_default() += 1;
            sites.push(site);
        }
    }
    let rows = (counts.into_iter())
        .map(|(key, count)| Row { key, count })
        .collect();
    (rows, sites)
}

/// The workspaces a checkout holds, each with its runs and the lookup of its crates' `clippy.toml`: the first, in whose scratch folder the driver is linked and the fixture counted, and the rest.
pub(crate) struct Held<'k> {
    pub(crate) first: (Runs<'k>, Lookup),
    pub(crate) rest: Vec<(Runs<'k>, Lookup)>,
}

/// What counts a checkout's workspaces: the checkout, its workspaces, the budget of each cargo run and what can kill their processes, the driver, what to count, and the caller's layers. Nothing runs until it fits or lists.
#[derive(Clone, Copy)]
pub struct Counter<'a> {
    checkout: &'a Path,
    workspaces: &'a Workspaces,
    budget: &'a Budget,
    killer: &'a dyn Killer,
    driver: &'a Installed,
    counting: &'a Counting,
    layers: Option<&'a dyn Layering>,
}

impl<'a> Counter<'a> {
    /// What counts the workspaces of `workspaces` that `checkout` holds, each cargo run with `budget` and asking `killer` after it, with `driver`, `counting`'s settings, and `layers` for which crates share a layer: with none, every other crate counts.
    pub fn new(
        checkout: &'a Path,
        workspaces: &'a Workspaces,
        budget: &'a Budget,
        killer: &'a dyn Killer,
        driver: &'a Installed,
        counting: &'a Counting,
        layers: Option<&'a dyn Layering>,
    ) -> Counter<'a> {
        Counter {
            checkout,
            workspaces,
            budget,
            killer,
            driver,
            counting,
            layers,
        }
    }

    /// The workspaces the checkout holds, each with its runs once `cargo metadata` listed its members, and each crate's `clippy.toml` looked up as clippy looks it up; a fault when it holds none. A checkout from before a workspace was added has no folder for it.
    fn held(&self) -> Result<Held<'a>, Fault> {
        let checkout = trier_run::checkout::named(self.checkout)?;
        let mut workspaces = (self.workspaces.iter())
            .filter(|workspace| workspace.manifest().under(&checkout).is_file())
            .map(|workspace| {
                let runs = Runs::new(&checkout, workspace, self.budget, self.killer)?;
                Ok::<_, Fault>((runs, Lookup::AsClippy))
            });
        let Some(first) = workspaces.next() else {
            return Err(Fault::new(format!(
                "none of the workspaces is in {}",
                checkout.display()
            )));
        };
        Ok(Held {
            first: first?,
            rest: workspaces.collect::<Result<_, _>>()?,
        })
    }

    /// The workspaces the checkout holds, each with its runs, once the driver fits the toolchain of the first: each workspace's `cargo metadata`, the toolchain's and the driver's `rustc -vV`, the driver's commit, and the hashes of the driver and this program, once. A driver that is missing, of another commit or for another compiler is first built with cargo, which takes minutes, and installed.
    ///
    /// # Errors
    /// The checkout holds no workspace, a program does not run, the driver does not build or still does not fit the toolchain, or the built driver cannot be installed beside the program.
    pub fn fit(&self) -> Result<Fitted<'a>, Fault> {
        self.fitted(self.held()?)
    }

    /// `held`'s workspaces, once the driver fits the toolchain of the first.
    pub(crate) fn fitted(&self, mut held: Held<'a>) -> Result<Fitted<'a>, Fault> {
        let build = Build::fitting(&mut held.first.0, self.driver)?;
        Ok(Fitted {
            counter: *self,
            held,
            build,
        })
    }

    /// Counts the measures `selection` asks for, or the settings' when it asks for none, and pushes each selected site into `found` as a note, or, given `base`, a baseline checkout counted with this counter's own settings, only each selected site this checkout adds against it, by [`Sited::identity`]; a fault for a path or crate asked for that the checkout does not hold. Returns each listed trait path that names no trait any compile sees.
    ///
    /// # Errors
    /// A path asked for is not in the checkout, a counter does not fit, a workspace does not build, the fixture's counts drifted, or a crate asked for is not in the checkout.
    pub fn list<F: Found<Check: From<Check>>>(
        &self,
        selection: &Selection,
        base: Option<&Path>,
        found: &mut F,
    ) -> Result<Vec<DefPath>, Fault> {
        selection.paths_exist(self.checkout)?;
        let base = match base {
            Some(checkout) => {
                let measures = selection.measures(self.counting);
                Some(Counter { checkout, ..*self }.fit()?.count(measures)?)
            }
            None => None,
        };
        self.fit()?.list(selection, base.as_ref(), found)
    }

    /// The runs of each workspace in the checkout, none left out, each made once `lint` read it with its runs.
    pub(crate) fn each_runs(
        &self,
        mut lint: impl FnMut(&mut Runs<'a>) -> Result<Lookup, Fault>,
    ) -> Result<Held<'a>, Fault> {
        let mut runs = |workspace: &Workspace| {
            let mut runs = Runs::new(self.checkout, workspace, self.budget, self.killer)?;
            let lookup = lint(&mut runs)?;
            Ok::<_, Fault>((runs, lookup))
        };
        let first = runs(self.workspaces.first())?;
        let rest = (self.workspaces.iter().skip(1))
            .map(runs)
            .collect::<Result<_, _>>()?;
        Ok(Held { first, rest })
    }

    /// The checkout counted.
    pub(crate) fn checkout(&self) -> &'a Path {
        self.checkout
    }
}

/// A counter once its setup ran: each workspace's runs, and this build once the driver fits the toolchain.
pub struct Fitted<'a> {
    counter: Counter<'a>,
    held: Held<'a>,
    build: Build,
}

impl Fitted<'_> {
    /// The id of this program's build paired with the driver's, which every count of this build carries.
    #[must_use]
    pub fn tool(&self) -> BuildId {
        self.build.tool
    }

    /// Counts `measures`, after the fixture holds its counts.
    ///
    /// # Errors
    /// A workspace does not build, or the fixture's counts drifted.
    pub fn count(self, measures: &[Measure]) -> Result<Count, Fault> {
        self.build.count(self.held, measures, &self.counter)
    }

    /// Each counted file's lines of code of each kind growth tells apart, from the facts a count gathers, after the fixture holds its counts. It shares the gathering with [`Fitted::count`] and tallies no measure's rows.
    ///
    /// # Errors
    /// A workspace does not build, the fixture's counts drifted, or a counted file does not read.
    pub fn kinds(self) -> Result<Kinds, Fault> {
        let (gathered, root) = self.build.gather(self.held, &self.counter)?;
        Kinds::of(&root, &gathered)
    }

    /// Counts `measures` into a table, after the fixture holds its counts.
    ///
    /// # Errors
    /// A workspace does not build, or the fixture's counts drifted.
    pub fn table(self, measures: &[Measure]) -> Result<Table, Fault> {
        let tool = self.tool();
        let count = self.count(measures)?;
        Ok(Table {
            tool,
            measures: measures.to_vec(),
            rows: count.rows,
            answer_share: Some(count.answer_share),
            lines: Some(count.lines),
        })
    }

    /// [`Counter::list`] once fitted, with the paths asked for already checked: the measures [`Selection::measures`] picks, and of the sites, every one or, given `base` (a whole count of the same measures), only [`Count::added`]'s, each then kept by the selection's crates and paths.
    pub(crate) fn list<F: Found<Check: From<Check>>>(
        self,
        selection: &Selection,
        base: Option<&Count>,
        found: &mut F,
    ) -> Result<Vec<DefPath>, Fault> {
        let measures = selection.measures(self.counter.counting);
        let counted = self.count(measures)?;
        if let Some(krate) =
            (selection.crates.iter()).find(|krate| !counted.crates.contains(*krate))
        {
            return Err(Fault::new(format!("no crate of the checkout is {krate}")));
        }
        let sites = match base {
            Some(base) => counted.added(base),
            None => counted.sites.iter().collect(),
        };
        let taken = sites.into_iter().filter(|site| {
            (selection.crates.is_empty() || selection.crates.contains(&site.key.krate))
                && selection.takes_path(&site.at.file)
        });
        for site in taken {
            found.push(site.finding(Severity::Note).under());
        }
        Ok(counted.unseen)
    }
}

/// This build of the program and the driver, once the driver fits the toolchain: the driver linked and hashed once, and the id each count carries, which a driver's fit ties to one toolchain. Making one builds the driver with cargo when none fits.
struct Build {
    driver: Driver,
    tool: BuildId,
}

impl Build {
    /// This build, once `driver` fits the toolchain of the workspace of `runs` and is linked into its scratch folder, with the id of this program paired with the driver's.
    fn fitting(runs: &mut Runs<'_>, driver: &Installed) -> Result<Build, Fault> {
        let toolchain = Verbose::of_rustc(&runs.folder())?;
        let scratch = runs.scratch("count");
        let driver = driver.fitting(runs, &toolchain)?.linked(&scratch)?;
        let tool = facts::paired(facts::digest(&run::this_program()?)?, driver.id);
        Ok(Build { driver, tool })
    }

    /// Counts `measures` in `held`'s workspaces with the listed traits of `counter` and its layers, after the fixture holds its counts in the scratch folder of the first, where the driver is linked, with the budget and killer of `counter`.
    fn count(
        self,
        held: Held<'_>,
        measures: &[Measure],
        counter: &Counter<'_>,
    ) -> Result<Count, Fault> {
        let (gathered, root) = self.gather(held, counter)?;
        let unseen = gathered.unseen_traits();
        let (rows, sites) = tally(measures, &gathered);
        Ok(Count {
            rows,
            sites,
            answer_share: AnswerShare::of(&gathered),
            lines: lines::per_crate(&gathered, &root)?,
            crates: (gathered.manifests.into_iter())
                .map(|manifest| manifest.krate)
                .collect(),
            unseen,
        })
    }

    /// The facts of `held`'s workspaces with the listed traits of `counter` and its layers, after the fixture holds its counts, and the checkout's top.
    fn gather<'l>(
        self,
        held: Held<'_>,
        counter: &Counter<'l>,
    ) -> Result<(Gathered<'l>, PathBuf), Fault> {
        let counting = counter.counting;
        let mut gathered = Gathered::new(counting.traits.clone(), counter.layers);
        let (first, _) = &held.first;
        let root = first.root().to_path_buf();
        let scratch = first.scratch("count");
        Fixture::holding(&scratch, &self.driver, counter.budget, counter.killer)?;
        for (mut runs, lookup) in std::iter::once(held.first).chain(held.rest) {
            gathered.layers.place(&runs);
            facts::gather(&mut runs, &lookup, &self.driver, &mut gathered)?;
        }
        Ok((gathered, root))
    }
}

/// A count of a checkout: each count, each site, the trends beside them, the crates counted, and the listed trait paths that named no trait.
pub struct Count {
    rows: BTreeSet<Row>,
    sites: Vec<Sited>,
    answer_share: AnswerShare,
    lines: BTreeMap<CrateName, Lines>,
    crates: BTreeSet<CrateName>,
    unseen: Vec<DefPath>,
}

impl Count {
    /// Each count, in the order of its key.
    #[must_use]
    pub fn rows(&self) -> &BTreeSet<Row> {
        &self.rows
    }

    /// Each site counted.
    #[must_use]
    pub fn sites(&self) -> &[Sited] {
        &self.sites
    }

    /// The sites this count adds against `base`, a count of the same measures, by [`Sited::identity`], which tells sites apart: every site of each identity this count holds more of than `base` does, since sites alike in identity cannot say which is new. A site whose line moved or changed is not added; a move of its code adds it or not as its identity says; and one removed beside another added with the same identity adds none.
    pub(crate) fn added<'c>(&'c self, base: &Count) -> Vec<&'c Sited> {
        fn tally(sites: &[Sited]) -> BTreeMap<Identity<'_>, usize> {
            let mut held = BTreeMap::new();
            for site in sites {
                *held.entry(site.identity()).or_insert(0) += 1;
            }
            held
        }
        let before = tally(&base.sites);
        let now = tally(&self.sites);
        (self.sites.iter())
            .filter(|site| {
                let identity = site.identity();
                now[&identity] > before.get(&identity).copied().unwrap_or(0)
            })
            .collect()
    }

    /// The answer share at crate edges.
    #[must_use]
    pub fn answer_share(&self) -> &AnswerShare {
        &self.answer_share
    }

    /// Each crate's lines of code, docs, tests and blank lines.
    #[must_use]
    pub fn lines(&self) -> &BTreeMap<CrateName, Lines> {
        &self.lines
    }
    /// Each listed trait path that names no trait any compile sees, so it checks nothing.
    #[must_use]
    pub fn unseen(&self) -> &[DefPath] {
        &self.unseen
    }
}

/// A table of counts, as a count writes it and a later count reads it to compare with.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// The id of the build of the program and driver that counted.
    tool: BuildId,
    /// The measures counted, which a compare counts again.
    measures: Vec<Measure>,
    rows: BTreeSet<Row>,
    /// A trend beside the counts: no row holds it and no compare reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer_share: Option<AnswerShare>,
    /// Each crate's lines of code, docs, tests and blank lines: a trend, as `answer_share` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lines: Option<BTreeMap<CrateName, Lines>>,
}

impl Table {
    /// The table written at `path`.
    ///
    /// # Errors
    /// The file does not read, or is not a table of counts.
    pub fn read(path: &Path) -> Result<Table, Fault> {
        let text = std::fs::read_to_string(path).map_err(Fault::io(path))?;
        serde_json::from_str(&text).map_err(as_table(path))
    }

    /// Writes the table to `path` as JSON.
    ///
    /// # Errors
    /// The file cannot be written.
    pub fn write(&self, path: &Path) -> Result<(), Fault> {
        let json = serde_json::to_string_pretty(self).map_err(as_table(path))?;
        std::fs::write(path, json + "\n").map_err(Fault::io(path))
    }

    /// The id of the build of the program and driver that counted.
    #[must_use]
    pub fn tool(&self) -> BuildId {
        self.tool
    }

    /// The measures counted.
    #[must_use]
    pub fn measures(&self) -> &[Measure] {
        &self.measures
    }

    /// Each count, in the order of its key.
    #[must_use]
    pub fn rows(&self) -> &BTreeSet<Row> {
        &self.rows
    }

    /// Tells on stderr, as progress of `step`, each measure's total across the crates, the answer share and the lines.
    pub fn tell_totals(&self, step: &str) {
        for measure in &self.measures {
            let total: u64 = (self.rows.iter())
                .filter(|row| row.key().is_of(*measure))
                .map(Row::count)
                .sum();
            run::tell(format!("{step}: {measure}: {total}"));
        }
        if let Some(share) = &self.answer_share {
            run::tell(format!("{step}: answer share: {}", share.summary()));
        }
        if let Some(lines) = &self.lines {
            let all =
                (lines.values()).fold(Lines::default(), |all, krate| all.with(*krate, Add::add));
            let [code, docs, tests, blank] = all.kinds();
            run::tell(format!(
                "{step}: lines: {code} code, {docs} docs, {tests} tests, {blank} blank"
            ));
        }
    }
}

/// A function that makes the fault of a table at `path` that did not read or write as JSON.
fn as_table(path: &Path) -> impl FnOnce(serde_json::Error) -> Fault + '_ {
    move |error| Fault::new(format!("{} as a table of counts: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use trier_facts::{ItemRef, Name, Pos, Segment};

    use super::measures::Detail;
    use super::*;

    /// A forwards site in `krate` at `file:line`, held by the item `within`.
    fn site(krate: &str, within: Option<&str>, file: &str, line: u32) -> Sited {
        made(
            Measure::Forwards,
            krate,
            within.map(DefPath::from),
            None,
            (file, line),
        )
    }

    /// A site of `measure` in `krate` at `file:line`, held by the item `within`, with a detail naming the item `about` of a crate.
    fn made(
        measure: Measure,
        krate: &str,
        within: Option<DefPath>,
        about: Option<(&str, DefPath)>,
        (file, line): (&str, u32),
    ) -> Sited {
        let item = |(krate, path): (&str, DefPath)| ItemRef::External {
            krate: krate.into(),
            path,
        };
        Sited {
            key: Key {
                measure,
                lint: None,
                krate: krate.into(),
            },
            at: Pos {
                file: file.into(),
                line,
                col: 1,
            },
            detail: about.map(|about| Detail::Item { item: item(about) }),
            within,
            grows: None,
        }
    }

    /// A path of modules, then an impl of the trait `implements` for the type `of` when it names one, then the function `f`.
    fn in_impl(modules: &str, of: &str, implements: Option<&str>) -> DefPath {
        (modules.split("::").map(|name| Segment::Name(name.into())))
            .chain([
                Segment::Impl {
                    of: of.into(),
                    implements: implements.map(Name::from),
                },
                Segment::Name("f".into()),
            ])
            .collect()
    }

    #[test]
    fn a_forwards_site_moved_to_another_module_and_crate_adds_none() {
        let base = count(vec![site("a", Some("m::f"), "src/a.rs", 3)]);
        let head = count(vec![site("b", Some("n::f"), "src/b.rs", 3)]);
        assert_eq!(added(&head, &base), Vec::<String>::new());
    }

    #[test]
    fn a_forwards_site_in_an_impl_moved_between_modules_adds_none() {
        let site = |modules, line| {
            made(
                Measure::Forwards,
                "a",
                Some(in_impl(modules, "S", Some("T"))),
                None,
                ("src/a.rs", line),
            )
        };
        let base = count(vec![site("m", 3)]);
        let head = count(vec![site("n", 30)]);
        assert_eq!(added(&head, &base), Vec::<String>::new());
    }

    #[test]
    fn an_impl_is_not_a_module_of_the_same_name() {
        let held = |within: DefPath| {
            count(vec![made(
                Measure::Forwards,
                "a",
                Some(within),
                None,
                ("src/a.rs", 1),
            )])
        };
        let module = DefPath::from("m::S::f");
        let inherent = in_impl("m", "S", None);
        assert_eq!(added(&held(inherent), &held(module)), ["src/a.rs:1"]);
    }

    #[test]
    fn an_enum_matches_site_whose_reader_moved_inside_its_crate_adds_none() {
        let site = |within: &str| {
            made(
                Measure::EnumMatchesOutsideCrate,
                "a",
                Some(within.into()),
                Some(("b", "e::E".into())),
                ("src/a.rs", 3),
            )
        };
        let base = count(vec![site("m::f")]);
        let head = count(vec![site("n::f")]);
        assert_eq!(added(&head, &base), Vec::<String>::new());
    }

    #[test]
    fn an_enum_matches_site_whose_reader_moved_out_of_its_owners_crate_is_added() {
        let site = |krate: &str| {
            made(
                Measure::EnumMatchesOutsideCrate,
                krate,
                Some("m::f".into()),
                Some(("c", "e::E".into())),
                ("src/a.rs", 3),
            )
        };
        let base = count(vec![]);
        let head = count(vec![site("b")]);
        assert_eq!(added(&head, &base), ["src/a.rs:3"]);
    }

    #[test]
    fn an_enum_matches_site_whose_reader_moved_between_crates_other_than_its_owners_adds_none() {
        let site = |krate: &str| {
            made(
                Measure::EnumMatchesOutsideCrate,
                krate,
                Some("m::f".into()),
                Some(("c", "e::E".into())),
                ("src/a.rs", 3),
            )
        };
        let base = count(vec![site("a")]);
        let head = count(vec![site("b")]);
        assert_eq!(added(&head, &base), Vec::<String>::new());
    }

    #[test]
    fn a_site_of_a_measure_known_by_path_is_added_when_its_detail_item_moves_to_another_module() {
        let site = |item: &str| {
            made(
                Measure::TwinEnums,
                "a",
                None,
                Some(("a", item.into())),
                ("src/a.rs", 3),
            )
        };
        let base = count(vec![site("m::E")]);
        let head = count(vec![site("n::E")]);
        assert_eq!(added(&head, &base), ["src/a.rs:3"]);
    }

    #[test]
    fn an_item_alone_site_keeps_its_identity_when_its_detail_item_moves_to_another_crate() {
        let site = |krate: &str, item: &str| {
            made(
                Measure::WrapperEnums,
                "a",
                Some("w::Wrap".into()),
                Some((krate, item.into())),
                ("src/a.rs", 3),
            )
        };
        let base = count(vec![site("b", "m::E")]);
        let head = count(vec![site("c", "n::E")]);
        assert_eq!(added(&head, &base), Vec::<String>::new());
    }

    #[test]
    fn an_enum_matches_site_whose_owner_moved_to_another_crate_is_added() {
        let site = |owner: &str| {
            made(
                Measure::EnumMatchesOutsideCrate,
                "a",
                Some("m::f".into()),
                Some((owner, "e::E".into())),
                ("src/a.rs", 3),
            )
        };
        let base = count(vec![site("b")]);
        let head = count(vec![site("c")]);
        assert_eq!(added(&head, &base), ["src/a.rs:3"]);
    }

    #[test]
    fn an_enum_matches_site_whose_owner_moved_inside_its_crate_adds_none() {
        let site = |item: &str| {
            made(
                Measure::EnumMatchesOutsideCrate,
                "a",
                Some("m::f".into()),
                Some(("b", item.into())),
                ("src/a.rs", 3),
            )
        };
        let base = count(vec![site("m::E")]);
        let head = count(vec![site("n::E")]);
        assert_eq!(added(&head, &base), Vec::<String>::new());
    }

    fn count(sites: Vec<Sited>) -> Count {
        Count {
            rows: BTreeSet::new(),
            sites,
            answer_share: AnswerShare::of(&Gathered::new(Traits::default(), None)),
            lines: BTreeMap::new(),
            crates: BTreeSet::new(),
            unseen: Vec::new(),
        }
    }

    /// Where each added site is, as `file:line`.
    fn added(head: &Count, base: &Count) -> Vec<String> {
        (head.added(base).iter())
            .map(|site| site.at.to_string())
            .collect()
    }

    #[test]
    fn a_moved_line_or_a_file_moved_with_its_module_name_adds_no_site() {
        let base = count(vec![site("a", Some("m::f"), "src/a.rs", 3)]);
        let head = count(vec![site("a", Some("m::f"), "src/b.rs", 40)]);
        assert_eq!(added(&head, &base), Vec::<String>::new());
    }

    #[test]
    fn a_site_in_a_new_item_is_added() {
        let base = count(vec![site("a", Some("m::f"), "src/a.rs", 3)]);
        let head = count(vec![
            site("a", Some("m::f"), "src/a.rs", 3),
            site("a", Some("m::g"), "src/a.rs", 9),
        ]);
        assert_eq!(added(&head, &base), ["src/a.rs:9"]);
    }

    #[test]
    fn a_site_known_by_its_file_is_added_in_another_file() {
        let base = count(vec![site("a", None, "src/a.rs", 3)]);
        let head = count(vec![
            site("a", None, "src/a.rs", 30),
            site("a", None, "src/b.rs", 3),
        ]);
        assert_eq!(added(&head, &base), ["src/b.rs:3"]);
    }

    #[test]
    fn a_group_that_grew_lists_all_its_sites() {
        let base = count(vec![site("a", Some("m::f"), "src/a.rs", 3)]);
        let head = count(vec![
            site("a", Some("m::f"), "src/a.rs", 3),
            site("a", Some("m::f"), "src/a.rs", 8),
        ]);
        assert_eq!(added(&head, &base), ["src/a.rs:3", "src/a.rs:8"]);
    }

    #[test]
    fn a_site_removed_beside_one_added_in_its_group_adds_none() {
        let base = count(vec![
            site("a", Some("m::f"), "src/a.rs", 3),
            site("a", Some("m::f"), "src/a.rs", 8),
        ]);
        let head = count(vec![
            site("a", Some("m::f"), "src/a.rs", 3),
            site("a", Some("m::f"), "src/a.rs", 20),
        ]);
        assert_eq!(added(&head, &base), Vec::<String>::new());
    }
}
