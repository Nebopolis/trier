//! The lint templates, built into the library: the lint levels and disallowed lists the audit applies where a repository carries none.

/// The disallowed lists, as a root `clippy.toml`.
pub const CLIPPY: &str = include_str!("../templates/clippy.toml");
/// The lint levels, as a root manifest's `[workspace.lints]` tables.
pub const LINTS: &str = include_str!("../templates/workspace-lints.toml");
