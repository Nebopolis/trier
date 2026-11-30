//! The audit's checks, which a program with checks of its own holds as one of them, so its findings and the audit's read alike in one [`Report`](trier_run::report::Report).

use std::fmt;

use serde::{Serialize, Serializer};
use trier_facts::{DefPath, LintName};
use trier_run::report::Compiler;

use crate::count::measures::{Detail, Key, shown};

/// The path of the item that holds a site, which serializes as its `::`-joined text. Boxed, so a counted site stays small.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Holder(Box<DefPath>);

impl From<DefPath> for Holder {
    fn from(path: DefPath) -> Holder {
        Holder(Box::new(path))
    }
}

impl Serialize for Holder {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        shown(&*self.0, serializer)
    }
}

/// The check a finding of the audit comes from. It shows and serializes as the report form gives it, with its `check` tag.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Check(Kind);

/// The audit's checks.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(tag = "check")]
pub(crate) enum Kind {
    /// A compiler or clippy diagnostic.
    #[serde(rename = "compiler")]
    Compiler(Compiler),
    /// A site a measure counts: the count it adds to, and its detail when the measure's fact has one.
    #[serde(rename = "counted")]
    Counted {
        #[serde(flatten)]
        key: Key,
        #[serde(flatten)]
        detail: Option<Detail>,
        /// The path in the site's crate of the item that holds it or that it is, written as `a::b`; left out when the measure's facts name none.
        #[serde(skip_serializing_if = "Option::is_none")]
        within: Option<Holder>,
    },
    /// Where an audit took its lint levels or its disallowed lists from.
    #[serde(rename = "audit")]
    Audit,
}

impl From<Kind> for Check {
    fn from(kind: Kind) -> Check {
        Check(kind)
    }
}

impl From<Compiler> for Check {
    fn from(compiler: Compiler) -> Check {
        Check(Kind::Compiler(compiler))
    }
}

impl Check {
    /// The lint that fired, for a compiler diagnostic of a lint.
    #[must_use]
    pub fn lint(&self) -> Option<&LintName> {
        match &self.0 {
            Kind::Compiler(compiler) => compiler.lint(),
            Kind::Counted { .. } | Kind::Audit => None,
        }
    }

    /// The count it adds to, for a counted site.
    #[must_use]
    pub fn key(&self) -> Option<&Key> {
        match &self.0 {
            Kind::Counted { key, .. } => Some(key),
            Kind::Compiler(_) | Kind::Audit => None,
        }
    }
}

/// Its name, or the value it shows in place of its name: a compiler diagnostic's code, or a counted site's key.
impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Kind::Compiler(compiler) => write!(f, "{compiler}"),
            Kind::Counted { key, .. } => write!(f, "{key}"),
            Kind::Audit => f.write_str("audit"),
        }
    }
}
