//! The compiler's internal crates, which no other module names, and each place where the releases of `trier_facts::releases` differ, with one arm per release. `build.rs` sets the cfg `release` to the toolchain's release.

pub(crate) extern crate rustc_ast as ast;
#[cfg(release = "1.101")]
extern crate rustc_attr_ir as attr_ir;
pub(crate) extern crate rustc_driver as driver;
pub(crate) extern crate rustc_hir as hir;
pub(crate) extern crate rustc_interface as interface;
pub(crate) extern crate rustc_middle as middle;
pub(crate) extern crate rustc_session as session;
pub(crate) extern crate rustc_span as span;
pub(crate) extern crate rustc_type_ir as type_ir;

use hir::def_id::{DefId, LocalDefId};
use hir::{HirId, Item, ItemKind, PathSegment, UseKind, UsePath};
use middle::ty::{Clause, TyCtxt};
use span::Span;
use trier_facts::LintName;
use type_ir::Unnormalized;

use crate::facts::Token;

/// The pattern of a constant's `DefKind`, which has fields in 1.98 and 1.99.
#[cfg(any(release = "1.98", release = "1.99"))]
macro_rules! def_const {
    () => {
        $crate::compat::hir::def::DefKind::Const { .. }
    };
}

/// The pattern of a constant's `DefKind`.
#[cfg(any(release = "1.100", release = "1.101"))]
macro_rules! def_const {
    () => {
        $crate::compat::hir::def::DefKind::Const
    };
}

/// The pattern of an associated constant's `DefKind`, which has fields in 1.98 and 1.99.
#[cfg(any(release = "1.98", release = "1.99"))]
macro_rules! def_assoc_const {
    () => {
        $crate::compat::hir::def::DefKind::AssocConst { .. }
    };
}

/// The pattern of an associated constant's `DefKind`.
#[cfg(any(release = "1.100", release = "1.101"))]
macro_rules! def_assoc_const {
    () => {
        $crate::compat::hir::def::DefKind::AssocConst
    };
}

pub(crate) use {def_assoc_const, def_const};

/// Prints each path in what it wraps as its last name.
pub(crate) use middle::ty::print::with_forced_trimmed_paths;

/// Runs the compiler on its arguments with the driver's callbacks.
#[cfg(any(release = "1.98", release = "1.99", release = "1.100"))]
pub(crate) use driver::run_compiler;

/// Runs the compiler on its arguments with the driver's callbacks; 1.101 renames it.
#[cfg(release = "1.101")]
pub(crate) use driver::compiler_entrypoint as run_compiler;

/// The bounds and `where` clauses of the item `def_id`'s own generics; 1.98 calls them predicates.
#[cfg(release = "1.98")]
pub(crate) fn clauses(tcx: TyCtxt<'_>, def_id: DefId) -> Vec<Clause<'_>> {
    let instantiated = tcx.predicates_of(def_id).instantiate_identity(tcx);
    (instantiated.predicates.into_iter())
        .map(Unnormalized::skip_normalization)
        .collect()
}

/// The bounds and `where` clauses of the item `def_id`'s own generics.
#[cfg(any(release = "1.99", release = "1.100", release = "1.101"))]
pub(crate) fn clauses(tcx: TyCtxt<'_>, def_id: DefId) -> Vec<Clause<'_>> {
    let instantiated = tcx.clauses_of(def_id).instantiate_identity(tcx);
    (instantiated.clauses.into_iter())
        .map(Unnormalized::skip_normalization)
        .collect()
}

/// One name or glob that a `use` item brings in: its own item, its site, and its path.
pub(crate) struct UseLeaf<'hir> {
    pub(crate) def_id: LocalDefId,
    /// The item's span for a `use` of one name or glob, the leaf's path for a leaf of a list.
    pub(crate) span: Span,
    pub(crate) path: &'hir UsePath<'hir>,
}

/// Each name or glob that the crate's `use` items bring in. In 1.98 and 1.99 each leaf of a list is an item of its own, whose path holds the list's prefix and whose span starts where its path does.
#[cfg(any(release = "1.98", release = "1.99"))]
pub(crate) fn use_leaves(tcx: TyCtxt<'_>) -> Vec<UseLeaf<'_>> {
    (tcx.hir_free_items())
        .filter_map(|id| {
            let item = tcx.hir_item(id);
            let ItemKind::Use(path, UseKind::Single(_) | UseKind::Glob) = item.kind else {
                return None;
            };
            let span = if item.span.lo() == path.span.lo() {
                path.span
            } else {
                item.span
            };
            Some(UseLeaf {
                def_id: id.owner_id.def_id,
                span,
                path,
            })
        })
        .collect()
}

/// Each name or glob that the crate's `use` items bring in, through the trees of each list.
#[cfg(any(release = "1.100", release = "1.101"))]
pub(crate) fn use_leaves(tcx: TyCtxt<'_>) -> Vec<UseLeaf<'_>> {
    fn leaves<'hir>(
        tree: &'hir hir::UseTree<'hir>,
        def_id: LocalDefId,
        span: Span,
        found: &mut Vec<UseLeaf<'hir>>,
    ) {
        match tree.kind {
            UseKind::Nested { items } => {
                for (inner, _, inner_id) in items {
                    leaves(inner, *inner_id, inner.prefix.span, found);
                }
            }
            UseKind::Single(_) | UseKind::Glob => found.push(UseLeaf {
                def_id,
                span,
                path: tree.prefix,
            }),
        }
    }
    let mut found = Vec::new();
    for id in tcx.hir_free_items() {
        let item = tcx.hir_item(id);
        if let ItemKind::Use(tree) = &item.kind {
            leaves(tree, id.owner_id.def_id, item.span, &mut found);
        }
    }
    found
}

/// The segments of each list's prefix in the `use` item `item`, which the walk of its paths does not name. In 1.98 and 1.99 a list's leaves are items of their own, whose paths hold the prefix, so there are none.
#[cfg(any(release = "1.98", release = "1.99"))]
pub(crate) fn list_prefixes<'hir>(_item: &'hir Item<'hir>) -> Vec<&'hir PathSegment<'hir>> {
    Vec::new()
}

/// The segments of each list's prefix in the `use` item `item`, which the walk of its paths does not name: a list's prefix resolves to nothing as a whole.
#[cfg(any(release = "1.100", release = "1.101"))]
pub(crate) fn list_prefixes<'hir>(item: &'hir Item<'hir>) -> Vec<&'hir PathSegment<'hir>> {
    fn prefixes<'hir>(tree: &'hir hir::UseTree<'hir>, found: &mut Vec<&'hir PathSegment<'hir>>) {
        if let UseKind::Nested { items } = tree.kind {
            found.extend(tree.prefix.segments);
            for (inner, ..) in items {
                prefixes(inner, found);
            }
        }
    }
    let mut found = Vec::new();
    if let ItemKind::Use(tree) = &item.kind {
        prefixes(tree, &mut found);
    }
    found
}

/// An `allow` or `expect` attribute: its span, the tokens it is written with, and each lint it names. A word that is no lint's name names nothing rustc switches off.
pub(crate) struct SwitchOffAttr {
    pub(crate) span: Span,
    pub(crate) written: Vec<Token>,
    pub(crate) lints: Vec<LintName>,
}

/// The `allow` and `expect` attributes on `id`. Their tokens are the attribute's name and each segment of each lint's path.
#[cfg(any(release = "1.98", release = "1.99", release = "1.100"))]
pub(crate) fn switch_offs(tcx: TyCtxt<'_>, id: HirId) -> Vec<SwitchOffAttr> {
    use ast::attr::AttributeExt as _;
    use span::sym;
    (tcx.hir_attrs(id).iter())
        .filter_map(|attr| {
            let name = [sym::expect, sym::allow]
                .into_iter()
                .find(|name| attr.has_name(*name))?;
            let (Some(listed), Some(path)) = (attr.meta_item_list(), attr.path_span()) else {
                return None;
            };
            let words: Vec<_> = (listed.iter())
                .filter_map(|inner| inner.meta_item())
                .filter(|item| item.is_word())
                .collect();
            let written = std::iter::once(Token {
                at: path,
                text: name,
            })
            .chain(
                (words.iter().flat_map(|item| &item.path.segments)).map(|segment| Token {
                    at: segment.ident.span,
                    text: segment.ident.name,
                }),
            )
            .collect();
            let lints = (words.iter())
                .filter_map(|item| {
                    let segments: Vec<String> = (item.path.segments.iter())
                        .map(|segment| segment.ident.name.to_string())
                        .collect();
                    segments.join("::").parse().ok()
                })
                .collect();
            Some(SwitchOffAttr {
                span: attr.span(),
                written,
                lints,
            })
        })
        .collect()
}

/// The `allow` and `expect` attributes on `id`. 1.101 parses each into lint checks that keep no span of the attribute's name, so the tokens are each lint's path.
#[cfg(release = "1.101")]
pub(crate) fn switch_offs(tcx: TyCtxt<'_>, id: HirId) -> Vec<SwitchOffAttr> {
    use attr_ir::lint::LintCheckKind;
    use attr_ir::{Attribute, AttributeKind};
    use span::Symbol;
    let mut found: Vec<SwitchOffAttr> = Vec::new();
    let mut last_attr = None;
    for attr in tcx.hir_attrs(id) {
        let Attribute::Parsed(AttributeKind::LintCheck(checks)) = attr else {
            continue;
        };
        for check in checks {
            if !matches!(check.kind, LintCheckKind::Allow | LintCheckKind::Expect) {
                continue;
            }
            let written = check.lint_name.to_string();
            let token = Token {
                at: check.lint_span,
                text: Symbol::intern(&written),
            };
            let lint = written.parse().ok();
            match found.last_mut() {
                Some(last) if last_attr == Some(check.attr_id.attr_id) => {
                    last.written.push(token);
                    last.lints.extend(lint);
                }
                _ => found.push(SwitchOffAttr {
                    span: check.attr_span,
                    written: vec![token],
                    lints: lint.into_iter().collect(),
                }),
            }
            last_attr = Some(check.attr_id.attr_id);
        }
    }
    found
}
