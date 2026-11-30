use std::collections::{HashMap, HashSet};

use trier_facts::{DefPath, DisallowedList, ItemRef, PanicKind, Pos, Reference};

use crate::compat::hir::def::{CtorKind, CtorOf, DefKind, Res};
use crate::compat::hir::def_id::{CRATE_DEF_ID, DefId};
use crate::compat::hir::intravisit::{self, Visitor};
use crate::compat::hir::{
    Arm, BinOpKind, BodyId, CRATE_HIR_ID, Expr, ExprKind, HirId, ImplItem, Item, ItemKind, LetStmt,
    MatchSource, Node, Pat, PatExprKind, PatKind, Path, QPath, Stmt, StmtKind, TraitItem,
};
use crate::compat::middle::hir::nested_filter;
use crate::compat::middle::middle::privacy::Level;
use crate::compat::middle::ty::{self, Instance, Ty, TyCtxt, TypeckResults};
use crate::compat::span::hygiene::{ExpnData, ExpnKind};
use crate::compat::span::{BytePos, ExpnId, Ident, Pos as _, Span, Symbol, kw};
use crate::compat::{self, def_assoc_const, def_const};
use crate::facts::{Builder, Site, Token};
use crate::items;
use crate::lists::SiteMacro;

/// Walks the crate's items and bodies for its references, enum sites, id uses and keys, disallowed uses, panics and switch-offs.
pub(crate) fn walk(facts: &mut Builder<'_>) {
    let tcx = facts.tcx;
    let mut walker = Walker {
        facts,
        typeck: None,
        in_use: false,
        item: CRATE_DEF_ID.to_def_id(),
        seen_attrs: HashSet::new(),
        seen_expansions: HashSet::new(),
        field_reads: HashMap::new(),
        assigned: HashSet::new(),
        dispatches: Vec::new(),
        domains: Vec::new(),
    };
    walker.switch_offs(CRATE_HIR_ID);
    tcx.hir_walk_toplevel_module(&mut walker);
    walker.cases_traits();
}

struct Walker<'a, 'tcx> {
    facts: &'a mut Builder<'tcx>,
    typeck: Option<&'tcx TypeckResults<'tcx>>,
    /// Whether the walk is inside a `use` item.
    in_use: bool,
    /// The item the walk is inside.
    item: DefId,
    /// The attributes read, by their span, which a statement and its `let` share.
    seen_attrs: HashSet<Span>,
    /// The macro calls read, each once however many of its nodes the walk visits.
    seen_expansions: HashSet<ExpnId>,
    /// The field each local was bound from, by a struct pattern or a `let`.
    field_reads: HashMap<HirId, FieldRead>,
    /// The places that an assignment writes, which read nothing.
    assigned: HashSet<HirId>,
    /// Each trait that a function calls from a match over an enum of the crate, with the lines of each such function.
    dispatches: Vec<(DefId, Vec<trier_facts::Span>)>,
    /// Each trait that some match of the crate over one of its enums calls with a value its arm computed: no cases trait.
    domains: Vec<DefId>,
}

/// A read of a field: the value's struct or variant, and the field's name.
type FieldRead = (DefId, Symbol);

impl<'tcx> Walker<'_, 'tcx> {
    fn tcx(&self) -> TyCtxt<'tcx> {
        self.facts.tcx
    }

    /// The site at `span` in the item the walk is inside, written with `written`.
    fn site<'w>(&self, span: Span, written: &'w [Token]) -> Site<'w> {
        Site {
            owner: self.item,
            span,
            written,
        }
    }

    /// Walks the item `def_id` with `walk`.
    fn in_item(&mut self, def_id: DefId, walk: impl FnOnce(&mut Self)) {
        let outer_item = std::mem::replace(&mut self.item, def_id);
        walk(self);
        self.item = outer_item;
    }

    /// The typeck results that hold `id`; a node in a nested item's signature has none.
    fn typeck_of(&self, id: HirId) -> Option<&'tcx TypeckResults<'tcx>> {
        self.typeck.filter(|typeck| typeck.hir_owner == id.owner)
    }

    /// Records a name of `def_id` written as `name`, through the trait's item `trait_item` for a call through a trait: any `clippy.toml` entry it uses, a panicking accessor, and the reference when a measure reads it.
    fn reference(&mut self, def_id: DefId, name: Ident, trait_item: Option<DefId>) {
        let tcx = self.tcx();
        let def_id = self.facts.named(def_id);
        if matches!(
            tcx.def_kind(def_id),
            DefKind::TyParam | DefKind::ConstParam | DefKind::LifetimeParam
        ) {
            return;
        }
        let written = [Token {
            at: name.span,
            text: name.name,
        }];
        let site = self.site(name.span, &written);
        for listed in [def_id].into_iter().chain(trait_item) {
            let entries: Vec<(DisallowedList, DefPath)> =
                self.facts.lists.disallowed(listed).to_vec();
            for (list, entry) in entries {
                if list == DisallowedList::Methods && self.in_use {
                    continue;
                }
                self.facts.disallowed_use(&site, list, entry);
            }
        }
        if let Some(kind) = self.facts.lists.unwrap(def_id) {
            self.facts.panic(&site, kind);
        }
        self.named(def_id, trait_item);
    }

    /// Records a use of the field `field`, which no list names and which never panics: its reference when a measure reads it.
    fn field(&mut self, field: DefId) {
        self.named(field, None);
    }

    /// Records a construction of the struct or enum variant `built`, when a measure reads it.
    fn construct(&mut self, built: DefId) {
        if self.kept(built) {
            let item = self.facts.item(built);
            self.facts.built.constructions.push(item);
        }
    }

    /// Records a read of the field `field`: a use of it, and its read when a measure reads it.
    fn read(&mut self, field: DefId) {
        self.field(field);
        if self.kept(field) {
            let item = self.facts.item(field);
            self.facts.built.field_reads.push(item);
        }
    }

    /// Records a reference to `def_id`, through the trait's item `trait_item` for a call through a trait, when a measure reads it.
    fn named(&mut self, def_id: DefId, trait_item: Option<DefId>) {
        if !self.kept(def_id) && !trait_item.is_some_and(|item| self.kept(item)) {
            return;
        }
        let to = self.facts.item(def_id);
        let trait_item = trait_item.map(|item| self.facts.item(item));
        let reference = Reference { to, trait_item };
        self.facts.built.references.push(reference);
    }

    /// Whether a measure reads references to `def_id`: a checkout item of another crate, or one reachable from outside its crate.
    fn kept(&mut self, def_id: DefId) -> bool {
        if !self.facts.is_checkout(def_id.krate) {
            return false;
        }
        match def_id.as_local() {
            None => true,
            Some(local) => self
                .tcx()
                .effective_visibilities(())
                .is_public_at_level(local, Level::ReachableThroughImplTrait),
        }
    }

    /// A name, written as `name`, resolved by type: the item, and for a call through a trait the impl's item that runs.
    fn resolved(&mut self, id: HirId, def_id: DefId, name: Ident) {
        let tcx = self.tcx();
        if tcx.trait_of_assoc(def_id).is_none() {
            self.reference(def_id, name, None);
            return;
        }
        let ran = self.typeck_of(id).and_then(|typeck| {
            let args = tcx.erase_and_anonymize_regions(typeck.node_args(id));
            let env = ty::TypingEnv::post_analysis(tcx, id.owner.to_def_id());
            Instance::try_resolve(tcx, env, def_id, args).ok().flatten()
        });
        match ran.map(|instance| instance.def_id()) {
            Some(impl_item) if impl_item != def_id => {
                self.reference(impl_item, name, Some(def_id));
            }
            _ => self.reference(def_id, name, None),
        }
    }

    fn res(&mut self, res: Res, name: Ident) {
        if let Res::Def(_, def_id) = res {
            self.reference(def_id, name, None);
        }
    }

    /// The `allow` and `expect` attributes on `id`.
    fn switch_offs(&mut self, id: HirId) {
        for attr in compat::switch_offs(self.tcx(), id) {
            if !self.seen_attrs.insert(attr.span) {
                continue;
            }
            let site = self.site(attr.span, &attr.written);
            self.facts.switch_off(&site, attr.lints);
        }
    }

    /// Each macro call `span` came from, once per call: a use of a `clippy.toml` macro, or a `panic!`.
    fn macro_calls(&mut self, span: Span) {
        let mut ctxt = span.ctxt();
        while !ctxt.is_root() {
            let expansion: ExpnId = ctxt.outer_expn();
            if !self.seen_expansions.insert(expansion) {
                return;
            }
            let data = expansion.expn_data();
            if let Some(def_id) = data.macro_def_id {
                self.macro_call(def_id, &data);
            }
            ctxt = data.call_site.ctxt();
        }
    }

    /// A call of the macro `def_id`, which `data` expands.
    fn macro_call(&mut self, def_id: DefId, data: &ExpnData) {
        let entries: Vec<(DisallowedList, DefPath)> = (self.facts.lists.disallowed(def_id).iter())
            .filter(|(list, _)| *list == DisallowedList::Macros)
            .cloned()
            .collect();
        let panic = self.facts.lists.is_panic(def_id);
        if entries.is_empty() && !panic {
            return;
        }
        let written = call_path(data);
        let site = self.site(data.call_site, written.as_slice());
        for (list, entry) in entries {
            self.facts.disallowed_use(&site, list, entry);
        }
        if panic {
            self.facts.panic(&site, PanicKind::Panic);
        }
    }

    /// The checkout enum whose variant or constant `res` names.
    fn enum_of(&mut self, res: Res) -> Option<DefId> {
        let tcx = self.tcx();
        let enum_id = match res {
            Res::Def(DefKind::Variant, variant) => tcx.parent(variant),
            Res::Def(DefKind::Ctor(CtorOf::Variant, _), ctor) => tcx.parent(tcx.parent(ctor)),
            Res::Def(def_const!() | def_assoc_const!(), constant) => {
                let ty = tcx
                    .type_of(constant)
                    .instantiate_identity()
                    .skip_normalization();
                ty.ty_adt_def().filter(|adt| adt.is_enum())?.did()
            }
            _ => return None,
        };
        self.facts.is_checkout(enum_id.krate).then_some(enum_id)
    }

    /// The checkout enums whose variants `pat` names at any depth.
    fn pattern_enums(&mut self, pat: &'tcx Pat<'tcx>, found: &mut Vec<DefId>) {
        let Some(typeck) = self.typeck_of(pat.hir_id) else {
            return;
        };
        let mut named = Vec::new();
        pat.walk_always(|pat| match &pat.kind {
            PatKind::Struct(qpath, ..) | PatKind::TupleStruct(qpath, ..) => {
                named.push(typeck.qpath_res(qpath, pat.hir_id));
            }
            PatKind::Expr(expr) => {
                if let PatExprKind::Path(qpath) = &expr.kind {
                    named.push(typeck.qpath_res(qpath, expr.hir_id));
                }
            }
            _ => {}
        });
        for res in named {
            if let Some(found_enum) = self.enum_of(res)
                && !found.contains(&found_enum)
            {
                found.push(found_enum);
            }
        }
    }

    /// The checkout enums whose variants the expression `expr` names at any depth.
    fn operand_enums(&mut self, expr: &'tcx Expr<'tcx>, found: &mut Vec<DefId>) {
        let Some(typeck) = self.typeck_of(expr.hir_id) else {
            return;
        };
        let mut operands = Operands {
            typeck,
            named: Vec::new(),
        };
        operands.visit_expr(expr);
        for res in operands.named {
            if let Some(found_enum) = self.enum_of(res)
                && !found.contains(&found_enum)
            {
                found.push(found_enum);
            }
        }
    }

    /// Records a site at `span`, written with `written`, naming `enums`, with the catch-all arms at `catch_alls`, a whole match when `whole`.
    fn enum_site(
        &mut self,
        span: Span,
        written: &[Token],
        enums: &[DefId],
        (catch_alls, whole): (&[Span], bool),
    ) {
        if enums.is_empty() {
            return;
        }
        let enums: Vec<ItemRef> = enums.iter().map(|id| self.facts.item(*id)).collect();
        let catch_alls: Vec<Pos> = (catch_alls.iter())
            .filter_map(|arm| self.facts.place(*arm))
            .collect();
        let site = self.site(span, written);
        self.facts.enum_site(&site, enums, catch_alls, whole);
    }

    /// A `match`: by hand, or the `match` that `matches!`, `assert_eq!` or `assert_ne!` makes.
    fn match_site(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        scrutinee: &'tcx Expr<'tcx>,
        arms: &'tcx [Arm<'tcx>],
    ) {
        let made_by: Option<(SiteMacro, ExpnData)> = expr
            .span
            .from_expansion()
            .then(|| {
                let data = expr.span.ctxt().outer_expn_data();
                let site = self.facts.lists.site_macro(data.macro_def_id?)?;
                Some((site, data))
            })
            .flatten();
        let mut enums = Vec::new();
        let mut catch_alls = Vec::new();
        match made_by.as_ref().map(|(site, _)| *site) {
            Some(SiteMacro::Assert) => self.operand_enums(scrutinee, &mut enums),
            Some(SiteMacro::Matches) => {
                for arm in arms {
                    self.pattern_enums(arm.pat, &mut enums);
                }
            }
            None => {
                for arm in arms {
                    self.pattern_enums(arm.pat, &mut enums);
                    if arm.guard.is_none() && items::catch_all(arm.pat) {
                        catch_alls.push(arm.pat.span);
                    }
                }
            }
        }
        // A site macro's match is written by the call of the macro; any other by its `match`.
        let (span, written) = match &made_by {
            Some((_, data)) => (data.call_site, call_path(data)),
            None => (expr.span, Some(keyword(expr.span, kw::Match))),
        };
        // A whole match is one written as a `match` of a value of the one enum it names, with no catch-all arm.
        let whole = made_by.is_none()
            && catch_alls.is_empty()
            && matches!(enums.as_slice(), [only] if self.typeck_of(scrutinee.hir_id).is_some_and(|typeck| {
                let scrutinee_ty = typeck.expr_ty_adjusted(scrutinee).peel_refs();
                scrutinee_ty.ty_adt_def().is_some_and(|adt| adt.did() == *only)
            }));
        self.enum_site(span, written.as_slice(), &enums, (&catch_alls, whole));
    }

    /// Notes each trait that the arms of the `match` on `scrutinee` call different methods of, when it matches an enum of the crate, for the function the walk is inside. A trait any of whose calls in the arms passes more than the bindings of its arm or of an arm of a match around it, or borrows, derefs or clones of them, beside the receiver, is the owner computing over a domain and is left out.
    fn dispatch(
        &mut self,
        typeck: &'tcx TypeckResults<'tcx>,
        scrutinee: &Expr<'tcx>,
        arms: &'tcx [Arm<'tcx>],
    ) {
        let tcx = self.tcx();
        if !own_enum(typeck, scrutinee) {
            return;
        }
        let per_arm: Vec<Vec<(DefId, DefId, bool)>> = (arms.iter())
            .map(|arm| {
                // The bindings of the arm, and of the arms of any match around it.
                let mut bound = items::bindings(Some(arm.pat));
                for (_, node) in tcx.hir_parent_iter(arm.hir_id) {
                    if let Node::Arm(outer) = node {
                        bound.extend(items::bindings(Some(outer.pat)));
                    }
                }
                let mut calls = Calls {
                    tcx,
                    typeck,
                    bound,
                    found: Vec::new(),
                };
                calls.visit_expr(arm.body);
                calls.found
            })
            .collect();
        let mut traits: Vec<DefId> = Vec::new();
        for (owner, ..) in per_arm.iter().flatten() {
            if !traits.contains(owner) {
                traits.push(*owner);
            }
        }
        for owner in traits {
            let Some(local) = owner.as_local() else {
                continue;
            };
            if (per_arm.iter().flatten()).any(|(of, _, plain)| *of == owner && !plain) {
                if !self.domains.contains(&owner) {
                    self.domains.push(owner);
                }
                continue;
            }
            let methods = (tcx.associated_items(owner).in_definition_order())
                .filter(|item| item.is_fn())
                .count();
            let called: Vec<Vec<DefId>> = (per_arm.iter())
                .map(|calls| {
                    (calls.iter())
                        .filter(|(of, ..)| *of == owner)
                        .map(|(_, method, _)| *method)
                        .collect()
                })
                .collect();
            let different = called.iter().enumerate().any(|(at, one)| {
                (called.iter().enumerate()).any(|(other_at, other)| {
                    at != other_at
                        && one.iter().any(|m| !other.contains(m))
                        && other.iter().any(|n| !one.contains(n))
                })
            });
            if !different || methods < 2 || !items::nameable(tcx, local) {
                continue;
            }
            let Some(span) = self.facts.item_lines(self.item) else {
                continue;
            };
            match self.dispatches.iter_mut().find(|(held, _)| *held == owner) {
                Some((_, spans)) if spans.contains(&span) => {}
                Some((_, spans)) => spans.push(span),
                None => self.dispatches.push((owner, vec![span])),
            }
        }
    }

    /// Records each trait noted by [`Walker::dispatch`].
    fn cases_traits(&mut self) {
        let tcx = self.tcx();
        for (owner, dispatch) in std::mem::take(&mut self.dispatches) {
            // A trait any of whose dispatching calls, in any match of the crate, passes a computed value is a domain.
            if self.domains.contains(&owner) {
                continue;
            }
            let Some(span) = tcx.def_ident_span(owner) else {
                continue;
            };
            // The trait is written with its name.
            let written = [Token {
                at: span,
                text: tcx.item_name(owner),
            }];
            let item = self.facts.item(owner);
            let site = Site {
                owner,
                span,
                written: &written,
            };
            self.facts.cases_trait(&site, item, dispatch);
        }
    }

    /// The struct shaped as an id that another crate of the checkout defines, which `ty` is behind any references.
    fn foreign_id(&mut self, ty: Ty<'tcx>) -> Option<DefId> {
        let adt = ty.peel_refs().ty_adt_def()?;
        let did = adt.did();
        let foreign = !did.is_local() && self.facts.is_checkout(did.krate);
        (foreign && items::id_shaped(self.tcx(), adt)).then_some(did)
    }

    /// Records a use at `span`, written with `written`, of a value of `ty` when it is another crate's struct shaped as an id.
    fn id_use(&mut self, ty: Ty<'tcx>, span: Span, written: &[Token]) {
        if let Some(id) = self.foreign_id(ty) {
            let site = self.site(span, written);
            self.facts.id_use(&site, id);
        }
    }

    /// Records a call of `callee`, written as `name`, for each of `args` that is a struct shaped as an id of the crate that defines `callee`.
    fn lookup<'e>(
        &mut self,
        typeck: &TypeckResults<'tcx>,
        callee: DefId,
        name: Ident,
        args: impl Iterator<Item = &'e Expr<'tcx>>,
    ) where
        'tcx: 'e,
    {
        let written = [Token {
            at: name.span,
            text: name.name,
        }];
        for arg in args {
            if let Some(id) = self.foreign_id(typeck.expr_ty_adjusted(arg))
                && id.krate == callee.krate
            {
                let site = self.site(name.span, &written);
                self.facts.id_use(&site, id);
            }
        }
    }

    /// A call `expr` of `callee` with `args`: a tuple constructor's copies of fields, or a function's lookups by id.
    fn call(
        &mut self,
        typeck: &TypeckResults<'tcx>,
        expr: &Expr<'tcx>,
        callee: &Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) {
        let (ty::FnDef(function, _), ExprKind::Path(qpath)) =
            (typeck.expr_ty(callee).kind(), &callee.kind)
        else {
            return;
        };
        let Some(name) = last_name(qpath) else {
            return;
        };
        if let DefKind::Ctor(_, CtorKind::Fn) = self.tcx().def_kind(*function) {
            if let Some(adt) = typeck.expr_ty(expr).ty_adt_def() {
                let variant = adt.variant_with_ctor_id(*function);
                let filled = (variant.fields.iter().map(|field| field.name)).zip(args);
                self.field_copies(typeck, (expr.span, name), variant, filled);
            }
        } else {
            self.lookup(typeck, *function, name, args.iter());
        }
    }

    /// An index `expr` by `index`, whose brackets are at `brackets`: a key of the crate's own id, or a use of another crate's.
    fn index(
        &mut self,
        typeck: &TypeckResults<'tcx>,
        expr: &Expr<'tcx>,
        index: &Expr<'tcx>,
        brackets: Span,
    ) {
        // The crate's own id indexes through its field, perhaps cast to another integer.
        if let ExprKind::Field(base, _) = uncast(index).kind
            && let Some(key) = items::own_id(self.tcx(), typeck.expr_ty_adjusted(base))
        {
            self.facts.id_key(key);
        }
        let written = [keyword(brackets, Symbol::intern("["))];
        self.id_use(typeck.expr_ty_adjusted(index), expr.span, &written);
    }

    /// Records a struct or tuple pattern at `span`, written with `qpath`, of a value of `ty` when it binds or tests a field of another crate's struct shaped as an id.
    fn id_pattern(&mut self, ty: Ty<'tcx>, qpath: &QPath<'_>, span: Span, reads: bool) {
        if let (true, Some(name)) = (reads, last_name(qpath)) {
            let written = [Token {
                at: name.span,
                text: name.name,
            }];
            self.id_use(ty, span, &written);
        }
    }

    /// The field `value` reads, through `&`, `.clone()`, `.to_owned()` and `.into()`: `v.f` of a struct `v`, or a local bound from such a field.
    fn field_read(&self, typeck: &TypeckResults<'tcx>, value: &Expr<'_>) -> Option<FieldRead> {
        match value.kind {
            ExprKind::AddrOf(_, _, inner) => self.field_read(typeck, inner),
            ExprKind::MethodCall(segment, inner, [], _)
                if matches!(segment.ident.name.as_str(), "clone" | "to_owned" | "into") =>
            {
                self.field_read(typeck, inner)
            }
            ExprKind::Field(base, field) => {
                let adt = (typeck.expr_ty_adjusted(base).peel_refs().ty_adt_def())
                    .filter(|adt| adt.is_struct())?;
                Some((adt.did(), field.name))
            }
            _ => self.field_reads.get(&local(value)?).copied(),
        }
    }

    /// Records a literal at `span`, written with `name`, that fills fields of `variant` with values, when values of one other type give at least 3 of them, and three quarters of all its fields, from their same-named fields.
    fn field_copies<'e>(
        &mut self,
        typeck: &TypeckResults<'tcx>,
        (span, name): (Span, Ident),
        variant: &ty::VariantDef,
        filled: impl Iterator<Item = (Symbol, &'e Expr<'e>)>,
    ) {
        let mut reads: HashMap<DefId, usize> = HashMap::new();
        for (field, value) in filled {
            if let Some((from, read)) = self.field_read(typeck, value)
                && read == field
            {
                *reads.entry(from).or_default() += 1;
            }
        }
        let Some((from, copied)) = reads.into_iter().max_by_key(|(_, copied)| *copied) else {
            return;
        };
        if from == variant.def_id
            || copied < 3
            || copied * 4 < variant.fields.len() * 3
            || !self.facts.is_checkout(variant.def_id.krate)
        {
            return;
        }
        let written = [Token {
            at: name.span,
            text: name.name,
        }];
        let site = self.site(span, &written);
        let (from, to) = (self.facts.item(from), self.facts.item(variant.def_id));
        self.facts.field_copy(&site, from, to);
    }
}

/// The last name a path writes.
fn last_name(qpath: &QPath<'_>) -> Option<Ident> {
    match qpath {
        QPath::Resolved(_, path) => path.segments.last().map(|segment| segment.ident),
        QPath::TypeRelative(_, segment) => Some(segment.ident),
    }
}

/// `expr` without the `as` casts and parentheses around it.
fn uncast<'e>(expr: &'e Expr<'e>) -> &'e Expr<'e> {
    match expr.kind {
        ExprKind::Cast(inner, _) | ExprKind::DropTemps(inner) => uncast(inner),
        _ => expr,
    }
}

/// The local binding a path expression names.
fn local(expr: &Expr<'_>) -> Option<HirId> {
    match &expr.kind {
        ExprKind::Path(QPath::Resolved(None, path)) => match path.res {
            Res::Local(id) => Some(id),
            _ => None,
        },
        _ => None,
    }
}

/// The text `word` at the start of `span`, as a site's written token.
fn keyword(span: Span, word: Symbol) -> Token {
    Token {
        at: span.with_hi(span.lo() + BytePos::from_usize(word.as_str().len())),
        text: word,
    }
}

/// The path of the macro call that `data` expands, as the call writes it, at the call's start; none for an expansion that is no macro's.
fn call_path(data: &ExpnData) -> Option<Token> {
    // The expansion keeps the macro's path as the call wrote it.
    let ExpnKind::Macro(_, path) = data.kind else {
        return None;
    };
    Some(keyword(data.call_site, path))
}

/// Whether `scrutinee` is a value of an enum of the crate, behind any references.
fn own_enum<'tcx>(typeck: &TypeckResults<'tcx>, scrutinee: &Expr<'tcx>) -> bool {
    (typeck.expr_ty_adjusted(scrutinee).peel_refs().ty_adt_def())
        .is_some_and(|adt| adt.is_enum() && adt.did().is_local())
}

/// The methods of traits that an expression calls, each with its trait and whether the call passes nothing but the bindings of its arm or of an arm of a match around it, or borrows, derefs or clones of them, beside its receiver.
struct Calls<'tcx> {
    tcx: TyCtxt<'tcx>,
    typeck: &'tcx TypeckResults<'tcx>,
    /// The locals the arm's pattern binds, and those of the arms of any match around it.
    bound: HashSet<HirId>,
    found: Vec<(DefId, DefId, bool)>,
}

impl<'tcx> Calls<'tcx> {
    /// Whether the method call `expr` is `Clone::clone`.
    fn is_clone(&self, expr: &Expr<'tcx>) -> bool {
        let clone_trait = self.tcx.lang_items().clone_trait();
        (self.typeck.type_dependent_def_id(expr.hir_id))
            .and_then(|method| self.tcx.trait_of_assoc(method))
            == clone_trait
    }

    /// Whether `expr` is a binding of the arm's pattern or of an arm around it, or a borrow, deref or clone of one.
    fn only_bindings(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let expr = items::peel(expr);
        match expr.kind {
            ExprKind::Path(QPath::Resolved(None, path)) => {
                matches!(path.res, Res::Local(id) if self.bound.contains(&id))
            }
            ExprKind::MethodCall(_, inner, [], _) if self.is_clone(expr) => {
                self.only_bindings(inner)
            }
            _ => false,
        }
    }
}

impl<'tcx> Visitor<'tcx> for Calls<'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        match expr.kind {
            // A match over an enum of the crate inside an arm dispatches on its own, its scrutinee aside.
            ExprKind::Match(scrutinee, _, MatchSource::Normal)
                if own_enum(self.typeck, scrutinee) =>
            {
                self.visit_expr(scrutinee);
                return;
            }
            _ => {}
        }
        // The method called and the arguments beside its receiver, if any.
        let call: Option<(DefId, &'tcx [Expr<'tcx>])> = match expr.kind {
            ExprKind::MethodCall(_, _, args, _) => {
                (self.typeck.type_dependent_def_id(expr.hir_id)).map(|method| (method, args))
            }
            ExprKind::Call(callee, args) => match callee.kind {
                ExprKind::Path(qpath) => match self.typeck.qpath_res(&qpath, callee.hir_id) {
                    Res::Def(DefKind::AssocFn, method) => {
                        let receiver = usize::from(self.tcx.associated_item(method).is_method());
                        Some((method, args.get(receiver..).unwrap_or_default()))
                    }
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        if let Some((method, args)) = call
            && let Some(owner) = self.tcx.trait_of_assoc(method)
        {
            let plain = args.iter().all(|arg| self.only_bindings(arg));
            self.found.push((owner, method, plain));
        }
        intravisit::walk_expr(self, expr);
    }
}

/// The names of variants and constants in an operand.
struct Operands<'tcx> {
    typeck: &'tcx TypeckResults<'tcx>,
    named: Vec<Res>,
}

/// An operand is walked through the values it builds: constructors, tuples, arrays, references and derefs; a call or a method's result is a value the operand does not name.
impl<'tcx> Visitor<'tcx> for Operands<'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        match &expr.kind {
            ExprKind::Path(qpath) => self.named.push(self.typeck.qpath_res(qpath, expr.hir_id)),
            ExprKind::Struct(qpath, fields, _) => {
                self.named.push(self.typeck.qpath_res(qpath, expr.hir_id));
                for field in *fields {
                    self.visit_expr(field.expr);
                }
            }
            ExprKind::Call(callee, args) => {
                if let ExprKind::Path(qpath) = &callee.kind
                    && let res @ Res::Def(DefKind::Ctor(..), _) =
                        self.typeck.qpath_res(qpath, callee.hir_id)
                {
                    self.named.push(res);
                    for arg in *args {
                        self.visit_expr(arg);
                    }
                }
            }
            ExprKind::Tup(parts) | ExprKind::Array(parts) => {
                for part in *parts {
                    self.visit_expr(part);
                }
            }
            ExprKind::AddrOf(_, _, inner)
            | ExprKind::Unary(_, inner)
            | ExprKind::DropTemps(inner) => {
                self.visit_expr(inner);
            }
            _ => {}
        }
    }
}

impl<'tcx> Visitor<'tcx> for Walker<'_, 'tcx> {
    type NestedFilter = nested_filter::All;
    type MaybeTyCtxt = TyCtxt<'tcx>;

    fn maybe_tcx(&mut self) -> TyCtxt<'tcx> {
        self.facts.tcx
    }

    fn visit_id(&mut self, id: HirId) {
        self.switch_offs(id);
    }

    fn visit_nested_body(&mut self, id: BodyId) {
        let tcx = self.tcx();
        let old = self.typeck.replace(tcx.typeck_body(id));
        let body = tcx.hir_body(id);
        self.visit_body(body);
        self.typeck = old;
    }

    fn visit_item(&mut self, item: &'tcx Item<'tcx>) {
        self.in_item(item.owner_id.to_def_id(), |walker| {
            walker.macro_calls(item.span);
            let in_use = walker.in_use;
            walker.in_use = matches!(item.kind, ItemKind::Use(..));
            // The walk skips a list's prefix, whose segments still name modules.
            for segment in compat::list_prefixes(item) {
                walker.res(segment.res, segment.ident);
            }
            intravisit::walk_item(walker, item);
            walker.in_use = in_use;
        });
    }

    fn visit_impl_item(&mut self, item: &'tcx ImplItem<'tcx>) {
        self.in_item(item.owner_id.to_def_id(), |walker| {
            intravisit::walk_impl_item(walker, item);
        });
    }

    fn visit_trait_item(&mut self, item: &'tcx TraitItem<'tcx>) {
        self.in_item(item.owner_id.to_def_id(), |walker| {
            intravisit::walk_trait_item(walker, item);
        });
    }

    fn visit_path(&mut self, path: &Path<'tcx>, _id: HirId) {
        // The last segment names what the whole path resolves to, which a `use` path holds only on the path.
        if let Some((last, before)) = path.segments.split_last() {
            for segment in before {
                self.res(segment.res, segment.ident);
            }
            self.res(path.res, last.ident);
        }
        intravisit::walk_path(self, path);
    }

    fn visit_qpath(&mut self, qpath: &'tcx QPath<'tcx>, id: HirId, _span: Span) {
        if let QPath::TypeRelative(_, segment) = qpath
            && let Some((_, def_id)) = self
                .typeck_of(id)
                .and_then(|typeck| typeck.type_dependent_def(id))
        {
            self.resolved(id, def_id, segment.ident);
        }
        intravisit::walk_qpath(self, qpath, id);
    }

    fn visit_stmt(&mut self, stmt: &'tcx Stmt<'tcx>) {
        self.macro_calls(stmt.span);
        if let StmtKind::Let(LetStmt {
            pat,
            els: Some(_),
            span,
            ..
        }) = stmt.kind
        {
            let mut enums = Vec::new();
            self.pattern_enums(pat, &mut enums);
            self.enum_site(*span, &[keyword(*span, kw::Let)], &enums, (&[], false));
        }
        if let StmtKind::Let(LetStmt {
            pat,
            init: Some(init),
            ..
        }) = stmt.kind
            && let PatKind::Binding(_, id, name, None) = pat.kind
            && let Some(typeck) = self.typeck_of(init.hir_id)
            && let Some(read) = self.field_read(typeck, init)
            && read.1 == name.name
        {
            self.field_reads.insert(id, read);
        }
        intravisit::walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        self.macro_calls(expr.span);
        if let Some(typeck) = self.typeck_of(expr.hir_id) {
            match expr.kind {
                ExprKind::MethodCall(segment, receiver, args, _) => {
                    if let Some(def_id) = typeck.type_dependent_def_id(expr.hir_id) {
                        self.resolved(expr.hir_id, def_id, segment.ident);
                        let args = std::iter::once(receiver).chain(args);
                        self.lookup(typeck, def_id, segment.ident, args);
                    }
                }
                ExprKind::Field(base, name) => {
                    if let Some(adt) = typeck.expr_ty_adjusted(base).peel_refs().ty_adt_def()
                        && let Some(index) = typeck.opt_field_index(expr.hir_id)
                        && (adt.is_struct() || adt.is_union())
                    {
                        let field = adt.non_enum_variant().fields[index].did;
                        if self.assigned.contains(&expr.hir_id) {
                            self.field(field);
                        } else {
                            self.read(field);
                            let written = [Token {
                                at: name.span,
                                text: name.name,
                            }];
                            self.id_use(typeck.expr_ty_adjusted(base), name.span, &written);
                        }
                    }
                }
                ExprKind::Index(_, index, brackets) => self.index(typeck, expr, index, brackets),
                ExprKind::Assign(target, ..) => {
                    self.assigned.insert(target.hir_id);
                }
                ExprKind::Struct(qpath, fields, _) => {
                    let res = typeck.qpath_res(qpath, expr.hir_id);
                    if let Some(adt) = typeck.expr_ty(expr).ty_adt_def() {
                        let variant = adt.variant_of_res(res);
                        self.construct(variant.def_id);
                        for field in fields {
                            if let Some(index) = typeck.opt_field_index(field.hir_id) {
                                self.field(variant.fields[index].did);
                            }
                        }
                        if let Some(name) = last_name(qpath) {
                            let filled = fields.iter().map(|field| (field.ident.name, field.expr));
                            self.field_copies(typeck, (expr.span, name), variant, filled);
                        }
                    }
                }
                ExprKind::Call(callee, args) => self.call(typeck, expr, callee, args),
                ExprKind::Path(qpath) => {
                    // A tuple constructor or unit variant builds its struct or variant, which a call or a function that takes it as a value does too.
                    if let Res::Def(DefKind::Ctor(..), ctor) = typeck.qpath_res(&qpath, expr.hir_id)
                    {
                        let built = self.tcx().parent(ctor);
                        self.construct(built);
                    }
                    // A tuple constructor, called or passed as a function, builds every field.
                    if let ty::FnDef(ctor, _) = typeck.expr_ty(expr).kind()
                        && let DefKind::Ctor(of, CtorKind::Fn) = self.tcx().def_kind(*ctor)
                    {
                        let tcx = self.tcx();
                        let adt = match of {
                            CtorOf::Struct => tcx.adt_def(tcx.parent(*ctor)),
                            CtorOf::Variant => tcx.adt_def(tcx.parent(tcx.parent(*ctor))),
                        };
                        let fields: Vec<DefId> = (adt.variant_with_ctor_id(*ctor).fields.iter())
                            .map(|field| field.did)
                            .collect();
                        for field in fields {
                            self.field(field);
                        }
                    }
                }
                ExprKind::Match(scrutinee, arms, MatchSource::Normal) => {
                    self.match_site(expr, scrutinee, arms);
                    self.dispatch(typeck, scrutinee, arms);
                }
                ExprKind::Let(let_expr) => {
                    let mut enums = Vec::new();
                    self.pattern_enums(let_expr.pat, &mut enums);
                    let written = [keyword(expr.span, kw::Let)];
                    self.enum_site(expr.span, &written, &enums, (&[], false));
                }
                ExprKind::Binary(op, left, right) if op.node.is_comparison() => {
                    let written = Token {
                        at: op.span,
                        text: Symbol::intern(op.node.as_str()),
                    };
                    self.id_use(typeck.expr_ty_adjusted(left), expr.span, &[written]);
                    if matches!(op.node, BinOpKind::Eq | BinOpKind::Ne) {
                        let mut enums = Vec::new();
                        self.operand_enums(left, &mut enums);
                        self.operand_enums(right, &mut enums);
                        self.enum_site(expr.span, &[written], &enums, (&[], false));
                    }
                }
                _ => {}
            }
        }
        intravisit::walk_expr(self, expr);
    }

    fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
        if let Some(typeck) = self.typeck_of(pat.hir_id)
            && let Some(adt) = typeck.pat_ty(pat).ty_adt_def()
        {
            let ty = typeck.pat_ty(pat);
            match &pat.kind {
                PatKind::Struct(qpath, fields, _) => {
                    let reads =
                        (fields.iter()).any(|field| !matches!(field.pat.kind, PatKind::Wild));
                    self.id_pattern(ty, qpath, pat.span, reads);
                    let variant = adt.variant_of_res(typeck.qpath_res(qpath, pat.hir_id));
                    for field in *fields {
                        if let Some(index) = typeck.opt_field_index(field.hir_id) {
                            let did = variant.fields[index].did;
                            if matches!(field.pat.kind, PatKind::Wild) {
                                self.field(did);
                            } else {
                                self.read(did);
                            }
                        }
                        if let PatKind::Binding(_, id, name, None) = field.pat.kind
                            && name.name == field.ident.name
                        {
                            self.field_reads.insert(id, (variant.def_id, name.name));
                        }
                    }
                }
                PatKind::TupleStruct(qpath, parts, dots) => {
                    let reads = (parts.iter()).any(|part| !matches!(part.kind, PatKind::Wild));
                    self.id_pattern(ty, qpath, pat.span, reads);
                    let variant = adt.variant_of_res(typeck.qpath_res(qpath, pat.hir_id));
                    // The parts after a `..` stand for the last fields.
                    let skipped = variant.fields.len().saturating_sub(parts.len());
                    for at in 0..parts.len() {
                        let index = match dots.as_opt_usize() {
                            Some(dots) if at >= dots => at + skipped,
                            _ => at,
                        };
                        if let Some(field) = variant.fields.iter().nth(index) {
                            if matches!(parts[at].kind, PatKind::Wild) {
                                self.field(field.did);
                            } else {
                                self.read(field.did);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        intravisit::walk_pat(self, pat);
    }
}
