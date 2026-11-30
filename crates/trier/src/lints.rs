//! A lints table: the level of each lint and group, as a manifest's `[lints]` or `[workspace.lints]` writes it, and the rules clippy's command line applies.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;
use serde::de::IntoDeserializer as _;
use toml_edit::{Document, Item, Key, TableLike};

use trier_facts::LintName;
use trier_run::fault::Fault;
use trier_run::run::Runs;

use crate::count::facts::Lookup;
use crate::count::manifest;
use crate::templates;

/// What clippy applies beyond a workspace's own manifests: lint levels given on the command line, and where each crate's `clippy.toml` is looked up.
#[derive(Debug)]
pub(crate) struct Rules {
    levels: LintTable,
    lookup: Lookup,
}

impl Rules {
    /// `levels` on the command line, and each crate's `clippy.toml` looked up as `lookup` says.
    pub(crate) fn new(levels: LintTable, lookup: Lookup) -> Rules {
        Rules { levels, lookup }
    }

    /// Clippy in the workspace of `runs` with these rules applied.
    pub(crate) fn clippy(&self, runs: &Runs<'_>) -> Command {
        let mut clippy = runs.clippy();
        self.lookup
            .conf_dir_of(&mut clippy)
            .args(self.levels.flags());
        clippy
    }
}

/// A lint's level as a lints table writes it.
#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Eq))]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Level {
    Allow,
    Warn,
    Deny,
    Forbid,
}

impl Level {
    /// The flag that applies this level with a warning at most, so a crate with a site still lets its dependents be linted: `-A` for `allow`, `-W` for `warn` and `deny`, and `--force-warn` for `forbid`, which no `allow` in the source lowers.
    fn flag(self) -> &'static str {
        match self {
            Level::Allow => "-A",
            Level::Warn | Level::Deny => "-W",
            Level::Forbid => "--force-warn",
        }
    }
}

/// One lint's or group's setting: its level, and its priority, which orders the flags lowest first.
#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Eq))]
#[serde(from = "WrittenSetting")]
struct Setting {
    level: Level,
    priority: i64,
}

/// A setting as a table writes it: a level alone, or a level with a priority.
#[derive(Deserialize)]
#[serde(untagged)]
enum WrittenSetting {
    Level(Level),
    Full {
        level: Level,
        #[serde(default)]
        priority: i64,
    },
}

impl From<WrittenSetting> for Setting {
    fn from(written: WrittenSetting) -> Setting {
        match written {
            WrittenSetting::Level(level) => Setting { level, priority: 0 },
            WrittenSetting::Full { level, priority } => Setting { level, priority },
        }
    }
}

/// A lints table: each lint's and group's setting by its name, such as `unsafe_code` or `clippy::pedantic`.
#[derive(Debug, Clone)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub(crate) struct LintTable(BTreeMap<LintName, Setting>);

impl LintTable {
    /// The template's table, from `templates/workspace-lints.toml`.
    pub(crate) fn template() -> Result<LintTable, Fault> {
        let path = Path::new("templates/workspace-lints.toml");
        LintTable::read(templates::LINTS, path)?
            .ok_or_else(|| Fault::new(format!("{}: it holds no [workspace.lints]", path.display())))
    }

    /// A table that sets each of `lints` to `level`.
    pub(crate) fn at(level: Level, lints: impl IntoIterator<Item = LintName>) -> LintTable {
        let setting = Setting { level, priority: 0 };
        LintTable(lints.into_iter().map(|lint| (lint, setting)).collect())
    }

    /// The manifest's own table: its `[workspace.lints]`, else its `[lints]` when that sets levels; none when it sets no level.
    pub(crate) fn of_manifest(path: &Path) -> Result<Option<LintTable>, Fault> {
        LintTable::of(&manifest::document(path)?, path)
    }

    /// The table of the manifest `text`, read from `path`.
    fn read(text: &str, path: &Path) -> Result<Option<LintTable>, Fault> {
        LintTable::of(&manifest::parse(text.to_owned(), path)?, path)
    }

    /// The table of the manifest `document` at `path`.
    fn of(document: &Document<String>, path: &Path) -> Result<Option<LintTable>, Fault> {
        let top_level = document.as_table();
        let tools = (top_level.get("workspace"))
            .and_then(|workspace| workspace.get("lints"))
            .or_else(|| top_level.get("lints"));
        let Some(tools) = tools.and_then(Item::as_table_like) else {
            return Ok(None);
        };
        let table: BTreeMap<LintName, Setting> = (settings(tools, path)?.into_iter())
            .map(|(lint, setting, _)| (lint, setting))
            .collect();
        Ok((!table.is_empty()).then_some(LintTable(table)))
    }

    /// The flags that apply each setting with [`Level::flag`], lowest priority first.
    fn flags(&self) -> Vec<String> {
        let mut settings: Vec<(&LintName, &Setting)> = self.0.iter().collect();
        settings.sort_by_key(|(name, setting)| (setting.priority, *name));
        (settings.into_iter())
            .flat_map(|(name, setting)| [setting.level.flag().to_owned(), name.to_string()])
            .collect()
    }
}

/// The lint `name` of `tool` in the lints table of the manifest at `path`; rustc's own sit under `rust` and take no tool.
fn lint_named(tool: &str, name: &str, path: &Path) -> Result<LintName, Fault> {
    let written = if tool == "rust" {
        name.to_owned()
    } else {
        format!("{tool}::{name}")
    };
    (written.parse())
        .map_err(|error| Fault::new(format!("{}: `{written}` is {error}", path.display())))
}

/// Each lint that `tools`, a `[lints]` or `[workspace.lints]` table of the manifest at `path`, sets, with its setting and the key that names it.
fn settings<'t>(
    tools: &'t dyn TableLike,
    path: &Path,
) -> Result<Vec<(LintName, Setting, &'t Key)>, Fault> {
    let mut found = Vec::new();
    for (tool, lints) in tools.iter() {
        // `workspace = true` sets no level.
        let Some(lints) = lints.as_table_like() else {
            continue;
        };
        for (name, item) in lints.iter() {
            let lint = lint_named(tool, name, path)?;
            let setting = (item.clone().into_value().ok())
                .and_then(|value| Setting::deserialize(value.into_deserializer()).ok())
                .ok_or_else(|| Fault::new(format!("{}: `{lint}` sets no level", path.display())))?;
            found.extend(lints.key(name).map(|key| (lint, setting, key)));
        }
    }
    Ok(found)
}

/// Each lint that `tools`, a `[lints]` or `[workspace.lints]` table of the manifest at `path`, sets to `allow`, with the key that names it.
pub(crate) fn allowed<'t>(
    tools: &'t dyn TableLike,
    path: &Path,
) -> Result<Vec<(LintName, &'t Key)>, Fault> {
    Ok((settings(tools, path)?.into_iter())
        .filter(|(_, setting, _)| matches!(setting.level, Level::Allow))
        .map(|(lint, _, key)| (lint, key))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_workspaces_take_the_template_lints() {
        let template = LintTable::template().unwrap();
        let of = |text: &str| LintTable::read(text, Path::new("Cargo.toml")).unwrap();
        assert_eq!(
            of(include_str!("../../../Cargo.toml")),
            Some(template.clone())
        );
        assert_eq!(
            of(include_str!("../../../driver/Cargo.toml")),
            Some(template)
        );
    }

    #[test]
    fn a_group_comes_before_the_lints_that_set_their_own_level() {
        let text = "[lints.clippy]\nunwrap-used = \"deny\"\npedantic = { level = \"warn\", priority = -1 }\nneedless_return = \"allow\"\n[lints.rust]\nunsafe_code = \"forbid\"\n";
        let flags = LintTable::read(text, Path::new("Cargo.toml"))
            .unwrap()
            .unwrap()
            .flags();
        assert_eq!(
            flags,
            [
                "-W",
                "clippy::pedantic",
                "-A",
                "clippy::needless_return",
                "-W",
                "clippy::unwrap_used",
                "--force-warn",
                "unsafe_code"
            ]
        );
    }
}
