use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use trier_facts::{DefPath, DisallowedList, PanicKind};

use crate::Fault;
use crate::compat::hir::def::{DefKind, Res};
use crate::compat::hir::def_id::{CrateNum, DefId, LOCAL_CRATE};
use crate::compat::middle::ty::TyCtxt;
use crate::compat::middle::ty::fast_reject::SimplifiedType;
use crate::compat::span::Symbol;
use crate::compat::type_ir::elaborate::supertrait_def_ids;

/// A `clippy.toml`'s lists, as far as the driver reads it.
#[derive(serde::Deserialize, Default)]
struct Clippy {
    #[serde(default, rename = "disallowed-methods")]
    methods: Vec<Entry>,
    #[serde(default, rename = "disallowed-types")]
    types: Vec<Entry>,
    #[serde(default, rename = "disallowed-macros")]
    macros: Vec<Entry>,
}

/// One entry of a `disallowed-*` list: a path, alone or with its reason.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Entry {
    Path(String),
    Full { path: String },
}

impl Entry {
    fn path(&self) -> &str {
        match self {
            Entry::Path(path) | Entry::Full { path } => path,
        }
    }
}

/// A standard macro whose `match` is an enum site of its caller's.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SiteMacro {
    /// `matches!`, whose patterns name the variants.
    Matches,
    /// `assert_eq!` or `assert_ne!`, whose operands name the variants.
    Assert,
}

/// The entries of the `clippy.toml` lists and the panicking items compiled in, each resolved to the compiler's items.
pub(crate) struct Lists {
    /// Each item a `clippy.toml` entry names, with the entry's list and path.
    disallowed: HashMap<DefId, Vec<(DisallowedList, DefPath)>>,
    /// `Option`'s and `Result`'s `unwrap` and `expect`.
    unwraps: HashMap<DefId, PanicKind>,
    /// The `panic!` macros of `core` and `std`.
    panics: HashSet<DefId>,
    /// `matches!`, `assert_eq!` and `assert_ne!`, by the macro each is.
    site_macros: HashMap<DefId, SiteMacro>,
    /// Each trait a listed trait path names, with the path.
    traits: HashMap<DefId, DefPath>,
}

/// `Option`'s and `Result`'s panicking accessors.
const UNWRAPS: [(&str, PanicKind); 4] = [
    ("core::option::Option::unwrap", PanicKind::Unwrap),
    ("core::option::Option::expect", PanicKind::Expect),
    ("core::result::Result::unwrap", PanicKind::Unwrap),
    ("core::result::Result::expect", PanicKind::Expect),
];

/// The `panic!` macros, by path.
const PANICS: [&str; 2] = ["core::panic", "std::panic"];

/// The site macros, by path; `std` re-exports `core`'s.
const SITE_MACROS: [(&str, SiteMacro); 3] = [
    ("core::matches", SiteMacro::Matches),
    ("core::assert_eq", SiteMacro::Assert),
    ("core::assert_ne", SiteMacro::Assert),
];

/// The macros `path` names.
fn macros(tcx: TyCtxt<'_>, path: &str) -> Vec<DefId> {
    (resolve(tcx, path).into_iter())
        .filter(|id| matches!(tcx.def_kind(*id), DefKind::Macro(_)))
        .collect()
}

impl Lists {
    /// The lists of the `clippy.toml` at `clippy`, none when there is none, the traits the listed paths `traits` name, one per line, and the items compiled in.
    ///
    /// # Errors
    /// The `clippy.toml` does not read as its lists.
    pub(crate) fn read(
        tcx: TyCtxt<'_>,
        clippy: Option<&Path>,
        traits: &str,
    ) -> Result<Lists, Fault> {
        let clippy = match clippy {
            None => Clippy::default(),
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|error| Fault(format!("{}: {}", path.display(), error.kind())))?;
                toml::from_str(&text)
                    .map_err(|error| Fault(format!("{}: {error}", path.display())))?
            }
        };
        let mut disallowed: HashMap<DefId, Vec<(DisallowedList, DefPath)>> = HashMap::new();
        let lists = [
            (DisallowedList::Methods, &clippy.methods),
            (DisallowedList::Types, &clippy.types),
            (DisallowedList::Macros, &clippy.macros),
        ];
        for (list, entries) in lists {
            for entry in entries {
                for def_id in resolve(tcx, entry.path()) {
                    disallowed
                        .entry(def_id)
                        .or_default()
                        .push((list, DefPath::from(entry.path())));
                }
            }
        }
        Ok(Lists {
            disallowed,
            unwraps: UNWRAPS
                .iter()
                .flat_map(|(path, kind)| resolve(tcx, path).into_iter().map(|id| (id, *kind)))
                .collect(),
            panics: PANICS.iter().flat_map(|path| macros(tcx, path)).collect(),
            site_macros: (SITE_MACROS.iter())
                .flat_map(|(path, site)| macros(tcx, path).into_iter().map(|id| (id, *site)))
                .collect(),
            traits: (traits.lines())
                .flat_map(|path| {
                    (resolve(tcx, path).into_iter())
                        .filter(|id| tcx.def_kind(*id) == DefKind::Trait)
                        .map(move |id| (id, DefPath::from(path)))
                })
                .collect(),
        })
    }

    /// The listed trait paths that name a trait, each once.
    pub(crate) fn traits_seen(&self) -> Vec<DefPath> {
        let seen: BTreeSet<&DefPath> = self.traits.values().collect();
        seen.into_iter().cloned().collect()
    }

    /// The listed path that names the trait `def_id`, if one does.
    pub(crate) fn listed(&self, def_id: DefId) -> Option<&DefPath> {
        self.traits.get(&def_id)
    }

    /// The listed paths that name the supertraits of the trait `def_id`, directly or through others.
    pub(crate) fn listed_under(&self, tcx: TyCtxt<'_>, def_id: DefId) -> Vec<DefPath> {
        supertrait_def_ids(tcx, def_id)
            .filter(|id| *id != def_id)
            .filter_map(|id| self.traits.get(&id).cloned())
            .collect()
    }

    /// The site macro the macro `def_id` is, none for any other macro.
    pub(crate) fn site_macro(&self, def_id: DefId) -> Option<SiteMacro> {
        self.site_macros.get(&def_id).copied()
    }

    /// The `clippy.toml` entries that name `def_id`, by list and path.
    pub(crate) fn disallowed(&self, def_id: DefId) -> &[(DisallowedList, DefPath)] {
        self.disallowed.get(&def_id).map_or(&[], Vec::as_slice)
    }

    /// How a call of `def_id` panics, when it is `unwrap` or `expect`.
    pub(crate) fn unwrap(&self, def_id: DefId) -> Option<PanicKind> {
        self.unwraps.get(&def_id).copied()
    }

    /// Whether the macro `def_id` is `panic!`.
    pub(crate) fn is_panic(&self, def_id: DefId) -> bool {
        self.panics.contains(&def_id)
    }
}

/// The items `path` names, resolved as clippy resolves a `clippy.toml` path: from a crate or a primitive type, through each module's children with their re-exports, a type's inherent items and variants, and a trait's items.
fn resolve(tcx: TyCtxt<'_>, path: &str) -> Vec<DefId> {
    let mut segments = path.split("::");
    let Some(first) = segments.next() else {
        return Vec::new();
    };
    let first_symbol = Symbol::intern(first);
    let mut at: Vec<DefId> = std::iter::once(LOCAL_CRATE)
        .chain(tcx.crates(()).iter().copied())
        .filter(|krate| tcx.crate_name(*krate) == first_symbol)
        .map(CrateNum::as_def_id)
        .collect();
    if first == "str" {
        let name = segments.next().map(Symbol::intern);
        at = (tcx.incoherent_impls(SimplifiedType::Str).iter())
            .flat_map(|imp| {
                tcx.associated_items(*imp)
                    .filter_by_name_unhygienic(name.unwrap_or(first_symbol))
                    .map(|item| item.def_id)
            })
            .collect();
    }
    for segment in segments {
        let name = Symbol::intern(segment);
        at = at
            .into_iter()
            .flat_map(|def_id| children(tcx, def_id, name))
            .collect();
    }
    at
}

/// The items named `name` inside `def_id`.
fn children(tcx: TyCtxt<'_>, def_id: DefId, name: Symbol) -> Vec<DefId> {
    match tcx.def_kind(def_id) {
        DefKind::Mod => {
            let listed = match def_id.as_local() {
                Some(local) => tcx.module_children_local(local),
                None => tcx.module_children(def_id),
            };
            (listed.iter())
                .filter(|child| child.ident.name == name)
                .filter_map(|child| match child.res {
                    Res::Def(_, found) => Some(found),
                    _ => None,
                })
                .collect()
        }
        DefKind::Struct | DefKind::Enum | DefKind::Union | DefKind::ForeignTy => {
            let mut found: Vec<DefId> = (tcx.inherent_impls(def_id).iter())
                .flat_map(|imp| {
                    tcx.associated_items(*imp)
                        .filter_by_name_unhygienic(name)
                        .map(|item| item.def_id)
                })
                .collect();
            if tcx.def_kind(def_id) == DefKind::Enum {
                found.extend(
                    (tcx.adt_def(def_id).variants().iter())
                        .filter(|variant| variant.name == name)
                        .map(|variant| variant.def_id),
                );
            }
            found
        }
        DefKind::Trait => tcx
            .associated_items(def_id)
            .filter_by_name_unhygienic(name)
            .map(|item| item.def_id)
            .collect(),
        _ => Vec::new(),
    }
}
