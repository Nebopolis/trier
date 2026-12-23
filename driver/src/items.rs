use std::collections::HashSet;

use trier_facts::{Name, Part, PartKind, PublicType, RawForm, RawPosition, RawType, VariantTest};

use crate::compat::ast::LitKind;
use crate::compat::ast::attr::data_structures::CfgEntry;
use crate::compat::hir::def::Res;
use crate::compat::hir::def::{CtorOf, DefKind};
use crate::compat::hir::def_id::{DefId, LOCAL_CRATE, LocalDefId};
use crate::compat::hir::intravisit::{self, Visitor};
use crate::compat::hir::{
    Body, Expr, ExprKind, HirId, MatchSource, Mutability, Pat, PatExprKind, PatKind, PathSegment,
    QPath, UnOp,
};
use crate::compat::middle::middle::privacy::Level;
use crate::compat::middle::ty::{self, ClauseKind, Ty, TyCtxt, TypeckResults};
use crate::compat::span::{Ident, Symbol, kw, sym};
use crate::compat::{self, UseLeaf, def_assoc_const, def_const};
use crate::facts::{Builder, Site, Token};

/// Gathers the crate's enums and items nameable from outside, the raw forms of its public items, the checkout traits' items its impls implement, its impls of other crates' traits, the ids its tables and index impls are keyed by, its global state, its error impls, its re-exports, the items `cfg` left out and the files read.
pub(crate) fn gather(facts: &mut Builder<'_>) {
    let tcx = facts.tcx;
    let mut named = HashSet::new();
    error_impls(facts);
    for local in tcx.iter_local_def_id() {
        let def_id = local.to_def_id();
        let kind = tcx.def_kind(def_id);
        match kind {
            DefKind::Impl { of_trait: true } => {
                trait_impl(facts, local);
                index_key(facts, local);
                foreign_impl(facts, local);
                signature(tcx, def_id, kind, &[], &mut named);
                continue;
            }
            DefKind::Static { nested: false, .. } | def_const!() => global(facts, def_id, kind),
            DefKind::Field => table_keys(facts, def_id),
            _ => {}
        }
        if in_trait_impl(tcx, def_id) {
            implemented(facts, def_id);
            continue;
        }
        if matches!(kind, DefKind::Fn | DefKind::AssocFn) {
            function_shapes(facts, local);
        }
        let public = nameable(tcx, local);
        if !named_item(tcx, local, kind) || (!public && kind != DefKind::Enum) {
            continue;
        }
        let item = facts.item(def_id);
        if public {
            facts.built.public.push(item.clone());
            if let Some(part) = part_kind(tcx, local, kind) {
                (facts.built.parts).push(Part {
                    item: item.clone(),
                    kind: part,
                });
            }
            if matches!(
                kind,
                DefKind::Struct | DefKind::Enum | DefKind::Union | DefKind::Trait
            ) && let Some(span) = facts.item_lines(def_id)
            {
                (facts.built.public_types).push(PublicType {
                    item: item.clone(),
                    span,
                    name: Name::from(tcx.item_name(def_id).as_str()),
                });
            }
            if kind == DefKind::Struct {
                wrapper(facts, local);
            }
            let types = signature_types(tcx, def_id, kind);
            raw_types(facts, def_id, &types);
            signature(tcx, def_id, kind, &types, &mut named);
            if kind == DefKind::TyAlias {
                alias(facts, def_id);
            }
        }
        if kind == DefKind::Enum
            && let Some(span) = tcx.def_ident_span(def_id)
        {
            let variants = (tcx.adt_def(def_id).variants().iter())
                .map(|variant| Name::from(variant.name.as_str()))
                .collect();
            // The enum is written with its name.
            let written = [Token {
                at: span,
                text: tcx.item_name(def_id),
            }];
            let site = Site {
                owner: def_id,
                span,
                written: &written,
            };
            facts.enumeration(&site, item, variants);
        }
    }
    for leaf in compat::use_leaves(tcx) {
        reexport(facts, &leaf, &named);
    }
    for out in tcx.stripped_cfg_items(LOCAL_CRATE) {
        if negates_feature(&out.cfg.0, false) {
            continue;
        }
        // The item is written with its name.
        let written = [Token {
            at: out.ident.span,
            text: out.ident.name,
        }];
        let site = Site {
            owner: out.parent_scope,
            span: out.ident.span,
            written: &written,
        };
        let scopes = std::iter::successors(Some(out.parent_scope), |at| tcx.opt_parent(*at))
            .take_while(|at| !at.is_crate_root())
            .filter_map(|at| facts.place(tcx.def_ident_span(at)?))
            .collect();
        facts.stripped(&site, scopes);
    }
    facts.files();
}

/// What part the public item `local`, of `kind`, is: a field, or an inherent method that takes `self`, a getter when it only returns one of its receiver's fields.
fn part_kind(tcx: TyCtxt<'_>, local: LocalDefId, kind: DefKind) -> Option<PartKind> {
    match kind {
        DefKind::Field => Some(PartKind::Field),
        DefKind::AssocFn => {
            let def_id = local.to_def_id();
            let inherent = tcx.opt_parent(def_id).is_some_and(|parent| {
                matches!(tcx.def_kind(parent), DefKind::Impl { of_trait: false })
            });
            (inherent && tcx.associated_item(def_id).is_method()).then(|| {
                if returns_field(tcx, local) {
                    PartKind::Getter
                } else {
                    PartKind::Method
                }
            })
        }
        _ => None,
    }
}

/// Whether the body of the method `local` is one expression that returns a field of its `self`, `&` and `*` aside, through at most one call of a method that gives the field back.
fn returns_field(tcx: TyCtxt<'_>, local: LocalDefId) -> bool {
    let Some((body, returned)) = tail_of(tcx, local) else {
        return false;
    };
    gives_back_field(returned).is_some_and(|read| receiver_field(body, read).is_some())
}

/// The read of a field that `value` gives back, `&` and `*` aside, through at most one call of a method that gives the field back: the one rule for "gives back a field", which a getter and a forward both ask.
fn gives_back_field<'tcx>(value: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    let mut value = peel(value);
    if let ExprKind::MethodCall(segment, inner, [], _) = value.kind
        && matches!(
            segment.ident.as_str(),
            "clone" | "as_ref" | "as_str" | "as_slice" | "as_deref" | "iter"
        )
    {
        value = peel(inner);
    }
    matches!(value.kind, ExprKind::Field(..)).then_some(value)
}

/// Whether an arm's pattern takes every value: `_`, a lone binding, a borrow or an `@` of one, or a tuple or or-pattern of those, an or-pattern when any alternative does.
pub(crate) fn catch_all(pat: &Pat<'_>) -> bool {
    match pat.kind {
        PatKind::Wild | PatKind::Binding(_, _, _, None) => true,
        PatKind::Binding(_, _, _, Some(inner)) | PatKind::Ref(inner, ..) => catch_all(inner),
        PatKind::Tuple(pats, _) => pats.iter().all(catch_all),
        PatKind::Or(pats) => pats.iter().any(catch_all),
        _ => false,
    }
}

/// The field of the receiver that `expr` reads, `&` and `*` aside.
fn receiver_field<'tcx>(body: &Body<'tcx>, expr: &'tcx Expr<'tcx>) -> Option<Ident> {
    let PatKind::Binding(_, receiver, ..) = body.params.first()?.pat.kind else {
        return None;
    };
    let ExprKind::Field(base, name) = peel(expr).kind else {
        return None;
    };
    matches!(
        peel(base).kind,
        ExprKind::Path(QPath::Resolved(None, path)) if path.res == Res::Local(receiver)
    )
    .then_some(name)
}

/// `expr` without the `&`, `*` and parentheses around it.
pub(crate) fn peel<'tcx>(expr: &'tcx Expr<'tcx>) -> &'tcx Expr<'tcx> {
    match expr.kind {
        ExprKind::AddrOf(_, _, inner)
        | ExprKind::Unary(UnOp::Deref, inner)
        | ExprKind::DropTemps(inner) => peel(inner),
        _ => expr,
    }
}

/// Whether `cfg` tests a feature under an odd number of `not`s, so a compile without the feature keeps what the count's `--all-features` leaves out; `negated` when it sits under one.
fn negates_feature(cfg: &CfgEntry, negated: bool) -> bool {
    match cfg {
        CfgEntry::All(inner, _) | CfgEntry::Any(inner, _) => {
            inner.iter().any(|cfg| negates_feature(cfg, negated))
        }
        CfgEntry::Not(inner, _) => negates_feature(inner, !negated),
        CfgEntry::NameValue { name, .. } => negated && *name == sym::feature,
        CfgEntry::Bool(..) | CfgEntry::Version(..) => false,
    }
}

/// A type of an item's signature, with the position where a raw form in it counts; none for `self` and a constant's or static's type.
type Typed<'tcx> = (Option<RawPosition>, Ty<'tcx>);

/// The types of the signature of the item `def_id`: each parameter, the return, a field, an alias's target, and a constant's or static's type.
fn signature_types(tcx: TyCtxt<'_>, def_id: DefId, kind: DefKind) -> Vec<Typed<'_>> {
    match kind {
        DefKind::Fn | DefKind::AssocFn => {
            let sig = tcx.fn_sig(def_id).instantiate_identity().skip_binder();
            let method = kind == DefKind::AssocFn && tcx.associated_item(def_id).is_method();
            (sig.inputs().iter().enumerate())
                .map(|(at, ty)| ((at > 0 || !method).then_some(RawPosition::Param), *ty))
                .chain([(Some(RawPosition::Return), sig.output())])
                .collect()
        }
        DefKind::Field | DefKind::TyAlias | def_const!() | DefKind::Static { .. } => {
            let position = match kind {
                DefKind::Field => Some(RawPosition::Field),
                DefKind::TyAlias => Some(RawPosition::AliasTarget),
                _ => None,
            };
            let ty = tcx.type_of(def_id).instantiate_identity();
            vec![(position, ty.skip_normalization())]
        }
        _ => Vec::new(),
    }
}

/// Adds to `named` each item the signature of the public item or impl `def_id` names: in its `types`, impl header and bounds.
fn signature<'tcx>(
    tcx: TyCtxt<'tcx>,
    def_id: DefId,
    kind: DefKind,
    types: &[Typed<'tcx>],
    named: &mut HashSet<DefId>,
) {
    if matches!(kind, DefKind::Impl { of_trait: true })
        && let Some(trait_ref) = tcx.impl_opt_trait_ref(def_id)
    {
        let trait_ref = trait_ref.skip_binder();
        named.insert(trait_ref.def_id);
        // The trait's arguments, the self type first.
        for ty in trait_ref.args.types() {
            type_names(tcx, ty, named);
        }
    }
    for (_, ty) in types {
        type_names(tcx, *ty, named);
    }
    if matches!(
        kind,
        DefKind::Fn | DefKind::AssocFn | DefKind::Trait | DefKind::Impl { .. }
    ) {
        for clause in compat::clauses(tcx, def_id) {
            clause_names(tcx, clause, named);
        }
    }
}

/// Adds to `named` each type, `dyn` trait and `impl` bound's trait `ty` names, at any depth.
fn type_names<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>, named: &mut HashSet<DefId>) {
    for ty in ty.walk().filter_map(ty::GenericArg::as_type) {
        match ty.kind() {
            ty::Adt(adt, _) => {
                named.insert(adt.did());
            }
            ty::Dynamic(bounds, ..) => named.extend(bounds.principal_def_id()),
            ty::Alias(_, alias) if let ty::AliasTyKind::Opaque { def_id } = alias.kind => {
                for (clause, _) in tcx.explicit_item_bounds(def_id).skip_binder() {
                    if let ClauseKind::Trait(predicate) = clause.kind().skip_binder() {
                        // The bound's self type is this opaque type, so it is left out.
                        named.insert(predicate.def_id());
                        for ty in predicate.trait_ref.args.types().skip(1) {
                            type_names(tcx, ty, named);
                        }
                    } else {
                        clause_names(tcx, *clause, named);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Adds to `named` the trait and each type the bound `clause` names.
fn clause_names<'tcx>(tcx: TyCtxt<'tcx>, clause: ty::Clause<'tcx>, named: &mut HashSet<DefId>) {
    match clause.kind().skip_binder() {
        ClauseKind::Trait(predicate) => {
            named.insert(predicate.def_id());
            for ty in predicate.trait_ref.args.types() {
                type_names(tcx, ty, named);
            }
        }
        ClauseKind::Projection(projection) => {
            if let Some(ty) = projection.term.as_type() {
                type_names(tcx, ty, named);
            }
        }
        _ => {}
    }
}

/// Records the public alias `def_id` when its target is another crate's type, to which it is a second path.
fn alias(facts: &mut Builder<'_>, def_id: DefId) {
    let tcx = facts.tcx;
    let target = tcx
        .type_of(def_id)
        .instantiate_identity()
        .skip_normalization();
    let Some(adt) = (target.ty_adt_def()).filter(|adt| !adt.did().is_local()) else {
        return;
    };
    let Some(span) = tcx.def_ident_span(def_id) else {
        return;
    };
    // The alias is written with its name.
    let written = [Token {
        at: span,
        text: tcx.item_name(def_id),
    }];
    let site = Site {
        owner: def_id,
        span,
        written: &written,
    };
    facts.reexport(&site, Some(adt.did()), true);
}

/// Records each impl the crate holds of `std::error::Error` for a type of the crate, and of `Display` for such a type.
fn error_impls(facts: &mut Builder<'_>) {
    let tcx = facts.tcx;
    let Some(error) = tcx.get_diagnostic_item(Symbol::intern("Error")) else {
        return;
    };
    let own_type = |local: LocalDefId| {
        let self_ty = tcx.impl_trait_ref(local).skip_binder().self_ty();
        (self_ty.ty_adt_def().map(ty::AdtDef::did)).filter(|ty| ty.is_local())
    };
    let impls_of = |of: DefId| -> Vec<(LocalDefId, DefId)> {
        (tcx.local_trait_impls(of).iter())
            .filter_map(|local| Some((*local, own_type(*local)?)))
            .collect()
    };
    let errors = impls_of(error);
    let shown = (tcx.get_diagnostic_item(sym::Display).into_iter())
        .flat_map(impls_of)
        .filter(|(_, ty)| errors.iter().any(|(_, error)| error == ty));
    for (local, ty) in shown.chain(errors.iter().copied()) {
        let Some(path) = trait_path(tcx, local) else {
            continue;
        };
        // The impl is written with its trait's path.
        let written = path_tokens(path.segments);
        let site = Site {
            owner: local.to_def_id(),
            span: path.span,
            written: &written,
        };
        let for_type = facts.item(ty);
        facts.error_impl(&site, for_type);
    }
}

/// The trait's path in the trait impl `local`.
fn trait_path(tcx: TyCtxt<'_>, local: LocalDefId) -> Option<&compat::hir::Path<'_>> {
    let compat::hir::ItemKind::Impl(compat::hir::Impl {
        of_trait: Some(header),
        ..
    }) = tcx.hir_expect_item(local).kind
    else {
        return None;
    };
    Some(header.trait_ref.path)
}

/// Records the trait impl `local` when a listed path names its trait, or its trait is one this crate defines that takes a listed trait among its supertraits.
fn trait_impl(facts: &mut Builder<'_>, local: LocalDefId) {
    let tcx = facts.tcx;
    let Some(path) = trait_path(tcx, local) else {
        return;
    };
    let Some(implements) = path.res.opt_def_id() else {
        return;
    };
    let named = facts.lists.listed(implements).cloned();
    let under = if implements.is_local() {
        facts.lists.listed_under(tcx, implements)
    } else {
        Vec::new()
    };
    if named.is_none() && under.is_empty() {
        return;
    }
    // The impl is written with its trait's path.
    let written = path_tokens(path.segments);
    let site = Site {
        owner: local.to_def_id(),
        span: path.span,
        written: &written,
    };
    let implements = facts.item(implements);
    facts.trait_impl(&site, implements, named, under);
}

/// Whether `adt` is shaped as an id: a struct of one field of an integer type, or of std's `NonZero` of one, beside any `PhantomData`.
pub(crate) fn id_shaped<'tcx>(tcx: TyCtxt<'tcx>, adt: ty::AdtDef<'tcx>) -> bool {
    if !adt.is_struct() {
        return false;
    }
    let mut fields = (adt.non_enum_variant().fields.iter())
        .map(|field| (tcx.type_of(field.did).instantiate_identity()).skip_normalization())
        .filter(|ty| !ty.ty_adt_def().is_some_and(ty::AdtDef::is_phantom_data));
    let (Some(only), None) = (fields.next(), fields.next()) else {
        return false;
    };
    only.is_integral()
        || only.ty_adt_def().is_some_and(|inner| {
            tcx.crate_name(inner.did().krate).as_str() == "core"
                && tcx.item_name(inner.did()).as_str() == "NonZero"
        })
}

/// The crate's own struct shaped as an id that `ty` is, behind any references.
pub(crate) fn own_id<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<DefId> {
    let adt = ty.peel_refs().ty_adt_def()?;
    (adt.did().is_local() && id_shaped(tcx, adt)).then(|| adt.did())
}

/// Records each struct of the crate shaped as an id that keys a std `HashMap`, `HashSet`, `BTreeMap` or `BTreeSet` in the type of the field `def_id`.
fn table_keys(facts: &mut Builder<'_>, def_id: DefId) {
    let tcx = facts.tcx;
    let ty = (tcx.type_of(def_id).instantiate_identity()).skip_normalization();
    let keys: Vec<DefId> = (ty.walk().filter_map(ty::GenericArg::as_type))
        .filter_map(|ty| match ty.kind() {
            ty::Adt(table, args) if is_table(tcx, table.did()) => own_id(tcx, args.types().next()?),
            _ => None,
        })
        .collect();
    for key in keys {
        facts.id_key(key);
    }
}

/// Whether `did` is std's `HashMap`, `HashSet`, `BTreeMap` or `BTreeSet`.
fn is_table(tcx: TyCtxt<'_>, did: DefId) -> bool {
    matches!(
        (
            tcx.crate_name(did.krate).as_str(),
            tcx.item_name(did).as_str()
        ),
        ("std", "HashMap" | "HashSet") | ("alloc", "BTreeMap" | "BTreeSet")
    )
}

/// Records the index of the trait impl `local` when it is an impl of `Index` or `IndexMut` whose index is the crate's own struct shaped as an id.
fn index_key(facts: &mut Builder<'_>, local: LocalDefId) {
    let tcx = facts.tcx;
    let trait_ref = tcx.impl_trait_ref(local).skip_binder();
    let lang = tcx.lang_items();
    let indexes = [lang.index_trait(), lang.index_mut_trait()].contains(&Some(trait_ref.def_id));
    if indexes && let Some(key) = own_id(tcx, trait_ref.args.type_at(1)) {
        facts.id_key(key);
    }
}

/// Records the trait impl `local` when another crate of the checkout defines its trait, with the trait's methods and how many of them restate a case: those the impl leaves to the trait's provided body, and those whose body [`restates`].
fn foreign_impl(facts: &mut Builder<'_>, local: LocalDefId) {
    let tcx = facts.tcx;
    let Some(path) = trait_path(tcx, local) else {
        return;
    };
    let Some(implements) = path.res.opt_def_id() else {
        return;
    };
    if implements.is_local() || !facts.is_checkout(implements.krate) {
        return;
    }
    let fns = |of: DefId| -> Vec<DefId> {
        (tcx.associated_items(of).in_definition_order())
            .filter(|item| item.is_fn())
            .map(|item| item.def_id)
            .collect()
    };
    let methods = fns(implements).len();
    let written = fns(local.to_def_id());
    let restated = (written.iter())
        .filter(|def_id| def_id.as_local().is_some_and(|local| restates(tcx, local)))
        .count();
    let restating = methods.saturating_sub(written.len()) + restated;
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    // The impl is written with its trait's path.
    let tokens = path_tokens(path.segments);
    let site = Site {
        owner: local.to_def_id(),
        span: path.span,
        written: &tokens,
    };
    let implements = facts.item(implements);
    facts.foreign_impl(&site, implements, count(methods), count(restating));
}

/// Whether the body of the function `local` is one value that reads no argument but `self` and restates a case: a literal, `()`, `None`, `Default::default()`, or one variant of an enum this crate defines, alone or in `Some` or `Ok`.
fn restates(tcx: TyCtxt<'_>, local: LocalDefId) -> bool {
    let Some(body_id) = tcx.hir_node_by_def_id(local).body_id() else {
        return false;
    };
    let body = tcx.hir_body(body_id);
    let receiver = (body.params.first())
        .filter(|_| tcx.associated_item(local.to_def_id()).is_method())
        .and_then(|param| match param.pat.kind {
            PatKind::Binding(_, id, ..) => Some(id),
            _ => None,
        });
    let mut reads = Reads {
        receiver,
        read: false,
    };
    reads.visit_expr(body.value);
    !reads.read && restating(tcx, tcx.typeck(local), body.value)
}

/// Whether `value` restates a case, as [`restates`] says, with the types of `typeck`.
fn restating<'tcx>(tcx: TyCtxt<'tcx>, typeck: &TypeckResults<'tcx>, value: &Expr<'tcx>) -> bool {
    let variant_of = |res: Res| variant_of(tcx, res);
    let own_case = |variant: DefId| tcx.parent(variant).is_local();
    let lang = tcx.lang_items();
    match value.kind {
        ExprKind::Lit(_) | ExprKind::Tup([]) => true,
        ExprKind::Block(block, _) if block.stmts.is_empty() => {
            (block.expr).is_none_or(|inner| restating(tcx, typeck, inner))
        }
        ExprKind::DropTemps(inner) => restating(tcx, typeck, inner),
        ExprKind::Path(qpath) => {
            variant_of(typeck.qpath_res(&qpath, value.hir_id)).is_some_and(|variant| {
                own_case(variant) || lang.option_none_variant() == Some(variant)
            })
        }
        ExprKind::Struct(qpath, ..) => {
            variant_of(typeck.qpath_res(qpath, value.hir_id)).is_some_and(own_case)
        }
        ExprKind::Call(callee, args) => {
            let ExprKind::Path(qpath) = callee.kind else {
                return false;
            };
            let res = typeck.qpath_res(&qpath, callee.hir_id);
            if let Some(variant) = variant_of(res) {
                let wraps =
                    [lang.option_some_variant(), lang.result_ok_variant()].contains(&Some(variant));
                return own_case(variant)
                    || wraps && matches!(args, [inner] if restating(tcx, typeck, inner));
            }
            let Res::Def(DefKind::AssocFn, function) = res else {
                return false;
            };
            args.is_empty()
                && (tcx.trait_of_assoc(function))
                    .is_some_and(|of| tcx.is_diagnostic_item(sym::Default, of))
        }
        _ => false,
    }
}

/// The variant that `res` names, by its constructor or itself.
fn variant_of(tcx: TyCtxt<'_>, res: Res) -> Option<DefId> {
    match res {
        Res::Def(DefKind::Ctor(CtorOf::Variant, _), ctor) => Some(tcx.parent(ctor)),
        Res::Def(DefKind::Variant, variant) => Some(variant),
        _ => None,
    }
}

/// Whether an expression reads a local other than the receiver `receiver`.
struct Reads {
    receiver: Option<HirId>,
    read: bool,
}

impl<'tcx> Visitor<'tcx> for Reads {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let ExprKind::Path(QPath::Resolved(None, path)) = expr.kind
            && let Res::Local(id) = path.res
            && Some(id) != self.receiver
        {
            self.read = true;
        }
        intravisit::walk_expr(self, expr);
    }
}

/// Runs `record` with the site of the item `def_id`, written with its name.
fn at_name(
    facts: &mut Builder<'_>,
    def_id: DefId,
    record: impl FnOnce(&mut Builder<'_>, &Site<'_>),
) {
    let tcx = facts.tcx;
    let Some(span) = tcx.def_ident_span(def_id) else {
        return;
    };
    let written = [Token {
        at: span,
        text: tcx.item_name(def_id),
    }];
    let site = Site {
        owner: def_id,
        span,
        written: &written,
    };
    record(facts, &site);
}

/// The one expression a function's body is: a block of no statements with a value, or a `return` of one.
fn tail_of(tcx: TyCtxt<'_>, local: LocalDefId) -> Option<(&Body<'_>, &Expr<'_>)> {
    let body = tcx.hir_body(tcx.hir_node_by_def_id(local).body_id()?);
    let ExprKind::Block(block, _) = peel(body.value).kind else {
        return None;
    };
    let (true, Some(value)) = (block.stmts.is_empty(), block.expr) else {
        return None;
    };
    match value.kind {
        ExprKind::Ret(Some(inner)) => Some((body, inner)),
        _ => Some((body, value)),
    }
}

/// `expr` without the blocks of no statements and the temporary scopes around it.
fn value_of<'tcx>(expr: &'tcx Expr<'tcx>) -> &'tcx Expr<'tcx> {
    match expr.kind {
        ExprKind::DropTemps(inner) => value_of(inner),
        ExprKind::Block(block, _) if block.stmts.is_empty() => block.expr.map_or(expr, value_of),
        _ => expr,
    }
}

/// The struct or union the function `local` is an inherent item of, when it is nameable from outside its crate and has a field that is not.
fn hiding(tcx: TyCtxt<'_>, local: LocalDefId) -> Option<ty::AdtDef<'_>> {
    let parent = (tcx.opt_parent(local.to_def_id()))
        .filter(|parent| matches!(tcx.def_kind(*parent), DefKind::Impl { of_trait: false }))?;
    let self_ty = tcx.type_of(parent).instantiate_identity();
    let adt = (self_ty.skip_normalization().ty_adt_def())
        .filter(|adt| (adt.is_struct() || adt.is_union()) && adt.did().is_local())?;
    let hidden = adt.all_fields().any(|field| {
        field
            .did
            .as_local()
            .is_some_and(|field| !nameable(tcx, field))
    });
    (nameable(tcx, adt.did().expect_local()) && hidden).then_some(adt)
}

/// Records the forward, constructor or restating answer the function `local` is.
fn function_shapes(facts: &mut Builder<'_>, local: LocalDefId) {
    let tcx = facts.tcx;
    let def_id = local.to_def_id();
    let Some((body, value)) = tail_of(tcx, local) else {
        return;
    };
    let mut params = HashSet::new();
    for param in body.params {
        param.pat.each_binding(|_, id, _, _| {
            params.insert(id);
        });
    }
    let shape = Shape {
        tcx,
        typeck: tcx.typeck(local),
        params,
    };
    let in_trait =
        (tcx.opt_parent(def_id)).is_some_and(|parent| tcx.def_kind(parent) == DefKind::Trait);
    let entry = tcx.entry_fn(()).is_some_and(|(main, _)| main == def_id);
    if !in_trait && !entry {
        let hiding = hiding(tcx, local);
        if hiding.is_some_and(|adt| adt.is_struct() && shape.constructs(value, adt)) {
            let item = facts.item(def_id);
            at_name(facts, def_id, |facts, site| facts.constructor(site, item));
        } else if shape.forwards(value) {
            let item = facts.item(def_id);
            let hides = hiding.is_some();
            at_name(facts, def_id, |facts, site| {
                facts.forward(site, item, hides);
            });
        }
    }
    if nameable(tcx, local)
        && returns_answer(tcx, def_id)
        && let Some(hidden) = shape.restated_enum(value)
    {
        let (item, matches) = (facts.item(def_id), facts.item(hidden));
        at_name(facts, def_id, |facts, site| {
            facts.restating_answer(site, item, matches);
        });
    }
}

/// Whether the function `def_id` returns `bool`, an `Option` or a `Result`.
fn returns_answer(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    let output = tcx
        .fn_sig(def_id)
        .instantiate_identity()
        .skip_binder()
        .output();
    output.is_bool()
        || (output.ty_adt_def()).is_some_and(|adt| {
            tcx.is_diagnostic_item(sym::Option, adt.did())
                || tcx.is_diagnostic_item(sym::Result, adt.did())
        })
}

/// One arm of a `match`, or one branch of an `if let`.
struct Case<'tcx> {
    /// The arm's pattern; none for the branch of an `else`.
    pat: Option<&'tcx Pat<'tcx>>,
    value: &'tcx Expr<'tcx>,
}

/// What `expr` matches and its cases, when it is a `match`, `matches!` or `if let` with an `else`; none when an arm has a guard, which decides on more than the variant.
fn cases<'tcx>(expr: &'tcx Expr<'tcx>) -> Option<(&'tcx Expr<'tcx>, Vec<Case<'tcx>>)> {
    match expr.kind {
        ExprKind::Match(scrutinee, arms, MatchSource::Normal) => {
            if arms.iter().any(|arm| arm.guard.is_some()) {
                return None;
            }
            let arms = (arms.iter())
                .map(|arm| Case {
                    pat: Some(arm.pat),
                    value: arm.body,
                })
                .collect();
            Some((scrutinee, arms))
        }
        ExprKind::If(cond, then, Some(otherwise)) => {
            let ExprKind::Let(matched) = value_of(cond).kind else {
                return None;
            };
            let branch = |pat, value| Case { pat, value };
            let cases = vec![branch(Some(matched.pat), then), branch(None, otherwise)];
            Some((matched.init, cases))
        }
        _ => None,
    }
}

/// The locals `pat` binds.
pub(crate) fn bindings(pat: Option<&Pat<'_>>) -> HashSet<HirId> {
    let mut bound = HashSet::new();
    if let Some(pat) = pat {
        pat.each_binding(|_, id, _, _| {
            bound.insert(id);
        });
    }
    bound
}

/// A value that stands for itself: a literal, `()`, or a constant or unit variant.
#[derive(PartialEq)]
enum Constant {
    Unit,
    Lit(LitKind),
    Item(DefId),
}

/// What the checker of one function's body reads: the compiler's types, and the function's parameters.
struct Shape<'tcx> {
    tcx: TyCtxt<'tcx>,
    typeck: &'tcx TypeckResults<'tcx>,
    params: HashSet<HirId>,
}

impl<'tcx> Shape<'tcx> {
    /// Whether `expr` is written in the source and is a parameter, a literal, a constant, or a field, borrow, deref or argument-free method call of one.
    fn simple(&self, expr: &Expr<'tcx>) -> bool {
        if expr.span.from_expansion() {
            return false;
        }
        match expr.kind {
            ExprKind::Lit(_) => true,
            ExprKind::Path(qpath) => match self.typeck.qpath_res(&qpath, expr.hir_id) {
                Res::Local(id) => self.params.contains(&id),
                Res::Def(def_const!() | def_assoc_const!(), _) => true,
                _ => false,
            },
            ExprKind::Field(inner, _)
            | ExprKind::AddrOf(_, _, inner)
            | ExprKind::Unary(UnOp::Deref, inner)
            | ExprKind::MethodCall(_, inner, [], _) => self.simple(inner),
            _ => false,
        }
    }

    /// Whether `value` is a forward: one call or field read, after `&`, `*` and one `?`, of simple parts, that builds no value.
    fn forwards(&self, value: &'tcx Expr<'tcx>) -> bool {
        let mut value = peel(value);
        if let ExprKind::Match(scrutinee, _, MatchSource::TryDesugar(_)) = value.kind {
            let ExprKind::Call(_, [inner]) = scrutinee.kind else {
                return false;
            };
            value = peel(inner);
        }
        if value.span.from_expansion() {
            return false;
        }
        if let Some(read) = gives_back_field(value) {
            return matches!(read.kind, ExprKind::Field(base, _) if self.simple(base));
        }
        match value.kind {
            ExprKind::MethodCall(_, receiver, args, _) => std::iter::once(receiver)
                .chain(args)
                .all(|part| self.simple(part)),
            ExprKind::Call(callee, args) => {
                let ExprKind::Path(qpath) = callee.kind else {
                    return false;
                };
                let function = matches!(
                    self.typeck.qpath_res(&qpath, callee.hir_id),
                    Res::Def(DefKind::Fn | DefKind::AssocFn, _)
                );
                function && !callee.span.from_expansion() && args.iter().all(|arg| self.simple(arg))
            }
            _ => false,
        }
    }

    /// Whether `value` is a struct literal or tuple constructor of `adt` with every field simple.
    fn constructs(&self, value: &Expr<'tcx>, adt: ty::AdtDef<'tcx>) -> bool {
        if value.span.from_expansion() {
            return false;
        }
        let fields = adt.non_enum_variant().fields.len();
        match value.kind {
            ExprKind::Struct(_, given, _) => {
                let built = self.typeck.expr_ty(value).ty_adt_def();
                built.is_some_and(|built| built.did() == adt.did())
                    && given.len() == fields
                    && given.iter().all(|field| self.simple(field.expr))
            }
            ExprKind::Call(callee, args) => {
                let ExprKind::Path(qpath) = callee.kind else {
                    return false;
                };
                let res = self.typeck.qpath_res(&qpath, callee.hir_id);
                // `Self(..)` in an inherent impl builds the impl's own struct.
                let built = match res {
                    Res::SelfCtor(_) => true,
                    Res::Def(DefKind::Ctor(CtorOf::Struct, _), ctor) => {
                        self.tcx.parent(ctor) == adt.did()
                    }
                    _ => false,
                };
                built && args.len() == fields && args.iter().all(|arg| self.simple(arg))
            }
            _ => false,
        }
    }

    /// The enum, defined by this crate and not nameable from outside it, that `scrutinee` is a value of.
    fn hidden_enum(&self, scrutinee: &Expr<'tcx>) -> Option<DefId> {
        let adt = (self
            .typeck
            .expr_ty_adjusted(scrutinee)
            .peel_refs()
            .ty_adt_def())
        .filter(|adt| adt.is_enum())?;
        let local = adt.did().as_local()?;
        (!nameable(self.tcx, local)).then(|| adt.did())
    }

    /// The variants a pattern names at its top, through `|`, `&` and `@`; none listed for a catch-all, and none at all for a pattern of another shape.
    fn variants(&self, pat: Option<&Pat<'tcx>>) -> Option<Vec<DefId>> {
        let Some(pat) = pat.filter(|pat| !catch_all(pat)) else {
            return Some(Vec::new());
        };
        let variant = |res| variant_of(self.tcx, res).map(|variant| vec![variant]);
        match pat.kind {
            PatKind::Binding(_, _, _, Some(inner)) | PatKind::Ref(inner, ..) => {
                self.variants(Some(inner))
            }
            PatKind::Or(pats) => {
                let mut all = Vec::new();
                for inner in pats {
                    all.extend(self.variants(Some(inner))?);
                }
                Some(all)
            }
            PatKind::Struct(qpath, ..) | PatKind::TupleStruct(qpath, ..) => {
                variant(self.typeck.qpath_res(&qpath, pat.hir_id))
            }
            PatKind::Expr(expr) => {
                let PatExprKind::Path(qpath) = expr.kind else {
                    return None;
                };
                variant(self.typeck.qpath_res(&qpath, expr.hir_id))
            }
            _ => None,
        }
    }

    /// Whether `value` is the variant `wrapper`, `Some`, `Ok` or `Err`, of a local in `bound`.
    fn wraps(
        &self,
        value: &'tcx Expr<'tcx>,
        bound: &HashSet<HirId>,
        wrapper: Option<DefId>,
    ) -> bool {
        self.variant_call(value).is_some_and(|(variant, inner)| {
            Some(variant) == wrapper
                && matches!(
                    peel(inner).kind,
                    ExprKind::Path(QPath::Resolved(None, path))
                        if matches!(path.res, Res::Local(id) if bound.contains(&id))
                )
        })
    }

    /// The variant `value` calls and its one argument.
    fn variant_call(&self, value: &'tcx Expr<'tcx>) -> Option<(DefId, &'tcx Expr<'tcx>)> {
        let ExprKind::Call(callee, [inner]) = value_of(value).kind else {
            return None;
        };
        let ExprKind::Path(qpath) = callee.kind else {
            return None;
        };
        let res = self.typeck.qpath_res(&qpath, callee.hir_id);
        Some((variant_of(self.tcx, res)?, inner))
    }

    /// Whether `value` answers yes: `true`, or `Some` or `Ok` of a binding of the pattern.
    fn yes(&self, value: &'tcx Expr<'tcx>, bound: &HashSet<HirId>) -> bool {
        let lang = self.tcx.lang_items();
        match value_of(value).kind {
            ExprKind::Lit(lit) => matches!(lit.node, LitKind::Bool(true)),
            _ => {
                self.wraps(value, bound, lang.option_some_variant())
                    || self.wraps(value, bound, lang.result_ok_variant())
            }
        }
    }

    /// Whether `value` answers no: `false`, `None`, or `Err` of a literal, `()`, a constant or a unit variant.
    fn no(&self, value: &'tcx Expr<'tcx>) -> bool {
        let lang = self.tcx.lang_items();
        let value = value_of(value);
        match value.kind {
            ExprKind::Lit(lit) => matches!(lit.node, LitKind::Bool(false)),
            ExprKind::Path(qpath) => {
                let res = self.typeck.qpath_res(&qpath, value.hir_id);
                variant_of(self.tcx, res) == lang.option_none_variant()
            }
            _ => self.variant_call(value).is_some_and(|(variant, inner)| {
                Some(variant) == lang.result_err_variant() && self.constant(inner).is_some()
            }),
        }
    }

    /// Whether `cases` map one to one: two arms, each naming a variant of its own, one giving `Ok` and the other `Err` of a binding of its own pattern. Several variants in one outcome group them into a fact of the owner's.
    fn projects(&self, cases: &[Case<'tcx>]) -> bool {
        let lang = self.tcx.lang_items();
        let [first, second] = cases else {
            return false;
        };
        let names = |case: &Case<'tcx>| match self.variants(case.pat).as_deref() {
            Some([variant]) => Some(*variant),
            _ => None,
        };
        let gives =
            |case: &Case<'tcx>, outcome| self.wraps(case.value, &bindings(case.pat), outcome);
        let (ok, err) = (lang.result_ok_variant(), lang.result_err_variant());
        names(first).is_some()
            && names(second).is_some()
            && names(first) != names(second)
            && ((gives(first, ok) && gives(second, err))
                || (gives(first, err) && gives(second, ok)))
    }

    /// The one variant `cases` test against the rest: its arms give yes, and every other arm gives no.
    fn tests_one(&self, cases: &[Case<'tcx>]) -> Option<DefId> {
        let mut tested = None;
        for case in cases {
            let bound = bindings(case.pat);
            if self.yes(case.value, &bound) {
                let named = self.variants(case.pat)?;
                let [only] = named.as_slice() else {
                    return None;
                };
                if tested.replace(*only).is_some_and(|before| before != *only) {
                    return None;
                }
            } else if !self.no(case.value) {
                return None;
            }
        }
        tested
    }

    /// The value `expr` stands for, when it reads no local.
    fn constant(&self, expr: &Expr<'tcx>) -> Option<Constant> {
        let expr = value_of(expr);
        match expr.kind {
            ExprKind::Lit(lit) => Some(Constant::Lit(lit.node)),
            ExprKind::Tup([]) => Some(Constant::Unit),
            ExprKind::Path(qpath) => match self.typeck.qpath_res(&qpath, expr.hir_id) {
                Res::Def(
                    DefKind::Ctor(..) | DefKind::Variant | def_const!() | def_assoc_const!(),
                    item,
                ) => Some(Constant::Item(item)),
                _ => None,
            },
            _ => None,
        }
    }

    /// The one value `cases` all give, none when they differ or one is no constant.
    fn unanimous(&self, cases: &[&Case<'tcx>]) -> Option<Constant> {
        let first = self.constant(cases.first()?.value)?;
        (cases.iter())
            .all(|case| {
                self.constant(case.value)
                    .is_some_and(|value| value == first)
            })
            .then_some(first)
    }

    /// The variant `cases` test: one that [`Shape::tests_one`] finds, or one whose arms give one constant where the wildcard gives another. A match that names every variant and gives each a value of its own other than yes and no states a fact of the owner's and tests none.
    fn tests_variant(&self, cases: &[Case<'tcx>]) -> Option<DefId> {
        if let Some(tested) = self.tests_one(cases) {
            return Some(tested);
        }
        for case in cases {
            let named = self.variants(case.pat)?;
            let [candidate] = named.as_slice() else {
                continue;
            };
            let (mine, rest): (Vec<&Case<'tcx>>, Vec<&Case<'tcx>>) = cases
                .iter()
                .partition(|other| self.variants(other.pat).as_deref() == Some(&[*candidate]));
            // The rest is a wildcard: a fact that gives each variant its own value tests none.
            let wildcard = (rest.iter()).all(|case| case.pat.is_none_or(catch_all));
            let (one, other) = (self.unanimous(&mine), self.unanimous(&rest));
            if wildcard && one.is_some() && other.is_some() && one != other {
                return Some(*candidate);
            }
        }
        None
    }

    /// The hidden enum that `value` restates as an answer, when it is a test of one variant or a one to one projection into `Ok` and `Err`.
    fn restated_enum(&self, value: &'tcx Expr<'tcx>) -> Option<DefId> {
        let (scrutinee, cases) = cases(value)?;
        let hidden = self.hidden_enum(scrutinee)?;
        (self.tests_one(&cases).is_some() || self.projects(&cases)).then_some(hidden)
    }
}

/// Records the struct `local`, nameable from outside its crate, when it wraps a hidden enum and has methods that test one variant of it.
fn wrapper(facts: &mut Builder<'_>, local: LocalDefId) {
    let tcx = facts.tcx;
    let def_id = local.to_def_id();
    let adt = tcx.adt_def(def_id);
    let mut fields = (adt.all_fields()).filter(|field| {
        let ty = tcx
            .type_of(field.did)
            .instantiate_identity()
            .skip_normalization();
        !ty.ty_adt_def().is_some_and(ty::AdtDef::is_phantom_data)
    });
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return;
    };
    let hidden = field
        .did
        .as_local()
        .is_some_and(|field| !nameable(tcx, field));
    let mut ty = tcx
        .type_of(field.did)
        .instantiate_identity()
        .skip_normalization();
    let wraps = loop {
        let ty::Adt(inner, args) = ty.kind() else {
            return;
        };
        if inner.is_enum() {
            break inner.did();
        }
        let pointer = inner.is_box()
            || [sym::Rc, sym::Arc]
                .iter()
                .any(|name| tcx.is_diagnostic_item(*name, inner.did()));
        match args.types().next().filter(|_| pointer) {
            Some(held) => ty = held,
            None => return,
        }
    };
    if !hidden || wraps.as_local().is_none_or(|wraps| nameable(tcx, wraps)) {
        return;
    }
    let field_name = field.name;
    let mut tests = Vec::new();
    for imp in tcx.inherent_impls(def_id) {
        for method in tcx.associated_items(*imp).in_definition_order() {
            let Some(method) =
                (method.def_id.as_local()).filter(|_| method.is_fn() && method.is_method())
            else {
                continue;
            };
            if !nameable(tcx, method) {
                continue;
            }
            let Some(variant) = tests_field(tcx, method, field_name, wraps) else {
                continue;
            };
            if let Some(span) = facts.item_lines(method.to_def_id()) {
                let variant = Name::from(tcx.item_name(variant).as_str());
                tests.push(VariantTest { variant, span });
            }
        }
    }
    if tests.is_empty() {
        return;
    }
    let (item, wraps) = (facts.item(def_id), facts.item(wraps));
    at_name(facts, def_id, |facts, site| {
        facts.wrapper(site, item, wraps, tests);
    });
}

/// The variant of the enum `wraps` that the method `local` tests of its receiver's field `field`, as its whole body.
fn tests_field(tcx: TyCtxt<'_>, local: LocalDefId, field: Symbol, wraps: DefId) -> Option<DefId> {
    let (body, value) = tail_of(tcx, local)?;
    let (scrutinee, cases) = cases(value)?;
    let name = receiver_field(body, scrutinee)?;
    let shape = Shape {
        tcx,
        typeck: tcx.typeck(local),
        params: HashSet::new(),
    };
    let variant = shape.tests_variant(&cases)?;
    (name.name == field && tcx.parent(variant) == wraps).then_some(variant)
}

/// The tokens a path is written with, one per segment; the root of a `::` path has no text.
fn path_tokens(segments: &[PathSegment<'_>]) -> Vec<Token> {
    (segments.iter())
        .filter(|segment| segment.ident.name != kw::PathRoot)
        .map(|segment| Token {
            at: segment.ident.span,
            text: segment.ident.name,
        })
        .collect()
}

/// Records the global state the static or constant `def_id` holds: a `static mut`, a `static` whose type has interior mutability, or a `thread_local!` key.
fn global(facts: &mut Builder<'_>, def_id: DefId, kind: DefKind) {
    let tcx = facts.tcx;
    let ty = tcx
        .type_of(def_id)
        .instantiate_identity()
        .skip_normalization();
    let local_key = ty.ty_adt_def().is_some_and(|adt| {
        tcx.crate_name(adt.did().krate).as_str() == "std"
            && tcx.item_name(adt.did()).as_str() == "LocalKey"
    });
    let global = match kind {
        DefKind::Static {
            mutability: Mutability::Mut,
            ..
        } => true,
        DefKind::Static { .. } => {
            let (env, ty) = compat::post_analysis(tcx, def_id, ty);
            !ty.is_freeze(tcx, env)
        }
        def_const!() => local_key,
        _ => false,
    };
    let Some(span) = tcx.def_ident_span(def_id).filter(|_| global) else {
        return;
    };
    // The global is written with its name.
    let written = [Token {
        at: span,
        text: tcx.item_name(def_id),
    }];
    let site = Site {
        owner: def_id,
        span,
        written: &written,
    };
    facts.global(&site);
}

/// Records the name or glob `leaf` imports when it is nameable from outside the crate, and is a second path or names another crate's item; `named` holds the items the crate's public signatures name.
fn reexport(facts: &mut Builder<'_>, leaf: &UseLeaf<'_>, named: &HashSet<DefId>) {
    let UseLeaf { def_id, span, path } = *leaf;
    // A `pub use` in a private module that only lifts a name to its parent has no path of its own from outside.
    let direct = (facts.tcx.effective_visibilities(()).effective_vis(def_id))
        .is_some_and(|vis| vis.is_public_at_level(Level::Direct));
    if !direct {
        return;
    }
    let item = (path.res.present_items()).find_map(|res| res.opt_def_id());
    let second = second_path(facts, def_id, named);
    if !second && item.is_none_or(DefId::is_local) {
        return;
    }
    // The `use` is written with its path's segments.
    let written = path_tokens(path.segments);
    let site = Site {
        owner: def_id.to_def_id(),
        span,
        written: &written,
    };
    facts.reexport(&site, item, second);
}

/// Whether the `use` of one name or glob `leaf`, nameable from outside, is a second path from outside the crate: it sits outside the crate's root, or brings in a name that has a path of its own or that no public signature of the crate names.
fn second_path(facts: &Builder<'_>, leaf: LocalDefId, named: &HashSet<DefId>) -> bool {
    let tcx = facts.tcx;
    let module = tcx.parent_module_from_def_id(leaf);
    if !module.is_top_level_module() {
        return true;
    }
    (tcx.module_children_local(module.to_local_def_id()).iter())
        .filter(|child| {
            child.reexport_chain.first().and_then(|first| first.id()) == Some(leaf.to_def_id())
        })
        .filter_map(|child| child.res.opt_def_id())
        .map(|def_id| facts.named(def_id))
        .any(|def_id| {
            if def_id.is_local() {
                std::iter::successors(Some(def_id), |at| tcx.opt_parent(*at))
                    .take_while(|at| !at.is_crate_root())
                    .all(|at| tcx.visibility(at).is_public())
            } else if tcx.def_kind(def_id) == DefKind::TyAlias {
                // A signature names the type an alias stands for.
                let ty = tcx.type_of(def_id).instantiate_identity();
                (ty.skip_normalization().ty_adt_def()).is_none_or(|adt| !named.contains(&adt.did()))
            } else {
                !named.contains(&def_id)
            }
        })
}

/// Whether `def_id` is an item of a trait impl.
fn in_trait_impl(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    tcx.opt_parent(def_id)
        .is_some_and(|parent| matches!(tcx.def_kind(parent), DefKind::Impl { of_trait: true }))
}

/// Whether `local`, of `kind`, is an item the count reads.
fn named_item(tcx: TyCtxt<'_>, local: LocalDefId, kind: DefKind) -> bool {
    tcx.def_ident_span(local.to_def_id()).is_some()
        && match kind {
            DefKind::Fn
            | DefKind::Struct
            | DefKind::Enum
            | DefKind::Union
            | DefKind::Trait
            | DefKind::TyAlias
            | def_const!()
            | DefKind::Static { .. }
            | DefKind::Field
            | DefKind::Variant
            | DefKind::AssocFn
            | def_assoc_const!()
            | DefKind::AssocTy
            | DefKind::Macro(_) => true,
            DefKind::Mod => local.to_def_id() != LOCAL_CRATE.as_def_id(),
            _ => false,
        }
}

/// Whether `local` is nameable from outside the crate, where it is defined or through a re-export.
pub(crate) fn nameable(tcx: TyCtxt<'_>, local: LocalDefId) -> bool {
    (tcx.effective_visibilities(()).effective_vis(local))
        .is_some_and(|vis| vis.is_public_at_level(Level::Reexported))
}

/// The checkout trait's item that the trait impl's item `def_id` implements.
fn implemented(facts: &mut Builder<'_>, def_id: DefId) {
    let Some(trait_item) = facts.tcx.trait_item_of(def_id) else {
        return;
    };
    if facts.is_checkout(trait_item.krate) {
        let trait_item = facts.item(trait_item);
        facts.built.implemented.push(trait_item);
    }
}

/// Each position of the public item `def_id`'s signature `types` whose type holds a raw form.
fn raw_types<'tcx>(facts: &mut Builder<'tcx>, def_id: DefId, types: &[Typed<'tcx>]) {
    let tcx = facts.tcx;
    let found: Vec<(RawPosition, RawForm)> = (types.iter())
        .filter_map(|(position, ty)| Some(((*position)?, raw_form(tcx, def_id, *ty)?)))
        .collect();
    if found.is_empty() {
        return;
    }
    let item = facts.item(def_id);
    for (position, form) in found {
        facts.built.raw_types.push(RawType {
            item: item.clone(),
            position,
            form,
        });
    }
}

/// The first raw form `ty` holds, at any depth, in the generics of `owner`: a raw type, a parameter bounded by a text-taking trait, or a returned `impl` of one.
fn raw_form<'tcx>(tcx: TyCtxt<'tcx>, owner: DefId, ty: Ty<'tcx>) -> Option<RawForm> {
    ty.walk()
        .filter_map(ty::GenericArg::as_type)
        .find_map(|ty| match ty.kind() {
            ty::Param(param) => {
                let clauses = compat::clauses(tcx, owner);
                clauses.into_iter().find_map(|clause| {
                    raw_clause(tcx, clause, |self_ty| {
                        matches!(self_ty.kind(), ty::Param(bound) if bound.index == param.index)
                    })
                })
            }
            ty::Alias(_, alias) if let ty::AliasTyKind::Opaque { def_id } = alias.kind => {
                (tcx.explicit_item_bounds(def_id).skip_binder().iter())
                    .find_map(|(clause, _)| raw_clause(tcx, *clause, |_| true))
            }
            _ => raw_type(tcx, ty),
        })
}

/// The raw form `ty` itself is, with no look at bounds.
fn raw_type<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<RawForm> {
    match compat::kind(ty) {
        ty::Str => Some(RawForm::Str),
        ty::Slice(element) if element == tcx.types.u8 => Some(RawForm::Bytes),
        ty::Adt(adt, args) => raw_adt(tcx, adt.did(), args.types().next()),
        _ => None,
    }
}

/// The first raw form `ty` holds at any depth, bounds left aside.
fn raw_plain<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<RawForm> {
    ty.walk()
        .filter_map(ty::GenericArg::as_type)
        .find_map(|ty| raw_type(tcx, ty))
}

/// The raw form an ADT of std is, given its first type argument `first`: its text or bytes.
fn raw_adt<'tcx>(tcx: TyCtxt<'tcx>, did: DefId, first: Option<Ty<'tcx>>) -> Option<RawForm> {
    let krate = tcx.crate_name(did.krate);
    let name = tcx.item_name(did);
    Some(match (krate.as_str(), name.as_str()) {
        ("std" | "alloc", "String") => RawForm::String,
        ("std", "OsStr") => RawForm::OsStr,
        ("std", "OsString") => RawForm::OsString,
        ("std" | "alloc", "Vec") if first == Some(tcx.types.u8) => RawForm::VecU8,
        _ => return None,
    })
}

/// The raw form a bound holds when its self type passes `on`: a text-taking trait such as `AsRef<str>` or `Display`, or a trait whose arguments or projected types hold a raw form.
fn raw_clause<'tcx>(
    tcx: TyCtxt<'tcx>,
    clause: ty::Clause<'tcx>,
    on: impl Fn(Ty<'tcx>) -> bool,
) -> Option<RawForm> {
    match clause.kind().skip_binder() {
        ClauseKind::Trait(predicate) if on(predicate.self_ty()) => {
            let trait_ref = predicate.trait_ref;
            let name = tcx.item_name(trait_ref.def_id);
            let first = trait_ref.args.types().nth(1);
            let text = |ty: Option<Ty<'tcx>>, forms: &[RawForm]| {
                ty.and_then(|ty| raw_plain(tcx, ty))
                    .is_some_and(|form| forms.contains(&form))
            };
            match name.as_str() {
                "AsRef" if text(first, &[RawForm::Str, RawForm::Bytes, RawForm::OsStr]) => {
                    Some(RawForm::AsRefStr)
                }
                "Borrow" if text(first, &[RawForm::Str]) => Some(RawForm::AsRefStr),
                "Into" if text(first, &[RawForm::String, RawForm::VecU8, RawForm::OsString]) => {
                    Some(RawForm::IntoString)
                }
                "ToString" | "Display" => Some(RawForm::Display),
                _ => trait_ref
                    .args
                    .types()
                    .skip(1)
                    .find_map(|ty| raw_plain(tcx, ty)),
            }
        }
        ClauseKind::Projection(projection) if on(projection.projection_term.self_ty()) => {
            projection.term.as_type().and_then(|ty| raw_plain(tcx, ty))
        }
        _ => None,
    }
}
