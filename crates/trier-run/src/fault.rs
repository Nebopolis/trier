//! Why a run gave no verdict, and the fix of the requirement it says is not met.

use std::borrow::Cow;
use std::fmt;
use std::io;
use std::path::PathBuf;

use serde::{Serialize, Serializer};

/// Why a run gave no verdict: the one error of this crate and of the programs built on it. Its message says what failed, as the report prints it.
#[derive(Debug)]
pub struct Fault {
    message: String,
    /// The fix of the requirement it says is not met, when it says one.
    fix: Option<Fix>,
}

impl Fault {
    /// A fault that no fix of the install meets.
    pub fn new(message: impl fmt::Display) -> Fault {
        Fault {
            message: message.to_string(),
            fix: None,
        }
    }

    /// The fault that `requirement` is not met.
    pub fn unmet(requirement: &dyn Requirement, message: impl fmt::Display) -> Fault {
        Fault {
            fix: Some(Fix::of(requirement)),
            ..Fault::new(message)
        }
    }

    /// A function that makes the fault of an I/O error at `path`.
    pub fn io(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Fault {
        let path = path.into();
        move |error| Fault::new(format!("{}: {error}", path.display()))
    }

    /// The fix of the requirement not met, when that is the fault.
    #[must_use]
    pub fn fix(&self) -> Option<&Fix> {
        self.fix.as_ref()
    }
}

/// What failed, without its fix.
impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Fault {}

/// A thing a program needs of the install, or uses when it is there. It words, once, what the person runs to meet it.
pub trait Requirement {
    /// What the person runs to meet it.
    fn fix(&self) -> Cow<'static, str>;
}

/// What the person runs to meet a requirement, held apart from any message so no cut of one drops it. Only a requirement words one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fix(Cow<'static, str>);

impl Fix {
    /// The fix of `requirement`.
    #[must_use]
    pub fn of(requirement: &dyn Requirement) -> Fix {
        Fix(requirement.fix())
    }
}

/// The requirement a fix meets, as a program that holds the fix names it.
impl Requirement for Fix {
    fn fix(&self) -> Cow<'static, str> {
        self.0.clone()
    }
}

impl fmt::Display for Fix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Fix {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

/// A requirement that this crate or a library built on it checks itself: its name, `like-this`, and the fix it words once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Need {
    name: &'static str,
    fix: &'static str,
}

impl Need {
    /// The requirement `name`, which `fix` meets.
    #[must_use]
    pub const fn new(name: &'static str, fix: &'static str) -> Need {
        Need { name, fix }
    }
}

impl Requirement for Need {
    fn fix(&self) -> Cow<'static, str> {
        Cow::Borrowed(self.fix)
    }
}

impl fmt::Display for Need {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// `rustup`, `cargo` and `rustc`, as the current folder's toolchain.
pub const TOOLCHAIN: Need = Need::new(
    "toolchain",
    "install rustup from https://rustup.rs, then `rustup toolchain install stable`",
);
