use std::path::{Path, PathBuf};

use toml_edit::{Document, Item, Key, RawString, TableLike};
use trier_facts::{CrateName, LintName, Pos};

use trier_run::checkout::from_root;
use trier_run::fault::Fault;

use crate::lints;

/// The tables of a manifest that list dependencies.
const TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// A member's manifest, as the manifest measures read it.
pub(super) struct Manifest {
    /// Its package's crate.
    pub(super) krate: CrateName,
    /// The manifest, from the root.
    pub(super) file: PathBuf,
    /// Whether it takes the workspace's lints with `[lints] workspace = true`.
    pub(super) workspace_lints: bool,
    /// Each dependency with no comment on its line or above it.
    pub(super) uncommented: Vec<Pos>,
    /// Each lint its own `[lints]`, or the `[workspace.lints]` it takes, sets to `allow`, at its key.
    pub(super) allowed: Vec<(LintName, Pos)>,
}

/// The manifest at `path`, read with the spans of its keys.
pub(crate) fn document(path: &Path) -> Result<Document<String>, Fault> {
    let text = std::fs::read_to_string(path).map_err(Fault::io(path))?;
    parse(text, path)
}

/// The manifest `text`, read from `path`, with the spans of its keys.
pub(crate) fn parse(text: String, path: &Path) -> Result<Document<String>, Fault> {
    Document::parse(text).map_err(|error| {
        Fault::new(format!(
            "{} did not read as a manifest: {error}",
            path.display()
        ))
    })
}

/// Each lint the lints table `tools` of the manifest `document` at `path` sets to `allow`, at its key in `file`, the manifest from the root.
fn allowed(
    document: &Document<String>,
    path: &Path,
    file: &Path,
    tools: Option<&Item>,
) -> Result<Vec<(LintName, Pos)>, Fault> {
    let Some(tools) = tools.and_then(Item::as_table_like) else {
        return Ok(Vec::new());
    };
    Ok((lints::allowed(tools, path)?.into_iter())
        .map(|(lint, key)| (lint, place(document.raw(), file, key)))
        .collect())
}

/// The place of `key` in the manifest `text` at `file`: its line.
fn place(text: &str, file: &Path, key: &Key) -> Pos {
    let offset = key.span().map_or(0, |span| span.start);
    let before = text.get(..offset).unwrap_or_default();
    Pos {
        file: file.to_path_buf(),
        line: u32::try_from(before.matches('\n').count() + 1).unwrap_or(u32::MAX),
        col: 1,
    }
}

impl Manifest {
    /// Each lint the `[workspace.lints]` of the workspace's root manifest at `path` sets to `allow`, under `root`, the root in the checkout counted.
    pub(super) fn workspace_allowed(
        root: &Path,
        path: &Path,
    ) -> Result<Vec<(LintName, Pos)>, Fault> {
        let document = document(path)?;
        let lints =
            (document.as_table().get("workspace")).and_then(|workspace| workspace.get("lints"));
        allowed(&document, path, from_root(root, path), lints)
    }

    /// The manifest at `path` of the package whose crate is `krate`, under `root`, the root in the checkout counted; `inherited` are the lints the workspace's table allows.
    pub(super) fn read(
        root: &Path,
        path: &Path,
        krate: CrateName,
        inherited: &[(LintName, Pos)],
    ) -> Result<Manifest, Fault> {
        let document = document(path)?;
        let file = from_root(root, path).to_path_buf();
        let top_level = document.as_table();
        let workspace_lints = (top_level.get("lints"))
            .and_then(|lints| lints.get("workspace"))
            .and_then(Item::as_bool)
            == Some(true);
        let mut allowed = allowed(&document, path, &file, top_level.get("lints"))?;
        if workspace_lints {
            allowed.extend_from_slice(inherited);
        }
        let mut tables: Vec<&dyn TableLike> = dependency_tables(top_level).collect();
        if let Some(targets) = top_level.get("target").and_then(Item::as_table_like) {
            for (_, target) in targets.iter() {
                if let Some(target) = target.as_table_like() {
                    tables.extend(dependency_tables(target));
                }
            }
        }
        let source = document.raw();
        let uncommented = (tables.into_iter())
            .flat_map(|table| {
                table
                    .iter()
                    .filter(move |(name, item)| !commented(source, table, name, item))
                    .filter_map(move |(name, _)| table.key(name))
            })
            .map(|key| place(source, &file, key))
            .collect();
        Ok(Manifest {
            krate,
            file,
            workspace_lints,
            uncommented,
            allowed,
        })
    }
}

/// The dependency tables `table` holds.
fn dependency_tables(table: &dyn TableLike) -> impl Iterator<Item = &dyn TableLike> {
    (TABLES.iter()).filter_map(|key| table.get(key).and_then(Item::as_table_like))
}

/// Whether a decor of the manifest `text` holds a comment; a parsed decor is a span of the text.
fn holds_comment(text: &str, decor: Option<&RawString>) -> bool {
    (decor.and_then(RawString::span))
        .and_then(|span| text.get(span))
        .is_some_and(|decor| decor.contains('#'))
}

/// Whether the dependency `name` of `table`, set to `item`, has a comment on its line or above it in the manifest `text`.
fn commented(text: &str, table: &dyn TableLike, name: &str, item: &Item) -> bool {
    let above = |key: &Key| {
        holds_comment(text, key.leaf_decor().prefix())
            || holds_comment(text, key.dotted_decor().prefix())
    };
    if table.key(name).is_some_and(above) {
        return true;
    }
    match item {
        Item::Value(value) => holds_comment(text, value.decor().suffix()),
        // A dotted key's comment sits on its first inner key.
        Item::Table(inner) if inner.is_dotted() => (inner.iter().next())
            .and_then(|(first, _)| inner.key(first))
            .is_some_and(above),
        Item::Table(inner) => holds_comment(text, inner.decor().prefix()),
        Item::None | Item::ArrayOfTables(_) => false,
    }
}
