use std::collections::HashSet;

use trier_facts::LintName;

use crate::compat::ast::visit::{self, AssocCtxt, Visitor};
use crate::compat::ast::{AssocItem, AttrKind, Attribute, ForeignItem, Item, NodeId};
use crate::compat::hir::def_id::{CRATE_DEF_ID, LocalDefId};
use crate::compat::middle::ty::TyCtxt;
use crate::compat::span::{Span, sym};
use crate::facts::{Builder, Site, Token};

/// An `allow` or `expect` attribute.
pub(crate) struct SwitchOffAttr {
    /// The item it is on or in.
    owner: LocalDefId,
    span: Span,
    /// The attribute's name and each segment of each lint's path.
    written: Vec<Token>,
    /// Each lint it names. A word that is no lint's name names nothing rustc switches off.
    lints: Vec<LintName>,
}

/// Each `allow` and `expect` attribute of the crate, once. Lowering takes the tree, so this runs before it.
pub(crate) fn read(tcx: TyCtxt<'_>) -> Vec<SwitchOffAttr> {
    let (resolver, krate) = tcx.resolver_for_lowering();
    let resolver = resolver.borrow();
    let mut reader = Reader {
        owner_of: |id| resolver.owners.get(&id).map(|owner| owner.def_id),
        owner: CRATE_DEF_ID,
        seen: HashSet::new(),
        found: Vec::new(),
    };
    visit::walk_crate(&mut reader, &krate.borrow());
    reader.found
}

/// Records each of `attrs`.
pub(crate) fn record(facts: &mut Builder<'_>, attrs: Vec<SwitchOffAttr>) {
    for attr in attrs {
        let site = Site {
            owner: attr.owner.to_def_id(),
            span: attr.span,
            written: &attr.written,
        };
        facts.switch_off(&site, attr.lints);
    }
}

struct Reader<F> {
    /// The definition of the item at a node.
    owner_of: F,
    /// The item the walk is inside.
    owner: LocalDefId,
    /// The attributes read, by their span, which an item and a derive's impl of it share.
    seen: HashSet<Span>,
    found: Vec<SwitchOffAttr>,
}

impl<F: Fn(NodeId) -> Option<LocalDefId>> Reader<F> {
    /// Walks the item at `id` with `walk`.
    fn in_item(&mut self, id: NodeId, walk: impl FnOnce(&mut Self)) {
        let outer = self.owner;
        self.owner = (self.owner_of)(id).unwrap_or(outer);
        walk(self);
        self.owner = outer;
    }
}

impl<'ast, F: Fn(NodeId) -> Option<LocalDefId>> Visitor<'ast> for Reader<F> {
    fn visit_item(&mut self, item: &'ast Item) {
        self.in_item(item.id, |reader| visit::walk_item(reader, item));
    }

    fn visit_foreign_item(&mut self, item: &'ast ForeignItem) {
        self.in_item(item.id, |reader| visit::walk_item(reader, item));
    }

    fn visit_assoc_item(&mut self, item: &'ast AssocItem, ctxt: AssocCtxt) {
        self.in_item(item.id, |reader| {
            visit::walk_assoc_item(reader, item, ctxt);
        });
    }

    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        let name = [sym::expect, sym::allow]
            .into_iter()
            .find(|name| attr.has_name(*name));
        let (Some(name), Some(listed), AttrKind::Normal(normal)) =
            (name, attr.meta_item_list(), &attr.kind)
        else {
            return;
        };
        if !self.seen.insert(attr.span) {
            return;
        }
        let words: Vec<_> = (listed.iter())
            .filter_map(|inner| inner.meta_item())
            .filter(|item| item.is_word())
            .collect();
        let written = std::iter::once(Token {
            at: normal.item.path.span,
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
        self.found.push(SwitchOffAttr {
            owner: self.owner,
            span: attr.span,
            written,
            lints,
        });
    }
}
