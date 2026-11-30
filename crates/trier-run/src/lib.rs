//! Starts programs and runs cargo over a Cargo workspace: a program that does not start is a fault that names its fix, and cargo's JSON messages read into findings, each compiler diagnostic once.

#![forbid(unsafe_code)]

pub mod checkout;
mod diagnostics;
pub mod fault;
pub mod report;
pub mod run;
