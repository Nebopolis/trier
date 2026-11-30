//! Folders and files of a checkout, named from its root, and the Cargo workspaces it holds.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fault::Fault;

/// A folder or file from the root, in this checkout or another: a relative path that stays inside it, held as its named parts only, so the root is the empty path however it is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "PathBuf")]
pub struct Within(PathBuf);

impl TryFrom<PathBuf> for Within {
    type Error = Fault;

    fn try_from(folder: PathBuf) -> Result<Within, Fault> {
        let mut named = PathBuf::new();
        for part in folder.components() {
            match part {
                Component::Normal(part) => named.push(part),
                Component::CurDir => {}
                Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                    return Err(outside_root(&folder));
                }
            }
        }
        Ok(Within(named))
    }
}

/// The fault that `folder` is not inside the root.
fn outside_root(folder: &Path) -> Fault {
    Fault::new(format!(
        "`{}` is not a folder inside the root",
        folder.display()
    ))
}

impl Within {
    /// Its path under `root`, the root in this checkout or another.
    #[must_use]
    pub fn under(&self, root: &Path) -> PathBuf {
        root.join(&self.0)
    }

    /// Its path from the root.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Whether `path`, from the same root, is this path or inside it.
    #[must_use]
    pub fn holds(&self, path: &Path) -> bool {
        path.starts_with(&self.0)
    }
}

impl fmt::Display for Within {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.as_os_str().is_empty() {
            f.write_str(".")
        } else {
            write!(f, "{}", self.0.display())
        }
    }
}

/// A Cargo workspace's folder, from the root.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Workspace(Within);

impl Workspace {
    /// The workspace at the root.
    #[must_use]
    pub fn root() -> Workspace {
        Workspace(Within(PathBuf::new()))
    }

    /// The workspace whose folder is `folder`, from the current folder, inside `root`.
    ///
    /// # Errors
    /// The folder is not there, or is not inside `root`.
    pub fn named(root: &Path, folder: &Path) -> Result<Workspace, Fault> {
        let named = named(folder)?;
        let inside = trier_facts::in_checkout(root, &named).ok_or_else(|| outside_root(folder))?;
        Within::try_from(inside.to_path_buf()).map(Workspace)
    }

    /// Its folder under `root`, the root in this checkout or another.
    #[must_use]
    pub fn under(&self, root: &Path) -> PathBuf {
        self.0.under(root)
    }

    /// Its folder from the root.
    #[must_use]
    pub fn folder(&self) -> &Path {
        self.0.path()
    }

    /// Its root manifest, `Cargo.toml` in its folder, from the root.
    #[must_use]
    pub fn manifest(&self) -> Within {
        Within(self.folder().join("Cargo.toml"))
    }
}

impl fmt::Display for Workspace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// `path` from `root` when it is inside it, by [`trier_facts::in_checkout`], else whole: how a report names a file.
#[must_use]
pub fn from_root<'p>(root: &Path, path: &'p Path) -> &'p Path {
    trier_facts::in_checkout(root, path).unwrap_or(path)
}

/// A folder the person names, in the one form the current folder and rustc's paths take: absolute, with no `..` and no link.
///
/// # Errors
/// The folder is not there.
pub fn named(folder: &Path) -> Result<PathBuf, Fault> {
    std::fs::canonicalize(folder).map_err(Fault::io(folder))
}
