use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use clap::ValueEnum as _;
use serde::de::{self, Unexpected};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use trier_facts::{
    CrateName, DefPath, DisallowedList, DisallowedUse, Enum, EnumSite, ItemRef, LintName, Name,
    OwnName, PanicKind, PartKind, Pos, PublicType, RawForm, RawPosition, Reexport, Stripped,
};

use trier_run::report::{Finding, Severity, Site};

use super::facts::{Compiled, Gathered};
use super::kinds::{CodeKind, Grows};
use crate::report::{Check, Holder, Kind};

/// What a count counts per crate. Each has one name, `like-this`, which the settings, a saved count and every message use; the derive gives the name and the list of every measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, clap::ValueEnum)]
pub enum Measure {
    /// `allow` and `expect` attributes, inner and outer and through `cfg_attr`, one row per lint they name, that the checkout wrote, and each lint a crate's manifest allows.
    SwitchOffs,
    /// Uses of the nearest `clippy.toml`'s disallowed paths that clippy flags: in all code but a derive's output and an outside function-like macro's output.
    DisallowedUses,
    /// `unwrap`, `expect` and `panic!` outside tests, that the checkout wrote.
    Panics,
    /// Public items of libraries that no other crate of the checkout names.
    PublicUnusedOutside,
    /// Public items of libraries that nothing names.
    PublicUnused,
    /// Public fields, and public methods whose body only returns one of the receiver's fields, that a crate other than their own reads or calls outside tests.
    PartsReadOutside,
    /// Uses outside tests, that the checkout wrote, of another crate's id: a struct of one integer field, beside any `PhantomData`, that its crate keys a std map or set in a field's type by, indexes an `Index` impl by, or indexes a `[]` by through its field. A use reads its field, compares it, or passes it to a function or index of its crate.
    IdsReadOutside,
    /// Matches, `if let`s and comparisons over a checkout enum that another crate defines, in tests too, that the checkout wrote, but for a whole match, which `whole-enum-matches-outside-crate` lists apart.
    EnumMatchesOutsideCrate,
    /// Whole matches in tests too, that the checkout wrote, over a checkout enum that another crate defines: a `match` of a value of that enum with an arm for each variant and no catch-all arm, whose patterns name no other checkout enum. It lists apart the matches the rules may allow, a translator of a stage's whole output or a reader acting on every outcome of a verdict, from those a reader uses to work out a fact of the owner's from every case, which is a fault. A person reads each site and tells which it is. Each counts at the match, and its finding names the enum.
    WholeEnumMatchesOutsideCrate,
    /// Impls outside tests, that the checkout wrote, of a trait of at least 3 methods that another crate of the checkout defines, such as a visitor or fold, in which more than half the methods take the trait's provided body or give one value that reads no argument: a literal, `()`, `None`, `Default::default()` or one variant of the implementer's own enum.
    ForeignVisitorImpls,
    /// Functions outside tests, that the checkout wrote, other than `main` and a trait's or trait impl's, whose whole body, after any `&`, `*`, parentheses and one `?`, is one call of a function or method, or one read of a field, or a `return` of one, with every argument and receiver a parameter, a literal, a constant, or a field, borrow, deref or argument-free method call of one: a forward that adds nothing to what it calls or reads. A constructor call builds a value and is no forward. Each counts at the function.
    Forwards,
    /// Structs of libraries outside tests, that the checkout wrote, nameable from outside their crate, whose one field beside any `PhantomData` is hidden and holds, directly or behind a `Box`, `Rc` or `Arc`, a hidden enum of their crate, with public inherent methods that each test one variant of that field, at least two variants among them: a hidden enum given back a function per variant. Hidden is not nameable from outside the crate. Each counts at the struct, and its finding names the enum.
    WrapperEnums,
    /// Functions of libraries outside tests, that the checkout wrote, nameable from outside their crate, that return `bool`, an `Option` or a `Result` and whose whole body is one `match`, `if let` or `matches!` on a hidden enum of their crate that tests one variant against the rest: the arms of that variant give `true`, or `Some` or `Ok` of a binding, and every other arm gives `false`, `None`, or `Err` of a literal, `()`, a constant or a unit variant; or that projects one to one: its two arms each name a variant of their own, one giving `Ok` and the other `Err` of a binding of its own pattern. Such an answer hands the hidden cases back. An answer that groups variants into a fact, with `true`, `Some` or `Ok` from several, is the owner's and does not count, and neither does an answer with a guard, or a function that returns the owner's own enum, a verdict. Each counts at the function, and its finding names the enum.
    RestatingAnswers,
    /// Impls outside tests, that the checkout wrote, of a cases trait that another library of the checkout defines: a trait nameable from outside, of at least two methods, that its crate calls from a `match` over one of its own enums, a different method in each of at least two arms, each call passing nothing but the pattern bindings of its arm or of an arm of a match around it, or borrows, derefs or clones of them, beside the receiver. A trait whose methods take values the owner computed is the owner interpreting over a domain and is no cases trait. The impl decides by the owner's cases through the trait. Each counts at the impl's trait path, and its finding names the trait.
    ForeignCasesImpls,
    /// Raw text or bytes in the public signatures and fields of libraries.
    RawTextInPublic,
    /// `static mut`s, `static`s whose type has interior mutability, and `thread_local!` keys, in tests too, that the checkout wrote.
    GlobalState,
    /// Catch-all arms of matches over a checkout enum, in tests too, that the checkout wrote.
    CatchAllArms,
    /// Types that implement `std::error::Error` beyond the first in a crate, outside tests.
    ErrorTypes,
    /// Impls of `std::error::Error`, and of `Display` for a type that implements it, that the source holds outside any macro's output, outside tests.
    HandWrittenErrors,
    /// Second paths from outside a library to a name, that the checkout wrote: a `pub use` outside the root, a root re-export of a name with a path of its own or that no public signature names, and a public alias of another crate's type.
    ReExports,
    /// Re-exports from a library of an item from outside its layer, or from outside the crate when the caller declares no layer, that the checkout wrote: a `pub use` nameable from outside, in any module, and a public alias of such a type.
    ForeignReExports,
    /// Items that `cfg` leaves out of every compile of their crate that reads their file, that the checkout wrote.
    CfgDeadItems,
    /// Struct literals and constructor calls that fill at least 3 of a checkout struct's fields, and three quarters of them, from the same-named fields of values of one other type, that the checkout wrote.
    FieldCopies,
    /// Checkout enums that share at least 3 variant names, and half the smaller enum's, with another checkout enum, each in its own crate, that the checkout wrote.
    TwinEnums,
    /// Structs, enums, unions and traits of libraries, nameable from outside, whose name another such type or trait of the checkout also has, each in its own crate.
    SameNameTypes,
    /// Impls the source holds, outside any macro's output, of a trait that takes a listed own-impl marker among its supertraits, in the crate that defines the trait. A package's tests, examples and binaries are crates of their own.
    OwnImpls,
    /// Impls of a trait that a listed forbidden impl names, in a crate it names, whoever wrote them.
    ForbiddenImpls,
    /// Crates whose manifest does not take `[lints] workspace = true`.
    NoWorkspaceLints,
    /// Dependencies with no comment on their line or above it in the manifest.
    UncommentedDependencies,
}

/// What one count counts: a measure, the lint a switch-off names, and a crate. The table's rows, the tally and each listed site share it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Key {
    pub(super) measure: Measure,
    /// The lint a switch-off names; none for every other measure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) lint: Option<LintName>,
    #[serde(rename = "crate")]
    pub(super) krate: CrateName,
}

impl Key {
    /// Whether it counts `measure`, of any lint.
    #[must_use]
    pub fn is_of(&self, measure: Measure) -> bool {
        self.measure == measure
    }

    /// Whether `other` counts the same measure and lint, in any crate: the counts a total across crates adds up.
    #[must_use]
    pub fn same_series(&self, other: &Key) -> bool {
        self.measure == other.measure && self.lint == other.lint
    }

    /// Its measure, and the lint it names when it names one, as `measure of lint`.
    pub fn series(&self) -> impl fmt::Display + '_ {
        let lint = (self.lint.as_ref()).map_or_else(String::new, |lint| format!(" of {lint}"));
        format!("{}{lint}", self.measure)
    }

    /// The crate whose count it is.
    #[must_use]
    pub fn krate(&self) -> &CrateName {
        &self.krate
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.measure)?;
        if let Some(lint) = &self.lint {
            write!(f, " {lint}")?;
        }
        write!(f, " in {}", self.krate)
    }
}

/// What the driver recorded about a site beyond its place, for the measures whose facts say more. The report writes each fact as its message does, as its display text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(untagged)]
pub(crate) enum Detail {
    /// What panics.
    Panic {
        #[serde(serialize_with = "shown")]
        kind: PanicKind,
    },
    /// The list and the entry the use breaks.
    Disallowed {
        #[serde(serialize_with = "shown")]
        list: DisallowedList,
        #[serde(serialize_with = "shown")]
        entry: DefPath,
    },
    /// Where in a public item the raw form is, and which form.
    Raw {
        #[serde(serialize_with = "shown")]
        position: RawPosition,
        #[serde(serialize_with = "shown")]
        form: RawForm,
    },
    /// The item the site is about: the checkout enum whose variants it names, an enum's twin, what a second path names, the type an error impl is for, the id a use reads, the trait a visitor or cases impl implements, the enum a wrapper wraps, or the enum a restating answer matches.
    Item {
        #[serde(serialize_with = "shown")]
        item: ItemRef,
    },
    /// The type a twin is copied from, and the type it builds.
    Twin {
        #[serde(serialize_with = "shown")]
        from: ItemRef,
        #[serde(serialize_with = "shown")]
        to: ItemRef,
    },
    /// The part, and the crates that read it.
    Read {
        #[serde(serialize_with = "shown")]
        item: ItemRef,
        #[serde(serialize_with = "shown")]
        readers: Readers,
    },
}

/// The crates that read a part, in name order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Readers(BTreeSet<CrateName>);

impl fmt::Display for Readers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, krate) in self.0.iter().enumerate() {
            if at > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{krate}")?;
        }
        Ok(())
    }
}

/// Serializes a value as its display text.
pub(crate) fn shown<T: fmt::Display, S: Serializer>(
    value: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

impl fmt::Display for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Detail::Panic { kind } => write!(f, "{kind}"),
            Detail::Disallowed { list, entry } => write!(f, "{list} {entry}"),
            Detail::Raw { position, form } => write!(f, "{form} in {position}"),
            Detail::Item { item } => write!(f, "{item}"),
            Detail::Twin { from, to } => write!(f, "{from} into {to}"),
            Detail::Read { item, readers } => write!(f, "{item} read by {readers}"),
        }
    }
}

/// One counted site: the count it adds to, where it is, and its detail when the measure's fact has one.
#[derive(Debug)]
pub struct Sited {
    pub(super) key: Key,
    pub(super) at: Pos,
    pub(super) detail: Option<Detail>,
    /// The path in the site's crate of the item that holds it or that it is, for the measures whose facts name one; none for the rest. `Sited::identity` keeps only its own name for a measure known by own names, so a move to another module keeps the site.
    pub(super) within: Option<DefPath>,
    /// The lines the counted item or expression spans and the kind of code growth counts them as, for the measures [`Grows`] names; none for the rest.
    pub(super) grows: Option<Grows>,
}

/// What tells a site apart from the other sites of its checkout when its code moves, as its measure is [`Known`]: its measure and lint, the item that holds it or else its file, the item its detail is about, and, for a measure known by path, the site's crate; for all but a site of its item alone, the crate of that item. Never its place. Sites alike in all of these cannot be told apart, so `Count::added` treats them as one group.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Identity<'s> {
    measure: Measure,
    lint: Option<&'s LintName>,
    /// The site's crate; none unless its measure is known by path.
    krate: Option<&'s CrateName>,
    within: Within<'s>,
    /// The item the detail is about: its crate, none for a site of its item alone, and its name.
    about: Option<(Option<&'s CrateName>, Named<'s>)>,
}

/// Where an [`Identity`] holds its site: in an item, or, when the facts name none, in a file.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Within<'s> {
    Item(Named<'s>),
    File(&'s std::path::Path),
}

/// An item as an [`Identity`] names it: by the own name a move keeps, for a measure known by it, or else by its whole path in its crate.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Named<'s> {
    Own(OwnName<'s>),
    Path(&'s DefPath),
}

/// How a measure's sites are known when their code moves.
#[derive(Clone, Copy)]
enum Known {
    /// A fact of the item that holds it alone: by own names, with no crate, so a move to another module or crate keeps it.
    ItemAlone,
    /// A crossing of the owner's crate: by own names and the owner's crate, with no reader's crate, so a reader that moves to another crate and reads the same owner keeps it, and one moved out of its owner's crate is added.
    Crossing,
    /// By its crate and file, and the item its detail names by its crate and whole path, so a move of that item to another module adds it.
    Path,
}

impl Known {
    /// An item of this knowledge as an identity names it.
    fn names(self, path: &DefPath) -> Named<'_> {
        match self {
            Known::ItemAlone | Known::Crossing => Named::Own(path.own_name()),
            Known::Path => Named::Path(path),
        }
    }
}

impl Detail {
    /// The item the detail is about, for a detail that names one.
    fn about(&self) -> Option<&ItemRef> {
        match self {
            Detail::Item { item } | Detail::Read { item, .. } => Some(item),
            Detail::Twin { from, .. } => Some(from),
            Detail::Panic { .. } | Detail::Disallowed { .. } | Detail::Raw { .. } => None,
        }
    }
}

impl Sited {
    /// What tells it apart from the other sites of its checkout when its code moves.
    pub(super) fn identity(&self) -> Identity<'_> {
        let known = self.key.measure.known();
        Identity {
            measure: self.key.measure,
            lint: self.key.lint.as_ref(),
            krate: match known {
                Known::ItemAlone | Known::Crossing => None,
                Known::Path => Some(&self.key.krate),
            },
            within: self
                .within
                .as_ref()
                .map_or(Within::File(&self.at.file), |path| {
                    Within::Item(known.names(path))
                }),
            about: (self.detail.as_ref())
                .and_then(Detail::about)
                .map(|item| match known {
                    Known::ItemAlone => (None, known.names(item.path())),
                    Known::Crossing | Known::Path => (Some(item.krate()), known.names(item.path())),
                }),
        }
    }

    /// The count it adds to.
    #[must_use]
    pub fn key(&self) -> &Key {
        &self.key
    }

    /// Where it is.
    #[must_use]
    pub fn at(&self) -> &Pos {
        &self.at
    }

    /// The site as a finding of `severity`: its key and detail as the check, its place, and its detail as the message.
    pub fn finding(&self, severity: Severity) -> Finding<Check> {
        let message =
            (self.detail.as_ref()).map_or_else(|| "counted".to_owned(), ToString::to_string);
        let check = Kind::Counted {
            key: self.key.clone(),
            detail: self.detail.clone(),
            within: self.within.clone().map(Holder::from),
        };
        Finding::new(
            check.into(),
            severity,
            Some(Site::from(self.at.clone())),
            &message,
        )
    }
}

impl fmt::Display for Measure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.to_possible_value() {
            Some(name) => f.write_str(name.get_name()),
            None => Ok(()),
        }
    }
}

impl Serialize for Measure {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Measure {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Measure, D::Error> {
        let name = String::deserialize(deserializer)?;
        (Measure::value_variants().iter())
            .find(|measure| measure.to_string() == name)
            .copied()
            .ok_or_else(|| de::Error::invalid_value(Unexpected::Str(&name), &"a measure's name"))
    }
}

impl Measure {
    /// Every measure.
    #[must_use]
    pub fn all() -> &'static [Measure] {
        Measure::value_variants()
    }

    /// How a site of this measure is known when its code moves. A measure known by own names is one that builds its sites with `held`, so each names its holding item.
    fn known(self) -> Known {
        match self {
            Measure::Forwards | Measure::WrapperEnums | Measure::RestatingAnswers => {
                Known::ItemAlone
            }
            Measure::EnumMatchesOutsideCrate
            | Measure::WholeEnumMatchesOutsideCrate
            | Measure::ForeignCasesImpls
            | Measure::ForeignVisitorImpls => Known::Crossing,
            Measure::SwitchOffs
            | Measure::DisallowedUses
            | Measure::Panics
            | Measure::PublicUnusedOutside
            | Measure::PublicUnused
            | Measure::PartsReadOutside
            | Measure::IdsReadOutside
            | Measure::RawTextInPublic
            | Measure::GlobalState
            | Measure::CatchAllArms
            | Measure::ErrorTypes
            | Measure::HandWrittenErrors
            | Measure::ReExports
            | Measure::ForeignReExports
            | Measure::CfgDeadItems
            | Measure::FieldCopies
            | Measure::TwinEnums
            | Measure::SameNameTypes
            | Measure::OwnImpls
            | Measure::ForbiddenImpls
            | Measure::NoWorkspaceLints
            | Measure::UncommentedDependencies => Known::Path,
        }
    }

    /// Every site this measure counts in `gathered`, each once however many compiles hold it.
    pub(super) fn sites(self, gathered: &Gathered) -> Vec<Sited> {
        let compiles = &gathered.compiles;
        match self {
            Measure::SwitchOffs => switch_offs(self, gathered),
            Measure::DisallowedUses => disallowed_uses(self, compiles),
            Measure::Panics => panics(self, compiles),
            Measure::PublicUnusedOutside => unused(self, compiles, true),
            Measure::PublicUnused => unused(self, compiles, false),
            Measure::PartsReadOutside => parts_read_outside(self, compiles),
            Measure::IdsReadOutside => ids_read_outside(self, compiles),
            Measure::EnumMatchesOutsideCrate => enum_matches(self, compiles),
            Measure::WholeEnumMatchesOutsideCrate => whole_enum_matches(self, compiles),
            Measure::ForeignVisitorImpls => foreign_visitor_impls(self, compiles),
            Measure::Forwards => forwards(self, compiles),
            Measure::WrapperEnums => wrapper_enums(self, compiles),
            Measure::RestatingAnswers => restating_answers(self, compiles),
            Measure::ForeignCasesImpls => foreign_cases_impls(self, compiles),
            Measure::RawTextInPublic => raw_text(self, compiles),
            Measure::GlobalState => global_state(self, compiles),
            Measure::CatchAllArms => catch_all_arms(self, compiles),
            Measure::ErrorTypes => error_types(self, compiles),
            Measure::HandWrittenErrors => hand_written_errors(self, compiles),
            Measure::ReExports => reexports(self, compiles, |reexport, _| reexport.second),
            Measure::ForeignReExports => reexports(self, compiles, |reexport, krate| {
                (reexport.item.as_ref()).is_some_and(|item| {
                    item.krate() != krate && !gathered.layers.share(item.krate(), krate)
                })
            }),
            Measure::CfgDeadItems => cfg_dead(self, compiles),
            Measure::FieldCopies => field_copies(self, compiles),
            Measure::TwinEnums => twin_enums(self, compiles),
            Measure::SameNameTypes => same_name_types(self, compiles),
            Measure::OwnImpls => own_impls(self, compiles, &gathered.traits),
            Measure::ForbiddenImpls => forbidden_impls(self, compiles, &gathered.traits),
            Measure::NoWorkspaceLints => (gathered.manifests.iter())
                .filter(|manifest| !manifest.workspace_lints)
                .map(|manifest| {
                    let at = Pos {
                        file: manifest.file.clone(),
                        line: 1,
                        col: 1,
                    };
                    self.site(&manifest.krate, &at)
                })
                .collect(),
            Measure::UncommentedDependencies => (gathered.manifests.iter())
                .flat_map(|manifest| {
                    (manifest.uncommented.iter()).map(|at| self.site(&manifest.krate, at))
                })
                .collect(),
        }
    }

    /// A site of this measure in `krate` at `at`, with no lint and no detail.
    fn site(self, krate: &CrateName, at: &Pos) -> Sited {
        Sited {
            key: Key {
                measure: self,
                lint: None,
                krate: krate.clone(),
            },
            at: at.clone(),
            detail: None,
            within: None,
            grows: None,
        }
    }

    /// A site of this measure in `krate` at `at`, held by the item at `within` in its crate, for the measures whose facts name one.
    fn held(self, krate: &CrateName, at: &Pos, within: &DefPath) -> Sited {
        Sited {
            within: Some(within.clone()),
            ..self.site(krate, at)
        }
    }
}

/// One per forward in a shipping compile that the checkout wrote, at the function, its lines growing as hidden parts when it [`hides`](trier_facts::Forward::hides) and as forwards otherwise.
fn forwards(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(
        (compiles.iter().filter(|compiled| compiled.ships())).flat_map(|compiled| {
            (compiled.facts.forwards.iter())
                .filter(|found| found.origin.by_checkout())
                .filter_map(|found| {
                    let at = found.item.at()?;
                    let mut site = measure.held(&compiled.krate, at, found.item.path());
                    let kind = if found.hides {
                        CodeKind::HiddenParts
                    } else {
                        CodeKind::Forwards
                    };
                    site.grows = Some(Grows {
                        kind,
                        spans: vec![found.span.clone()],
                    });
                    Some((at.clone(), site))
                })
        }),
    )
}

/// One per wrapper in a shipping library compile that the checkout wrote whose tests name at least [`WRAPPER_VARIANTS`] variants, at the struct, naming the enum it wraps; the struct's lines and its tests' grow as hidden parts.
fn wrapper_enums(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(
        (compiles.iter().filter(|compiled| compiled.is_lib())).flat_map(|compiled| {
            (compiled.facts.wrappers.iter())
                .filter(|found| found.origin.by_checkout())
                .filter(|found| {
                    let tested: BTreeSet<&Name> =
                        found.tests.iter().map(|test| &test.variant).collect();
                    tested.len() >= WRAPPER_VARIANTS
                })
                .filter_map(|found| {
                    let at = found.item.at()?;
                    let mut site = measure.held(&compiled.krate, at, found.item.path());
                    site.detail = Some(Detail::Item {
                        item: found.wraps.clone(),
                    });
                    let tests = found.tests.iter().map(|test| test.span.clone());
                    site.grows = Some(Grows {
                        kind: CodeKind::HiddenParts,
                        spans: std::iter::once(found.span.clone()).chain(tests).collect(),
                    });
                    Some((at.clone(), site))
                })
        }),
    )
}

/// The fewest variants a wrapper's methods test for it to count in `wrapper-enums`: one tested variant is a single answer, and two begin to give the cases back.
const WRAPPER_VARIANTS: usize = 2;

/// One per restating answer in a shipping library compile that the checkout wrote, at the function, naming the enum it matches; its lines grow as hidden parts.
fn restating_answers(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(
        (compiles.iter().filter(|compiled| compiled.is_lib())).flat_map(|compiled| {
            (compiled.facts.restating_answers.iter())
                .filter(|found| found.origin.by_checkout())
                .filter_map(|found| {
                    let at = found.item.at()?;
                    let mut site = measure.held(&compiled.krate, at, found.item.path());
                    site.detail = Some(Detail::Item {
                        item: found.matches.clone(),
                    });
                    site.grows = Some(Grows {
                        kind: CodeKind::HiddenParts,
                        spans: vec![found.span.clone()],
                    });
                    Some((at.clone(), site))
                })
        }),
    )
}

/// One per impl the checkout wrote, in a shipping compile, of a cases trait of another crate's shipping library compile, at the impl's trait path, naming the trait; the impl's lines grow as cases.
fn foreign_cases_impls(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    let traits: BTreeMap<&ItemRef, &CrateName> = (compiles.iter())
        .flat_map(|compiled| {
            compiled
                .cases_traits()
                .map(move |found| (&found.item, &compiled.krate))
        })
        .collect();
    once(
        (compiles.iter().filter(|compiled| compiled.ships())).flat_map(|compiled| {
            let traits = &traits;
            (compiled.facts.foreign_impls.iter())
                .filter(|found| found.origin.by_checkout())
                .filter(move |found| {
                    (traits.get(&found.implements)).is_some_and(|owner| **owner != compiled.krate)
                })
                .map(|found| {
                    let mut site = measure.held(&compiled.krate, &found.at, &found.within);
                    site.detail = Some(Detail::Item {
                        item: found.implements.clone(),
                    });
                    site.grows = Some(Grows {
                        kind: CodeKind::Cases,
                        spans: vec![found.span.clone()],
                    });
                    (found.at.clone(), site)
                })
        }),
    )
}

/// The sites, each kept once by its key, the first compile's crate winning.
fn once<K: Ord>(sites: impl IntoIterator<Item = (K, Sited)>) -> Vec<Sited> {
    let mut kept = BTreeMap::new();
    for (key, site) in sites {
        kept.entry(key).or_insert(site);
    }
    kept.into_values().collect()
}

/// One per lint each `allow` or `expect` the checkout wrote names, and one per lint each crate's manifest allows.
fn switch_offs(measure: Measure, gathered: &Gathered) -> Vec<Sited> {
    let site = |krate, at, lint: &LintName| {
        let mut site = measure.site(krate, at);
        site.key.lint = Some(lint.clone());
        site
    };
    let mut sites = once(gathered.compiles.iter().flat_map(|compiled| {
        (compiled.facts.switch_offs.iter())
            .filter(|off| off.origin.by_checkout())
            .flat_map(move |off| {
                (off.lints.iter()).map(move |lint| {
                    (
                        (off.at.clone(), lint.clone()),
                        site(&compiled.krate, &off.at, lint),
                    )
                })
            })
    }));
    for manifest in &gathered.manifests {
        sites.extend((manifest.allowed.iter()).map(|(lint, at)| site(&manifest.krate, at, lint)));
    }
    sites
}

/// The uses of a `clippy.toml` entry in `compiled` that clippy flags: not in a derive's output or an outside macro's.
fn flagged(compiled: &Compiled) -> impl Iterator<Item = &DisallowedUse> {
    (compiled.facts.disallowed.iter()).filter(|used| used.origin.linted())
}

/// The place of each use of a `clippy.toml` entry that clippy flags, once in each compile that holds it, as a clippy run over the same compiles reports them.
pub(super) fn flagged_places<'g>(gathered: &'g Gathered<'_>) -> impl Iterator<Item = &'g Pos> {
    (gathered.compiles.iter())
        .flat_map(flagged)
        .map(|used| &used.at)
}

/// One per use of a `clippy.toml` entry in each expansion that holds it, as clippy flags it: two expansions alike in place and chain count as often as the compile that holds them most often holds them.
fn disallowed_uses(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(compiles.iter().flat_map(|compiled| {
        let mut held: HashMap<(&Pos, &[Pos], &DefPath), usize> = HashMap::new();
        flagged(compiled).map(move |used| {
            let alike = held
                .entry((&used.at, used.expansion.as_slice(), &used.entry))
                .or_default();
            let nth = *alike;
            *alike += 1;
            let mut site = measure.site(&compiled.krate, &used.at);
            site.detail = Some(Detail::Disallowed {
                list: used.list,
                entry: used.entry.clone(),
            });
            let key = (used.at.clone(), used.expansion.clone(), used.entry.clone());
            ((key, nth), site)
        })
    }))
}

/// One per `unwrap`, `expect` and `panic!` the checkout wrote in shipping code.
fn panics(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(
        (compiles.iter().filter(|compiled| compiled.ships())).flat_map(|compiled| {
            (compiled.facts.panics.iter())
                .filter(|panic| panic.origin.by_checkout())
                .map(move |panic| {
                    let mut site = measure.site(&compiled.krate, &panic.at);
                    site.detail = Some(Detail::Panic { kind: panic.kind });
                    (panic.at.clone(), site)
                })
        }),
    )
}

/// The public items of the libraries no other crate names, or, when `outside_only` is false, nothing names.
fn unused(measure: Measure, compiles: &[Compiled], outside_only: bool) -> Vec<Sited> {
    let mut public: BTreeMap<&ItemRef, &CrateName> = BTreeMap::new();
    for compiled in compiles.iter().filter(|compiled| compiled.is_lib()) {
        for item in &compiled.facts.public {
            public.insert(item, &compiled.krate);
        }
    }
    let mut used: HashSet<&ItemRef> = HashSet::new();
    for compiled in compiles {
        let named = (compiled.facts.references.iter())
            .flat_map(|reference| std::iter::once(&reference.to).chain(&reference.trait_item))
            .chain(&compiled.facts.implemented);
        for item in named {
            if let Some(owner) = public.get(item)
                && (!outside_only || **owner != compiled.krate)
            {
                used.insert(item);
            }
        }
    }
    (public.into_iter())
        .filter(|(item, _)| !used.contains(item))
        .filter_map(|(item, owner)| Some(measure.site(owner, item.at()?)))
        .collect()
}

/// The public fields and inherent methods of the libraries, each with the crate that defines it and what it is.
pub(super) fn parts_of(compiles: &[Compiled]) -> BTreeMap<&ItemRef, (&CrateName, PartKind)> {
    let mut parts = BTreeMap::new();
    for compiled in compiles.iter().filter(|compiled| compiled.is_lib()) {
        for part in &compiled.facts.parts {
            parts.insert(&part.item, (&compiled.krate, part.kind));
        }
    }
    parts
}

/// One per public field, and public method that only returns a field, of a library that a shipping compile of another crate reads or calls, with the crates that do.
fn parts_read_outside(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    let parts = parts_of(compiles);
    let mut readers: BTreeMap<&ItemRef, BTreeSet<CrateName>> = BTreeMap::new();
    for compiled in compiles.iter().filter(|compiled| compiled.ships()) {
        let fields = (compiled.facts.field_reads.iter()).map(|item| (item, PartKind::Field));
        let calls =
            (compiled.facts.references.iter()).map(|reference| (&reference.to, PartKind::Getter));
        for (item, how) in fields.chain(calls) {
            if let Some((owner, kind)) = parts.get(item)
                && *kind == how
                && **owner != compiled.krate
            {
                readers
                    .entry(item)
                    .or_default()
                    .insert(compiled.krate.clone());
            }
        }
    }
    (readers.into_iter())
        .filter_map(|(item, readers)| {
            let (owner, _) = parts.get(item)?;
            let mut site = measure.site(owner, item.at()?);
            site.detail = Some(Detail::Read {
                item: item.clone(),
                readers: Readers(readers),
            });
            Some(site)
        })
        .collect()
}

/// One per use the checkout wrote, in a shipping compile, of an id another crate's library keys its own tables by, with the id.
fn ids_read_outside(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    let ids: BTreeSet<&ItemRef> = (compiles.iter().filter(|compiled| compiled.is_lib()))
        .flat_map(|compiled| &compiled.facts.ids)
        .collect();
    once(
        (compiles.iter().filter(|compiled| compiled.ships())).flat_map(|compiled| {
            (compiled.facts.id_uses.iter())
                .filter(|used| used.origin.by_checkout() && ids.contains(&used.id))
                .map(|used| {
                    let mut site = measure.site(&compiled.krate, &used.at);
                    site.detail = Some(Detail::Item {
                        item: used.id.clone(),
                    });
                    ((used.at.clone(), used.id.clone()), site)
                })
        }),
    )
}

/// The fewest methods a trait has for its impls to count in `foreign-visitor-impls`: with fewer, a trait is no walk with a method per shape, and an impl's constant answers say nothing about the cases.
const VISITOR_METHODS: u32 = 3;

/// One per impl the checkout wrote, in a shipping compile, of another crate's trait of at least [`VISITOR_METHODS`] methods, in which more than half restate a case. A translating fold builds most of its results from its arguments, so an impl that ignores them in most methods asks one question and restates the owner's cases to answer it.
fn foreign_visitor_impls(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(
        (compiles.iter().filter(|compiled| compiled.ships())).flat_map(|compiled| {
            (compiled.facts.foreign_impls.iter())
                .filter(|found| found.origin.by_checkout())
                .filter(|found| {
                    found.methods >= VISITOR_METHODS && found.restating * 2 > found.methods
                })
                .map(|found| {
                    let mut site = measure.held(&compiled.krate, &found.at, &found.within);
                    site.detail = Some(Detail::Item {
                        item: found.implements.clone(),
                    });
                    site.grows = Some(Grows {
                        kind: CodeKind::Cases,
                        spans: vec![found.span.clone()],
                    });
                    (found.at.clone(), site)
                })
        }),
    )
}

/// The enums the shipping compiles of the checkout define, each with the crate that defines it.
fn checkout_enums(compiles: &[Compiled]) -> BTreeMap<&ItemRef, (&CrateName, &Enum)> {
    (compiles.iter().filter(|compiled| compiled.ships()))
        .flat_map(|compiled| {
            (compiled.facts.enums.iter()).map(|found| (&found.item, (&compiled.krate, found)))
        })
        .collect()
}

/// One site that names a variant of another crate's enum, as [`matches_outside`] finds it.
pub(super) struct Outside<'c> {
    /// The site, with its place and the item that holds it.
    pub(super) site: &'c EnumSite,
    /// The enum whose variant it names.
    pub(super) item: &'c ItemRef,
    /// The crate that wrote it.
    pub(super) krate: &'c CrateName,
}

/// Each site the checkout wrote, in a compile that `taken` keeps, that names a variant of a shipping checkout enum that another crate defines, once per enum it names.
pub(super) fn matches_outside(
    compiles: &[Compiled],
    taken: impl Fn(&Compiled) -> bool,
    kept: impl Fn(&EnumSite) -> bool,
) -> Vec<Outside<'_>> {
    let enums = checkout_enums(compiles);
    let mut found = Vec::new();
    for compiled in compiles.iter().filter(|compiled| taken(compiled)) {
        for site in (compiled.facts.enum_sites.iter())
            .filter(|named| named.origin.by_checkout() && kept(named))
        {
            for item in &site.enums {
                if (enums.get(item)).is_some_and(|(owner, _)| **owner != compiled.krate) {
                    found.push(Outside {
                        site,
                        item,
                        krate: &compiled.krate,
                    });
                }
            }
        }
    }
    found
}

/// One per site the checkout wrote and enum, where the site names a variant of a shipping checkout enum that another crate defines, and is not a whole match.
fn enum_matches(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    outside_sites(measure, compiles, |named| !named.whole)
}

/// One per whole match the checkout wrote, with its enum, where the match is over a shipping checkout enum that another crate defines.
fn whole_enum_matches(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    outside_sites(measure, compiles, |named| named.whole)
}

/// One per site `kept` keeps and enum, as [`matches_outside`] finds them in every compile, each kept once by its place and enum.
fn outside_sites(
    measure: Measure,
    compiles: &[Compiled],
    kept: impl Fn(&EnumSite) -> bool,
) -> Vec<Sited> {
    once(
        (matches_outside(compiles, |_| true, kept).into_iter()).map(|outside| {
            let at = &outside.site.at;
            let mut site = measure.held(outside.krate, at, &outside.site.within);
            site.detail = Some(Detail::Item {
                item: outside.item.clone(),
            });
            ((at.clone(), outside.item.clone()), site)
        }),
    )
}

/// One per shipping checkout enum the checkout wrote that has a twin: another checkout enum that shares at least 3 variant names with it, and at least half of the smaller enum's. Each counts in its own crate, named by its first twin. An enum is known by its name's place, since two crates of one package that compile one file name the same enum twice.
fn twin_enums(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    let enums: Vec<_> = (checkout_enums(compiles).into_values())
        .filter(|(_, found)| found.origin.by_checkout())
        .collect();
    once((enums.iter()).filter_map(|(krate, found)| {
        let at = found.item.at()?;
        let (_, other) =
            (enums.iter()).find(|(_, other)| other.item.at() != Some(at) && twins(found, other))?;
        let mut site = measure.site(krate, at);
        site.detail = Some(Detail::Item {
            item: other.item.clone(),
        });
        site.grows = Some(Grows {
            kind: CodeKind::SecondStatements,
            spans: vec![found.span.clone()],
        });
        Some((at.clone(), site))
    }))
}

/// One per public type of a library whose name another public type of the checkout has, with that other type.
fn same_name_types(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    let mut by_name: BTreeMap<&Name, Vec<(&CrateName, &PublicType)>> = BTreeMap::new();
    for compiled in compiles.iter().filter(|compiled| compiled.is_lib()) {
        for found in &compiled.facts.public_types {
            let named = by_name.entry(&found.name).or_default();
            if !named.iter().any(|(_, held)| held.item == found.item) {
                named.push((&compiled.krate, found));
            }
        }
    }
    once((by_name.values()).flat_map(|types| {
        (types.iter()).filter_map(|(krate, found)| {
            let at = found.item.at()?;
            let (_, other) = types.iter().find(|(_, other)| other.item != found.item)?;
            let mut site = measure.site(krate, at);
            site.detail = Some(Detail::Item {
                item: other.item.clone(),
            });
            site.grows = Some(Grows {
                kind: CodeKind::SecondStatements,
                spans: vec![found.span.clone()],
            });
            Some((at.clone(), site))
        })
    }))
}

/// Whether two enums share at least 3 variant names, and at least half of the smaller enum's.
fn twins(one: &Enum, other: &Enum) -> bool {
    let shared = (one.variants.iter())
        .filter(|name| other.variants.contains(name))
        .count();
    shared >= 3 && shared * 2 >= one.variants.len().min(other.variants.len())
}

/// One per impl the source holds of a trait that the impl's own crate defines and that takes one of `traits`' markers among its supertraits.
fn own_impls(measure: Measure, compiles: &[Compiled], traits: &Traits) -> Vec<Sited> {
    once(compiles.iter().flat_map(|compiled| {
        (compiled.facts.trait_impls.iter())
            .filter(|found| found.origin.hand_written())
            .filter(|found| (found.under.iter()).any(|path| traits.markers.contains(path)))
            .map(|found| (found.at.clone(), measure.site(&compiled.krate, &found.at)))
    }))
}

/// One per impl of a trait that one of `traits`' forbidden impls names, in a crate it names.
fn forbidden_impls(measure: Measure, compiles: &[Compiled], traits: &Traits) -> Vec<Sited> {
    once(compiles.iter().flat_map(|compiled| {
        (compiled.facts.trait_impls.iter())
            .filter(|found| {
                (found.named.as_ref()).is_some_and(|named| traits.forbids(named, &compiled.krate))
            })
            .map(|found| {
                let mut site = measure.site(&compiled.krate, &found.at);
                site.detail = Some(Detail::Item {
                    item: found.implements.clone(),
                });
                (found.at.clone(), site)
            })
    }))
}

/// The traits the settings list: the markers `own-impls` reads, and the traits `forbidden-impls` refuses in named crates.
#[derive(Debug, Clone, Default)]
pub(crate) struct Traits {
    pub(crate) markers: Vec<DefPath>,
    pub(crate) forbidden: Vec<Forbidden>,
}

/// A trait whose impls `forbidden-impls` counts in the named crates.
#[derive(Debug, Clone)]
pub(crate) struct Forbidden {
    pub(crate) path: DefPath,
    pub(crate) crates: Vec<CrateName>,
}

impl Traits {
    /// Every listed trait path, each once.
    pub(super) fn paths(&self) -> BTreeSet<&DefPath> {
        (self.markers.iter())
            .chain(self.forbidden.iter().map(|forbidden| &forbidden.path))
            .collect()
    }

    /// Whether a forbidden impl refuses impls of the trait the listed path `named` names in `krate`.
    fn forbids(&self, named: &DefPath, krate: &CrateName) -> bool {
        (self.forbidden.iter())
            .any(|forbidden| forbidden.path == *named && forbidden.crates.contains(krate))
    }
}

/// One per literal the checkout wrote that copies another value's fields.
fn field_copies(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(compiles.iter().flat_map(|compiled| {
        (compiled.facts.field_copies.iter())
            .filter(|copy| copy.origin.by_checkout())
            .map(|copy| {
                let mut site = measure.site(&compiled.krate, &copy.at);
                site.detail = Some(Detail::Twin {
                    from: copy.from.clone(),
                    to: copy.to.clone(),
                });
                site.grows = Some(Grows {
                    kind: CodeKind::SecondStatements,
                    spans: vec![copy.span.clone()],
                });
                (copy.at.clone(), site)
            })
    }))
}

/// One per catch-all arm of a match the checkout wrote that names a variant of a shipping checkout enum.
fn catch_all_arms(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    let enums = checkout_enums(compiles);
    once(compiles.iter().flat_map(|compiled| {
        (compiled.facts.enum_sites.iter())
            .filter(|named| {
                named.origin.by_checkout()
                    && named.enums.iter().any(|item| enums.contains_key(item))
            })
            .flat_map(move |named| {
                (named.catch_alls.iter())
                    .map(move |arm| (arm.clone(), measure.site(&compiled.krate, arm)))
            })
    }))
}

/// One per position of a library's public item whose type holds raw text or bytes: two parameters alike in form count as often as the compile that holds them most often holds them.
fn raw_text(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(
        (compiles.iter().filter(|compiled| compiled.is_lib())).flat_map(|compiled| {
            let mut held: HashMap<(&ItemRef, RawPosition, RawForm), usize> = HashMap::new();
            (compiled.facts.raw_types.iter()).filter_map(move |raw| {
                let mut site = measure.site(&compiled.krate, raw.item.at()?);
                site.detail = Some(Detail::Raw {
                    position: raw.position,
                    form: raw.form,
                });
                let alike = held.entry((&raw.item, raw.position, raw.form)).or_default();
                let nth = *alike;
                *alike += 1;
                Some(((raw.item.clone(), raw.position, raw.form, nth), site))
            })
        }),
    )
}

/// One per item of global state the checkout wrote.
fn global_state(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(compiles.iter().flat_map(|compiled| {
        (compiled.facts.globals.iter())
            .filter(|global| global.origin.by_checkout())
            .map(|global| (global.at.clone(), measure.site(&compiled.krate, &global.at)))
    }))
}

/// Each shipping error type of a crate beyond its first.
fn error_types(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    let mut per: BTreeMap<&CrateName, BTreeSet<&ItemRef>> = BTreeMap::new();
    for compiled in compiles.iter().filter(|compiled| compiled.ships()) {
        let types = (compiled.facts.error_impls.iter()).map(|found| &found.for_type);
        per.entry(&compiled.krate).or_default().extend(types);
    }
    (per.into_iter())
        .flat_map(|(krate, types)| {
            (types.into_iter().skip(1))
                .filter_map(move |item| Some(measure.site(krate, item.at()?)))
        })
        .collect()
}

/// One per impl of `std::error::Error`, and of `Display` for an error type, that the source of a shipping compile holds outside any macro's output, with its type.
fn hand_written_errors(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    once(
        (compiles.iter().filter(|compiled| compiled.ships())).flat_map(|compiled| {
            (compiled.facts.error_impls.iter())
                .filter(|found| found.origin.hand_written())
                .map(|found| {
                    let mut site = measure.site(&compiled.krate, &found.at);
                    site.detail = Some(Detail::Item {
                        item: found.for_type.clone(),
                    });
                    (found.at.clone(), site)
                })
        }),
    )
}

/// One per item the checkout wrote that `cfg` left out of every compile of its crate that read its file, itself or with an item it sits in.
fn cfg_dead(measure: Measure, compiles: &[Compiled]) -> Vec<Sited> {
    let left_out = |compiled: &Compiled, out: &Stripped| {
        (compiled.facts.stripped.iter())
            .any(|other| other.at == out.at || out.scopes.contains(&other.at))
    };
    once(compiles.iter().flat_map(|compiled| {
        (compiled.facts.stripped.iter())
            .filter(|out| out.origin.by_checkout())
            .filter(|out| {
                (compiles.iter())
                    .filter(|other| other.krate == compiled.krate)
                    .filter(|other| other.facts.files.contains(&out.at.file))
                    .all(|other| left_out(other, out))
            })
            .map(|out| (out.at.clone(), measure.site(&compiled.krate, &out.at)))
    }))
}

/// One per re-export that a library gives and the checkout wrote, that `counts` keeps, given the library's crate.
fn reexports(
    measure: Measure,
    compiles: &[Compiled],
    counts: impl Fn(&Reexport, &CrateName) -> bool,
) -> Vec<Sited> {
    let counts = &counts;
    once(
        (compiles.iter().filter(|compiled| compiled.is_lib())).flat_map(|compiled| {
            (compiled.facts.reexports.iter())
                .filter(|reexport| reexport.origin.by_checkout())
                .filter(|reexport| counts(reexport, &compiled.krate))
                .map(|reexport| {
                    let mut site = measure.site(&compiled.krate, &reexport.at);
                    site.detail = (reexport.item.clone()).map(|item| Detail::Item { item });
                    (reexport.at.clone(), site)
                })
        }),
    )
}
