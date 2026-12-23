use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use trier_facts::{
    Author, CasesTrait, Compile, Constructor, CrateFacts, CrateName, DefPath, DisallowedList,
    DisallowedUse, Enum, EnumSite, ErrorImpl, FieldCopy, ForeignImpl, Forward, Global, IdUse,
    ItemRef, LintName, Name, Origin, Panic, PanicKind, Pos, Reexport, RestatingAnswer, Segment,
    Stripped, SwitchOff, TraitImpl, Wrapper,
};

use crate::compat::hir::ItemKind;
use crate::compat::hir::def::DefKind;
use crate::compat::hir::def_id::{CrateNum, DefId};
use crate::compat::hir::definitions::DefPathData;
use crate::compat::middle::ty::TyCtxt;
use crate::compat::span::hygiene::{ExpnData, ExpnKind, MacroKind};
use crate::compat::span::{ExpnId, FileName, RemapPathScopeComponents, SourceFile, Span, Symbol};
use crate::compat::with_forced_trimmed_paths;
use crate::lists::Lists;

/// A token as the site writes it: its place, and its text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Token {
    pub(crate) at: Span,
    pub(crate) text: Symbol,
}

/// A site to record: the item it is in, its place, and the tokens it is written with.
#[derive(Debug)]
pub(crate) struct Site<'w> {
    pub(crate) owner: DefId,
    pub(crate) span: Span,
    pub(crate) written: &'w [Token],
}

/// The facts of one compile as they are gathered.
pub(crate) struct Builder<'tcx> {
    pub(crate) tcx: TyCtxt<'tcx>,
    /// The lists the driver follows.
    pub(crate) lists: Lists,
    root: PathBuf,
    /// Each source file seen, by its address in the source map, and its place in the checkout when it has one.
    file_index: HashMap<usize, Option<PathBuf>>,
    checkout: HashMap<CrateNum, bool>,
    /// The facts gathered so far.
    pub(crate) built: CrateFacts,
}

impl<'tcx> Builder<'tcx> {
    pub(crate) fn new(tcx: TyCtxt<'tcx>, root: &Path, lists: Lists) -> Self {
        let built = CrateFacts {
            compile: if tcx.sess.is_test_crate() {
                Compile::Test
            } else {
                Compile::Prod
            },
            enums: Vec::new(),
            public: Vec::new(),
            public_types: Vec::new(),
            parts: Vec::new(),
            field_reads: Vec::new(),
            constructions: Vec::new(),
            references: Vec::new(),
            implemented: Vec::new(),
            switch_offs: Vec::new(),
            disallowed: Vec::new(),
            panics: Vec::new(),
            raw_types: Vec::new(),
            enum_sites: Vec::new(),
            field_copies: Vec::new(),
            globals: Vec::new(),
            error_impls: Vec::new(),
            reexports: Vec::new(),
            stripped: Vec::new(),
            traits: lists.traits_seen(),
            trait_impls: Vec::new(),
            ids: Vec::new(),
            id_uses: Vec::new(),
            foreign_impls: Vec::new(),
            forwards: Vec::new(),
            constructors: Vec::new(),
            restating_answers: Vec::new(),
            wrappers: Vec::new(),
            cases_traits: Vec::new(),
            files: Vec::new(),
        };
        Builder {
            tcx,
            lists,
            root: root.to_path_buf(),
            file_index: HashMap::new(),
            checkout: HashMap::new(),
            built,
        }
    }

    /// The checkout's file `file` is, none for a file outside the checkout.
    fn file(&mut self, file: &Arc<SourceFile>) -> Option<PathBuf> {
        let key = Arc::as_ptr(file) as usize;
        if let Some(found) = self.file_index.get(&key) {
            return found.clone();
        }
        let found = match &file.name {
            FileName::Real(real) => {
                let (dir, name) = real.embeddable_name(RemapPathScopeComponents::DIAGNOSTICS);
                let full = dir.join(name);
                trier_facts::in_checkout(&self.root, &full).map(Path::to_path_buf)
            }
            _ => None,
        };
        self.file_index.insert(key, found.clone());
        found
    }

    /// The place `span` starts in the checkout: the span itself when its file is in the checkout, else the first macro call it came from that is.
    pub(crate) fn place(&mut self, span: Span) -> Option<Pos> {
        self.placed(span).map(|(at, _)| at)
    }

    /// The place `span` starts in the checkout, as [`Builder::place`] gives it, with the span of the checkout's file that holds it.
    fn placed(&mut self, span: Span) -> Option<(Pos, Span)> {
        let mut span = span;
        loop {
            let source_map = self.tcx.sess.source_map();
            let loc = source_map.lookup_char_pos(span.lo());
            if let Some(file) = self.file(&loc.file) {
                let at = Pos {
                    file,
                    line: u32::try_from(loc.line).unwrap_or(u32::MAX),
                    col: u32::try_from(loc.col.0 + 1).unwrap_or(u32::MAX),
                };
                return Some((at, span));
            }
            if !span.from_expansion() {
                return None;
            }
            span = span.parent_callsite()?;
        }
    }

    /// Whether `krate`'s sources are in the checkout.
    pub(crate) fn is_checkout(&mut self, krate: CrateNum) -> bool {
        if let Some(found) = self.checkout.get(&krate) {
            return *found;
        }
        let span = self.tcx.def_span(krate.as_def_id());
        let file = self.tcx.sess.source_map().lookup_source_file(span.lo());
        let found = self.file(&file).is_some();
        self.checkout.insert(krate, found);
        found
    }

    /// `def_id` as the facts name it: a checkout item by its crate, path and name's place, any other by its crate and path.
    pub(crate) fn item(&mut self, def_id: DefId) -> ItemRef {
        let def_id = self.named(def_id);
        let krate = CrateName::from(self.tcx.crate_name(def_id.krate).as_str());
        let path = self.path(def_id);
        if self.is_checkout(def_id.krate) {
            let span = self
                .tcx
                .def_ident_span(def_id)
                .unwrap_or_else(|| self.tcx.def_span(def_id));
            if let Some(at) = self.place(span) {
                return ItemRef::Checkout { krate, path, at };
            }
        }
        ItemRef::External { krate, path }
    }

    /// The item a constructor makes, which a name of the constructor names.
    pub(crate) fn named(&self, def_id: DefId) -> DefId {
        match self.tcx.def_kind(def_id) {
            DefKind::Ctor(..) => self.tcx.parent(def_id),
            _ => def_id,
        }
    }

    /// `def_id`'s path in its crate as the compiler defines it, with no re-export: each segment, an impl named by its self type and trait.
    fn path(&self, def_id: DefId) -> DefPath {
        let tcx = self.tcx;
        let mut segments = Vec::new();
        let mut at = def_id;
        loop {
            let key = tcx.def_key(at);
            let segment = match key.disambiguated_data.data {
                DefPathData::CrateRoot => break,
                DefPathData::Impl => {
                    let self_ty = tcx.type_of(at).skip_binder();
                    let of = self_ty.ty_adt_def().map_or_else(
                        || with_forced_trimmed_paths!(self_ty.to_string()),
                        |adt| tcx.item_name(adt.did()).to_string(),
                    );
                    Segment::Impl {
                        of: Name::from(of.as_str()),
                        implements: tcx.impl_opt_trait_ref(at).map(|trait_ref| {
                            Name::from(tcx.item_name(trait_ref.skip_binder().def_id).as_str())
                        }),
                    }
                }
                _ => Segment::Name(Name::from(
                    key.disambiguated_data.as_sym(true).to_string().as_str(),
                )),
            };
            segments.push(segment);
            match key.parent {
                Some(parent) => {
                    at = DefId {
                        krate: at.krate,
                        index: parent,
                    };
                }
                None => break,
            }
        }
        segments.into_iter().rev().collect()
    }

    /// Records an `allow` or `expect` attribute at `site` that names `lints`.
    pub(crate) fn switch_off(&mut self, site: &Site<'_>, lints: Vec<LintName>) {
        if let Some((at, origin)) = self.located(site) {
            self.built.switch_offs.push(SwitchOff { at, lints, origin });
        }
    }

    /// Records a use at `site` of the entry `entry` of `list`, with the place of each macro call its expansion is in, one per call. The compiler's recursion limit bounds the calls.
    pub(crate) fn disallowed_use(&mut self, site: &Site<'_>, list: DisallowedList, entry: DefPath) {
        if let Some((at, origin)) = self.located(site) {
            let mut expansion = Vec::new();
            let mut span = site.span;
            while span.from_expansion() {
                span = span.ctxt().outer_expn_data().call_site;
                expansion.extend(self.place(span));
            }
            self.built.disallowed.push(DisallowedUse {
                list,
                entry,
                at,
                expansion,
                origin,
            });
        }
    }

    /// Records a call at `site` that panics as `kind` says.
    pub(crate) fn panic(&mut self, site: &Site<'_>, kind: PanicKind) {
        if let Some((at, origin)) = self.located(site) {
            self.built.panics.push(Panic { kind, at, origin });
        }
    }

    /// Records a site naming the variants of `enums`, with the catch-all arms at `catch_alls`, a whole match when `whole`.
    pub(crate) fn enum_site(
        &mut self,
        site: &Site<'_>,
        enums: Vec<ItemRef>,
        catch_alls: Vec<Pos>,
        whole: bool,
    ) {
        if let Some((at, origin)) = self.located(site) {
            let within = self.path(site.owner);
            self.built.enum_sites.push(EnumSite {
                at,
                within,
                enums,
                catch_alls,
                whole,
                origin,
            });
        }
    }

    /// Records the enum `item`, written at `site`, whose variants are named `variants`.
    pub(crate) fn enumeration(&mut self, site: &Site<'_>, item: ItemRef, variants: Vec<Name>) {
        let origin = self.origin(site);
        if let Some(span) = self.item_lines(site.owner) {
            self.built.enums.push(Enum {
                item,
                span,
                variants,
                origin,
            });
        }
    }

    /// Records a literal at `site` that builds `to` from the same-named fields of a value of `from`.
    pub(crate) fn field_copy(&mut self, site: &Site<'_>, from: ItemRef, to: ItemRef) {
        if let Some((at, origin)) = self.located(site)
            && let Some(span) = self.lines(site.span)
        {
            self.built.field_copies.push(FieldCopy {
                at,
                span,
                from,
                to,
                origin,
            });
        }
    }

    /// Records an item at `site` that holds global state.
    pub(crate) fn global(&mut self, site: &Site<'_>) {
        if let Some((at, origin)) = self.located(site) {
            self.built.globals.push(Global { at, origin });
        }
    }

    /// Records a re-export at `site` of `item`, a second path to it when `second`.
    pub(crate) fn reexport(&mut self, site: &Site<'_>, item: Option<DefId>, second: bool) {
        if let Some((at, origin)) = self.located(site) {
            let item = item.map(|item| self.item(item));
            (self.built.reexports).push(Reexport {
                at,
                item,
                second,
                origin,
            });
        }
    }

    /// Records an item at `site` that `cfg` left out, inside the items named at `scopes`.
    pub(crate) fn stripped(&mut self, site: &Site<'_>, scopes: Vec<Pos>) {
        if let Some((at, origin)) = self.located(site) {
            (self.built.stripped).push(Stripped { at, scopes, origin });
        }
    }

    /// Records an impl of the trait `implements`, whose trait path is at `site`, with the listed path `named` that names it and the listed paths `under` that name its supertraits.
    pub(crate) fn trait_impl(
        &mut self,
        site: &Site<'_>,
        implements: ItemRef,
        named: Option<DefPath>,
        under: Vec<DefPath>,
    ) {
        if let Some((at, origin)) = self.located(site) {
            (self.built.trait_impls).push(TraitImpl {
                at,
                implements,
                named,
                under,
                origin,
            });
        }
    }

    /// Records an impl for `for_type` of `std::error::Error`, or of `Display` for an error type, whose trait path is at `site`.
    pub(crate) fn error_impl(&mut self, site: &Site<'_>, for_type: ItemRef) {
        if let Some((at, origin)) = self.located(site) {
            (self.built.error_impls).push(ErrorImpl {
                at,
                for_type,
                origin,
            });
        }
    }

    /// Records the crate's struct `key`, shaped as an id, as a key of its own tables.
    pub(crate) fn id_key(&mut self, key: DefId) {
        let key = self.item(key);
        self.built.ids.push(key);
    }

    /// Records a use at `site` of `id`, another crate's struct shaped as an id.
    pub(crate) fn id_use(&mut self, site: &Site<'_>, id: DefId) {
        if let Some((at, origin)) = self.located(site) {
            let id = self.item(id);
            self.built.id_uses.push(IdUse { at, id, origin });
        }
    }

    /// Records an impl of `implements`, another crate's trait whose trait path is at `site`, that restates a case in `restating` of the trait's `methods`.
    pub(crate) fn foreign_impl(
        &mut self,
        site: &Site<'_>,
        implements: ItemRef,
        methods: u32,
        restating: u32,
    ) {
        if let Some((at, origin)) = self.located(site)
            && let Some(span) = self.item_lines(site.owner)
        {
            // An impl a macro writes from a trait path given at its call spans that line alone, so the place and the lines name one file.
            let span = if span.file == at.file {
                span
            } else {
                trier_facts::Span {
                    file: at.file.clone(),
                    first: at.line,
                    last: at.line,
                }
            };
            let within = self.path(site.owner);
            (self.built.foreign_impls).push(ForeignImpl {
                at,
                within,
                span,
                implements,
                methods,
                restating,
                origin,
            });
        }
    }

    /// The lines `span` covers in the checkout, from the place [`Builder::place`] gives its start, by the same walk, to the line of its end in that file; none for a span outside the checkout.
    pub(crate) fn lines(&mut self, span: Span) -> Option<trier_facts::Span> {
        let (start, at) = self.placed(span)?;
        let end = self.tcx.sess.source_map().lookup_char_pos(at.hi());
        let same_file = self.file(&end.file).is_some_and(|file| file == start.file);
        let last = if same_file {
            u32::try_from(end.line).unwrap_or(u32::MAX).max(start.line)
        } else {
            start.line
        };
        Some(trier_facts::Span {
            file: start.file,
            first: start.line,
            last,
        })
    }

    /// The lines the local item `item` spans with its body, attributes and docs left out; none for an item outside the checkout. When its name is placed in another file than its body, as a macro that takes the name as an argument puts it, the line of its name alone, so a fact's place and its lines name one file.
    pub(crate) fn item_lines(&mut self, item: DefId) -> Option<trier_facts::Span> {
        let local = item.as_local()?;
        let span = self
            .tcx
            .hir_span_with_body(self.tcx.local_def_id_to_hir_id(local));
        let lines = self.lines(span)?;
        let named = self
            .tcx
            .def_ident_span(item)
            .and_then(|name| self.place(name));
        Some(match named {
            Some(at) if at.file != lines.file => trier_facts::Span {
                file: at.file,
                first: at.line,
                last: at.line,
            },
            _ => lines,
        })
    }

    /// Records the function `item`, whose item is at `site`, as a forward, around hidden parts when `hides`.
    pub(crate) fn forward(&mut self, site: &Site<'_>, item: ItemRef, hides: bool) {
        if let Some(span) = self.item_lines(site.owner) {
            let origin = self.origin(site);
            (self.built.forwards).push(Forward {
                item,
                span,
                hides,
                origin,
            });
        }
    }

    /// Records the function `item`, whose item is at `site`, as a constructor around hidden parts.
    pub(crate) fn constructor(&mut self, site: &Site<'_>, item: ItemRef) {
        if let Some(span) = self.item_lines(site.owner) {
            let origin = self.origin(site);
            (self.built.constructors).push(Constructor { item, span, origin });
        }
    }

    /// Records the function `item`, whose item is at `site`, as an answer that restates the cases of the hidden enum `matches`.
    pub(crate) fn restating_answer(&mut self, site: &Site<'_>, item: ItemRef, matches: ItemRef) {
        if let Some(span) = self.item_lines(site.owner) {
            let origin = self.origin(site);
            (self.built.restating_answers).push(RestatingAnswer {
                item,
                span,
                matches,
                origin,
            });
        }
    }

    /// Records the struct `item`, whose item is at `site`, as a wrapper of the hidden enum `wraps`, with each of its inherent methods that tests one variant of its field.
    pub(crate) fn wrapper(
        &mut self,
        site: &Site<'_>,
        item: ItemRef,
        wraps: ItemRef,
        tests: Vec<trier_facts::VariantTest>,
    ) {
        if let Some(span) = self.item_lines(site.owner) {
            let origin = self.origin(site);
            (self.built.wrappers).push(Wrapper {
                item,
                span,
                wraps,
                tests,
                origin,
            });
        }
    }

    /// Records the trait `item`, whose item is at `site`, as a cases trait, with the lines of each function that calls its methods from a match over one of the crate's enums, each call passing the bindings of its arm or of an arm of a match around it.
    pub(crate) fn cases_trait(
        &mut self,
        site: &Site<'_>,
        item: ItemRef,
        dispatch: Vec<trier_facts::Span>,
    ) {
        if let Some(span) = self.item_lines(site.owner) {
            let origin = self.origin(site);
            (self.built.cases_traits).push(CasesTrait {
                item,
                span,
                dispatch,
                origin,
            });
        }
    }

    /// Records each file of the checkout that holds a module or an item of the crate, so text a macro such as `include_str!` reads is no source file of it.
    pub(crate) fn files(&mut self) {
        let tcx = self.tcx;
        let root = tcx.hir_root_module().spans.inner_span;
        let spans = (tcx.hir_free_items()).map(|id| {
            let item = tcx.hir_item(id);
            match item.kind {
                ItemKind::Mod(_, module) => module.spans.inner_span,
                _ => item.span,
            }
        });
        let source_map = tcx.sess.source_map();
        for span in std::iter::once(root).chain(spans) {
            let file = source_map.lookup_source_file(span.lo());
            if !file.is_imported()
                && let Some(path) = self.file(&file)
                && !self.built.files.contains(&path)
            {
                self.built.files.push(path);
            }
        }
    }

    /// Where `site` is in the checkout and how it came to be compiled; none for a site outside the checkout.
    fn located(&mut self, site: &Site<'_>) -> Option<(Pos, Origin)> {
        let at = self.place(site.span)?;
        Some((at, self.origin(site)))
    }

    /// How `site` came to be compiled. A site in a macro's context is that macro's output. A site in the source's context is the source's when the source holds each written token's text at its place, else a proc macro placed it there, and [`Builder::maker`] names which.
    fn origin(&mut self, site: &Site<'_>) -> Origin {
        if site.span.from_expansion() {
            self.made(&site.span.ctxt().outer_expn_data())
        } else if site.written.iter().all(|token| self.holds(token)) {
            Origin::Source
        } else {
            self.maker(site.owner)
        }
    }

    /// The output at its own places of the expansion `data`.
    fn made(&mut self, data: &ExpnData) -> Origin {
        let author = match data.macro_def_id {
            Some(def) => self.author(def),
            None => Author::Outside,
        };
        match data.kind {
            ExpnKind::Macro(MacroKind::Derive, _) => Origin::Derive(author),
            ExpnKind::Macro(MacroKind::Attr, _) => Origin::Attr(author),
            ExpnKind::Macro(MacroKind::Bang, _) => Origin::Bang(author),
            ExpnKind::Desugaring(..) | ExpnKind::AstPass(_) | ExpnKind::Root => Origin::Desugaring,
        }
    }

    /// Whether the source holds `token`'s text at its place; a place whose text cannot be read is taken to hold it.
    fn holds(&self, token: &Token) -> bool {
        (self.tcx.sess.source_map().span_to_snippet(token.at))
            .map_or(true, |held| held == token.text.as_str())
    }

    /// The proc macro that placed code in the item `owner` on code of the source whose text is not the code's: any proc macro from outside the checkout among the expansions that defined `owner`, else one of the checkout's, else none that can be named.
    fn maker(&mut self, owner: DefId) -> Origin {
        let mut checkout_made = false;
        let mut expansion = self.tcx.expn_that_defined(owner);
        while expansion != ExpnId::root() {
            let data = expansion.expn_data();
            expansion = data.parent;
            // Only a proc macro gives its output the place of other code.
            let Some(def) = data
                .macro_def_id
                .filter(|def| !def.is_local() && self.tcx.crate_dep_kind(def.krate).macros_only())
            else {
                continue;
            };
            if !self.is_checkout(def.krate) {
                return Origin::Borrowed(Author::Outside);
            }
            checkout_made = true;
        }
        if checkout_made {
            Origin::Borrowed(Author::Checkout)
        } else {
            Origin::Unnamed
        }
    }

    /// Who defines the macro `def`.
    fn author(&mut self, def: DefId) -> Author {
        if self.is_checkout(def.krate) {
            Author::Checkout
        } else {
            Author::Outside
        }
    }
}
