//! The compiler's internal crates, which no other module names, and each place where the releases of `trier_facts::releases` differ, with one arm per release. `build.rs` sets the cfg `release` to the toolchain's release.

pub(crate) extern crate rustc_ast as ast;
pub(crate) extern crate rustc_driver as driver;
pub(crate) extern crate rustc_hir as hir;
pub(crate) extern crate rustc_interface as interface;
pub(crate) extern crate rustc_middle as middle;
pub(crate) extern crate rustc_session as session;
pub(crate) extern crate rustc_span as span;
pub(crate) extern crate rustc_type_ir as type_ir;

use hir::def_id::{DefId, LocalDefId};
use hir::{Item, ItemKind, PathSegment, UseKind, UsePath};
use middle::ty::{Clause, Ty, TyCtxt, TyKind, TypeFoldable, TypingEnv};
use span::Span;
use type_ir::Unnormalized;

/// The pattern of a constant's `DefKind`, which has fields in 1.98 and 1.99.
#[cfg(any(release = "1.98", release = "1.99"))]
macro_rules! def_const {
    () => {
        $crate::compat::hir::def::DefKind::Const { .. }
    };
}

/// The pattern of a constant's `DefKind`.
#[cfg(any(release = "1.100", release = "1.101", release = "1.102"))]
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
#[cfg(any(release = "1.100", release = "1.101", release = "1.102"))]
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
#[cfg(any(release = "1.101", release = "1.102"))]
pub(crate) use driver::compiler_entrypoint as run_compiler;

/// How the compiler prints its errors before it has read its arguments.
#[cfg(any(
    release = "1.98",
    release = "1.99",
    release = "1.100",
    release = "1.101"
))]
pub(crate) use session::config::ErrorOutputType;

/// How the compiler prints its errors before it has read its arguments.
#[cfg(release = "1.102")]
pub(crate) use session::output::ErrorOutputType;

/// What kind of type `ty` is, by value; before 1.102 the compiler gives it by reference.
#[cfg(any(
    release = "1.98",
    release = "1.99",
    release = "1.100",
    release = "1.101"
))]
pub(crate) fn kind(ty: Ty<'_>) -> TyKind<'_> {
    *ty.kind()
}

/// What kind of type `ty` is, by value.
#[cfg(release = "1.102")]
pub(crate) fn kind(ty: Ty<'_>) -> TyKind<'_> {
    ty.kind()
}

/// The environment in which code after analysis sees the types of `def_id`, opaque ones revealed, and `value`, which analysis gave, as that environment reads it.
#[cfg(any(
    release = "1.98",
    release = "1.99",
    release = "1.100",
    release = "1.101"
))]
pub(crate) fn post_analysis<'tcx, T: TypeFoldable<TyCtxt<'tcx>>>(
    tcx: TyCtxt<'tcx>,
    def_id: DefId,
    value: T,
) -> (TypingEnv<'tcx>, T) {
    (TypingEnv::post_analysis(tcx, def_id), value)
}

/// The environment in which code after analysis sees the types of `def_id`, opaque ones revealed, and `value`, which analysis gave, as that environment reads it. 1.102 marks an alias that analysis could not see through, which the environment has to look at again.
#[cfg(release = "1.102")]
pub(crate) fn post_analysis<'tcx, T: TypeFoldable<TyCtxt<'tcx>>>(
    tcx: TyCtxt<'tcx>,
    def_id: DefId,
    value: T,
) -> (TypingEnv<'tcx>, T) {
    let input = TypingEnv::post_analysis_invalidating_rigid_aliases(tcx, def_id, value);
    (input.typing_env, input.value.skip_normalization())
}

/// The bounds and `where` clauses of the item `def_id`'s own generics; 1.98 calls them predicates.
#[cfg(release = "1.98")]
pub(crate) fn clauses(tcx: TyCtxt<'_>, def_id: DefId) -> Vec<Clause<'_>> {
    let instantiated = tcx.predicates_of(def_id).instantiate_identity(tcx);
    (instantiated.predicates.into_iter())
        .map(Unnormalized::skip_normalization)
        .collect()
}

/// The bounds and `where` clauses of the item `def_id`'s own generics.
#[cfg(any(
    release = "1.99",
    release = "1.100",
    release = "1.101",
    release = "1.102"
))]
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
#[cfg(any(release = "1.100", release = "1.101", release = "1.102"))]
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
#[cfg(any(release = "1.100", release = "1.101", release = "1.102"))]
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
