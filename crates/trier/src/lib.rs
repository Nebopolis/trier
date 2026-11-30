//! The audit of a Cargo repository: each lint site of clippy under the template's lint levels and disallowed lists, or the repository's own, and each site a measure counts, with each measure's count per crate, from the facts of a rustc driver built against the toolchain.

#![forbid(unsafe_code)]

pub mod audit;
pub mod count;
pub mod history;
mod lints;
pub mod report;
pub mod templates;
