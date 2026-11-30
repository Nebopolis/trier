use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use trier_facts::{CrateName, PartKind};

use super::facts::{Compiled, Gathered};
use super::measures::{matches_outside, parts_of};

/// The uses outside tests that a crate makes of the checkout's items from other crates, by kind.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Uses {
    /// Calls of an inherent method that takes `self` and does more than return a field.
    methods: u32,
    /// Reads of a public field.
    fields: u32,
    /// Calls of an inherent method that only returns a field.
    getters: u32,
    /// Matches, `if let`s and comparisons over another crate's variants.
    matches: u32,
    /// Struct literals, tuple constructors and unit variants of another crate's struct or variant.
    constructions: u32,
}

impl Uses {
    fn total(&self) -> u32 {
        self.methods + self.fields + self.getters + self.matches + self.constructions
    }

    fn add(&mut self, other: &Uses) {
        self.methods += other.methods;
        self.fields += other.fields;
        self.getters += other.getters;
        self.matches += other.matches;
        self.constructions += other.constructions;
    }
}

/// The uses of a crate, or of the checkout, and the share of them that are method calls: none when there are no uses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Share {
    #[serde(flatten)]
    uses: Uses,
    /// Method calls over all uses, to three decimals.
    share: Option<f64>,
}

impl Share {
    fn of(uses: Uses) -> Share {
        let total = uses.total();
        let share = (total > 0)
            .then(|| (f64::from(uses.methods) / f64::from(total) * 1000.0).round() / 1000.0);
        Share { uses, share }
    }

    /// Method calls over all uses, to three decimals; none when there are no uses.
    #[must_use]
    pub fn share(&self) -> Option<f64> {
        self.share
    }

    /// The share and the uses it comes from, in one line.
    #[must_use]
    pub fn summary(&self) -> String {
        let total = self.uses.total();
        match self.share {
            Some(share) => format!(
                "{share:.3} ({} method calls of {total} uses: {} fields, {} getters, {} matches, {} constructions)",
                self.uses.methods,
                self.uses.fields,
                self.uses.getters,
                self.uses.matches,
                self.uses.constructions
            ),
            None => "no uses".to_owned(),
        }
    }
}

/// The answer share at crate edges, for the checkout and for each crate that has a use. A trend: no measure counts it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerShare {
    checkout: Share,
    #[serde(rename = "crate")]
    crates: BTreeMap<CrateName, Share>,
}

impl AnswerShare {
    /// The checkout's share and the uses it comes from, in one line.
    #[must_use]
    pub fn summary(&self) -> String {
        self.checkout.summary()
    }

    /// Each crate's share, for each crate that has a use.
    #[must_use]
    pub fn crates(&self) -> &BTreeMap<CrateName, Share> {
        &self.crates
    }

    /// The checkout's uses, then each crate's, as methods, fields, getters, matches and constructions, each with the name it is known by.
    pub(super) fn counts(&self) -> Vec<(String, [u32; 5])> {
        let counts = |uses: &Uses| {
            [
                uses.methods,
                uses.fields,
                uses.getters,
                uses.matches,
                uses.constructions,
            ]
        };
        std::iter::once(("checkout".to_owned(), counts(&self.checkout.uses)))
            .chain(
                (self.crates.iter()).map(|(krate, share)| (krate.to_string(), counts(&share.uses))),
            )
            .collect()
    }

    /// The uses outside tests, by the crate that makes them, of every checkout item from another crate: field reads and getter calls as `parts-read-outside` classifies them, matches as `enum-matches-outside-crate` and `whole-enum-matches-outside-crate` do together, and the method calls and constructions the driver records.
    pub(super) fn of(gathered: &Gathered) -> AnswerShare {
        let compiles = &gathered.compiles;
        let parts = parts_of(compiles);
        let mut per: BTreeMap<&CrateName, Uses> = BTreeMap::new();
        for compiled in compiles.iter().filter(|compiled| compiled.ships()) {
            let uses = per.entry(&compiled.krate).or_default();
            let facts = &compiled.facts;
            let foreign = |owner: &CrateName| *owner != compiled.krate;
            for item in &facts.field_reads {
                if let Some((owner, PartKind::Field)) = parts.get(item)
                    && foreign(owner)
                {
                    uses.fields += 1;
                }
            }
            for reference in &facts.references {
                match parts.get(&reference.to) {
                    Some((owner, PartKind::Getter)) if foreign(owner) => uses.getters += 1,
                    Some((owner, PartKind::Method)) if foreign(owner) => uses.methods += 1,
                    _ => {}
                }
            }
            for item in &facts.constructions {
                if foreign(item.krate()) {
                    uses.constructions += 1;
                }
            }
        }
        // A site that two compiles of one file hold counts once.
        let sites: BTreeSet<_> = matches_outside(compiles, Compiled::ships, |_| true)
            .into_iter()
            .map(|outside| (&outside.site.at, outside.item, outside.krate))
            .collect();
        for (_, _, krate) in sites {
            per.entry(krate).or_default().matches += 1;
        }
        let mut checkout = Uses::default();
        let crates = (per.into_iter())
            .filter(|(_, uses)| uses.total() > 0)
            .map(|(krate, uses)| {
                checkout.add(&uses);
                (krate.clone(), Share::of(uses))
            })
            .collect();
        AnswerShare {
            checkout: Share::of(checkout),
            crates,
        }
    }
}
