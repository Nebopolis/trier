//! What trier's rustc driver writes for each compile of a member crate, and the count reads back: one [`CrateFacts`] per compile, in stable Rust with no compiler types.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A crate's name as the compiler spells it: a package's name with `-` read as `_`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CrateName(String);

impl From<&str> for CrateName {
    fn from(name: &str) -> CrateName {
        CrateName(underscored(name))
    }
}

/// A name as the compiler spells it, with each `-` read as `_`: the one rule for crate and lint names.
fn underscored(name: &str) -> String {
    name.replace('-', "_")
}

impl fmt::Display for CrateName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A path's segment as the compiler prints it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Name(String);

/// Why text did not read as a value of this crate, naming the form the text is not: the crate's one error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed(&'static str);

const NOT_LINT_NAME: Malformed = Malformed(
    "not a lint's name: a name, or a tool and a name joined by `::`, of letters, digits, `_` and `-`",
);
const NOT_BUILD_ID: Malformed = Malformed("not a build's id: 64 hex digits");
const NOT_COMMIT: Malformed = Malformed("not a commit: 40 lowercase hex digits");
const NOT_COMPILER: Malformed = Malformed(
    "not a compiler's `rustc -vV`: it needs a `release:` and a `commit-hash:` line of letters, digits, `.` and `-`",
);

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Malformed {}

/// A value that reads from text through `FromStr`, read from serde's text.
fn read_text<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr<Err = Malformed>,
{
    let text = String::deserialize(deserializer)?;
    text.parse().map_err(serde::de::Error::custom)
}

/// A lint's or lint group's name, as rustc and clippy name it: `dead_code`, `clippy::unwrap_used`. Read from the text a lints table, an attribute or a diagnostic writes, with `-` read as `_`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LintName(String);

impl std::str::FromStr for LintName {
    type Err = Malformed;

    fn from_str(written: &str) -> Result<LintName, Malformed> {
        let segments: Vec<&str> = written.split("::").collect();
        let word = |segment: &&str| {
            !segment.is_empty()
                && (segment.chars()).all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        };
        if segments.len() > 2 || !segments.iter().all(word) {
            return Err(NOT_LINT_NAME);
        }
        Ok(LintName(underscored(written)))
    }
}

impl fmt::Display for LintName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for LintName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for LintName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<LintName, D::Error> {
        read_text(deserializer)
    }
}

/// A build's id: the SHA-256 of its binary, or of the ids of the builds it pairs, written as 64 lowercase hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BuildId([u8; 32]);

/// The id of a digest; every digest is one.
impl From<[u8; 32]> for BuildId {
    fn from(digest: [u8; 32]) -> BuildId {
        BuildId(digest)
    }
}

impl std::str::FromStr for BuildId {
    type Err = Malformed;

    fn from_str(written: &str) -> Result<BuildId, Malformed> {
        let digits: Vec<u8> = (written.chars())
            .map(|c| c.to_digit(16).and_then(|digit| u8::try_from(digit).ok()))
            .collect::<Option<_>>()
            .ok_or(NOT_BUILD_ID)?;
        let mut digest = [0; 32];
        if digits.len() != digest.len() * 2 {
            return Err(NOT_BUILD_ID);
        }
        for (byte, [high, low]) in digest.iter_mut().zip(digits.as_chunks::<2>().0) {
            *byte = high << 4 | low;
        }
        Ok(BuildId(digest))
    }
}

impl BuildId {
    /// The folder under `scratch` that the tool links the driver of this build into: a folder named by the id, so cargo, which fingerprints a wrapper's path, reruns a changed driver.
    #[must_use]
    pub fn link_folder(self, scratch: &Path) -> PathBuf {
        scratch.join("driver").join(self.to_string())
    }

    /// The build the driver at `exe` was linked as, read from its folder's name.
    ///
    /// # Errors
    /// The driver is not in a folder named for a build's id.
    pub fn of_link(exe: &Path) -> Result<BuildId, Malformed> {
        (exe.parent().and_then(Path::file_name))
            .and_then(|name| name.to_str())
            .ok_or(NOT_BUILD_ID)?
            .parse()
    }
}

/// The name cargo installs the driver's binary as.
pub const DRIVER_BIN: &str = "trier-driver";

/// A commit of trier as git names it, 40 lowercase hex digits: the driver prints its own for [`COMMIT_ARG`], and the tool runs only a driver of its own commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit(String);

impl Commit {
    /// The commit this build was built from, which this crate's build script read from git into `TRIER_COMMIT`.
    #[must_use]
    pub fn built() -> Commit {
        Commit(env!("TRIER_COMMIT").to_owned())
    }

    /// The file of this commit's driver for `compiler` beside `program`, named `trier-driver-<commit>-<compiler>`, so programs of two commits or two compilers in one folder each keep their own driver.
    #[must_use]
    pub fn driver_beside(&self, program: &Path, compiler: &Compiler) -> PathBuf {
        program.with_file_name(format!("{DRIVER_BIN}-{self}-{compiler}"))
    }
}

/// A compiler as `rustc -vV` names it: its release and the first nine characters of its commit hash, joined by `-`, such as `1.100.0-0ef1bc386`. Every character is safe in a file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compiler(String);

impl std::str::FromStr for Compiler {
    type Err = Malformed;

    /// Reads the text `rustc -vV` prints.
    fn from_str(printed: &str) -> Result<Compiler, Malformed> {
        let value = |key: &str| {
            printed
                .lines()
                .find_map(|line| line.strip_prefix(key))
                .map(str::trim)
        };
        let release = value("release:").ok_or(NOT_COMPILER)?;
        let hash: String = value("commit-hash:")
            .ok_or(NOT_COMPILER)?
            .chars()
            .take(9)
            .collect();
        let text = format!("{release}-{hash}");
        let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
        if release.is_empty() || hash.is_empty() || !text.chars().all(safe) {
            return Err(NOT_COMPILER);
        }
        Ok(Compiler(text))
    }
}

impl fmt::Display for Compiler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod compiler_tests {
    use super::Compiler;

    #[test]
    fn a_compiler_is_its_release_and_nine_characters_of_its_hash() {
        let printed = "rustc 1.100.0 (abc 2026-01-01)\nbinary: rustc\ncommit-hash: 0ef1bc3862222222\nhost: x\nrelease: 1.100.0\n";
        assert_eq!(
            printed.parse::<Compiler>().unwrap().to_string(),
            "1.100.0-0ef1bc386"
        );
    }

    #[test]
    fn text_without_both_lines_or_with_an_unsafe_character_is_refused() {
        assert!("release: 1.100.0\n".parse::<Compiler>().is_err());
        assert!("commit-hash: 0ef1bc386\n".parse::<Compiler>().is_err());
        assert!(
            "release: 1/../0\ncommit-hash: 0ef1bc386\n"
                .parse::<Compiler>()
                .is_err()
        );
    }
}

impl std::str::FromStr for Commit {
    type Err = Malformed;

    fn from_str(written: &str) -> Result<Commit, Malformed> {
        let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
        if written.len() == 40 && written.bytes().all(hex) {
            Ok(Commit(written.to_owned()))
        } else {
            Err(NOT_COMMIT)
        }
    }
}

impl fmt::Display for Commit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

/// The driver's one argument that asks it for its [`Commit::built`], which it prints alone on a line.
pub const COMMIT_ARG: &str = "--trier-commit";

impl fmt::Display for BuildId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl Serialize for BuildId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for BuildId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<BuildId, D::Error> {
        read_text(deserializer)
    }
}

/// The environment variable that names the checkout's top, which the tool sets and the driver reads.
pub const ROOT_VAR: &str = "TRIER_ROOT";

/// The environment variable that names every `clippy.toml` the members of a count read, which the tool sets and the driver puts in each compile's dep-info, so a list file added or moved reruns the driver.
pub const LISTS_VAR: &str = "TRIER_LISTS";

/// The environment variable that holds the trait paths a count lists, one per line, which the tool sets and the driver resolves.
pub const TRAITS_VAR: &str = "TRIER_TRAITS";

/// The environment variable that names the compiler cache cargo is set to use, which the tool sets and the driver runs for every crate but a member. Unset or empty names none.
pub const CACHE_VAR: &str = "TRIER_CACHE";

/// The environment variable that names the folder clippy starts its lookup of `clippy.toml` in, for every crate.
pub const CONF_DIR_VAR: &str = "CLIPPY_CONF_DIR";

/// The stable Rust releases the driver builds on, oldest first, each the name of its rustup toolchain.
const STABLE: [&str; 3] = ["1.98", "1.99", "1.100"];

/// The Rust releases the driver also builds on that are not stable yet, oldest first. The `beta` toolchain is the last. Beta leaves a release a few days before it is stable, so there are two until then.
const BETA: &[&str] = &["1.101", "1.102"];

/// The Rust releases the driver builds on, oldest first: the driver's build sets its cfg `release` to one of them.
pub fn releases() -> impl Iterator<Item = &'static str> {
    STABLE.into_iter().chain(BETA.iter().copied())
}

/// The toolchains the driver builds on, and one that rustup installs, in the words a person reads after "a toolchain of".
#[must_use]
pub fn toolchains() -> String {
    let [.., newest] = STABLE;
    format!(
        "Rust {} or beta ({}), such as `rustup toolchain install {newest} --component rustc-dev,clippy,rustfmt`",
        STABLE.join(", "),
        BETA.join(", "),
    )
}

/// The path of `file` from the checkout's top `top`, none for a file outside it. The driver's positions and the tool's sites both take this form, so they compare.
#[must_use]
pub fn in_checkout<'p>(top: &Path, file: &'p Path) -> Option<&'p Path> {
    file.strip_prefix(top).ok()
}

/// The file clippy reads for the crate in `crate_dir`, given the value of [`CONF_DIR_VAR`]: from that folder when set, else the crate's, the nearest folder up the tree that holds one, by [`clippy_toml_in`].
#[must_use]
pub fn clippy_toml(conf_dir: Option<&Path>, crate_dir: &Path) -> Option<PathBuf> {
    conf_dir
        .unwrap_or(crate_dir)
        .ancestors()
        .find_map(clippy_toml_in)
}

/// The name of the file of clippy's settings that the tool writes, and the second of the two clippy reads.
pub const CLIPPY_TOML: &str = "clippy.toml";

/// The file clippy reads in `folder` alone: `.clippy.toml` before [`CLIPPY_TOML`].
#[must_use]
pub fn clippy_toml_in(folder: &Path) -> Option<PathBuf> {
    [".clippy.toml", CLIPPY_TOML]
        .into_iter()
        .map(|name| folder.join(name))
        .find(|path| path.is_file())
}

impl From<&str> for Name {
    fn from(name: &str) -> Name {
        Name(name.to_owned())
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A segment of a def path: a name, or an impl, by its self type and the trait it implements.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Segment {
    /// A module's or an item's name.
    Name(Name),
    /// An impl: its self type's name, and the name of the trait it implements, none for an inherent impl.
    Impl {
        /// The self type's name, or, when it is no struct, enum or union, its text with each path printed as its last name, so a move keeps it.
        of: Name,
        /// The trait's name, with no module or crate.
        implements: Option<Name>,
    },
}

/// A segment as the compiler prints it: a name, an inherent impl as its self type, a trait impl as `<Self as Trait>`.
impl fmt::Display for Segment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Segment::Name(name) => write!(f, "{name}"),
            Segment::Impl {
                of,
                implements: None,
            } => write!(f, "{of}"),
            Segment::Impl {
                of,
                implements: Some(implements),
            } => write!(f, "<{of} as {implements}>"),
        }
    }
}

/// A path by its segments, which `::` joins.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DefPath(Vec<Segment>);

impl FromIterator<Segment> for DefPath {
    fn from_iter<I: IntoIterator<Item = Segment>>(segments: I) -> DefPath {
        DefPath(segments.into_iter().collect())
    }
}

/// A path as `clippy.toml` writes it, split at each `::`, each segment a name.
impl From<&str> for DefPath {
    fn from(path: &str) -> DefPath {
        path.split("::")
            .map(|segment| Segment::Name(Name::from(segment)))
            .collect()
    }
}

impl DefPath {
    /// The part of the path a move to another module or crate keeps: from its innermost impl to its end, or else its last segment. It names a function, impl, type or trait apart from others; a field or variant, whose last segment is all it keeps, it does not.
    #[must_use]
    pub fn own_name(&self) -> OwnName<'_> {
        let from = (self.0.iter())
            .rposition(|segment| matches!(segment, Segment::Impl { .. }))
            .unwrap_or_else(|| self.0.len().saturating_sub(1));
        OwnName(&self.0[from..])
    }
}

/// The part of a def path that a move to another module or crate keeps, which tells items apart only by equality and order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OwnName<'p>(&'p [Segment]);

impl fmt::Display for DefPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, segment) in self.0.iter().enumerate() {
            if at > 0 {
                f.write_str("::")?;
            }
            write!(f, "{segment}")?;
        }
        Ok(())
    }
}

/// A place in a file of the checkout: its line and column, from 1.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Pos {
    /// The file, from the checkout's top.
    pub file: PathBuf,
    /// The line.
    pub line: u32,
    /// The column, in characters.
    pub col: u32,
}

impl fmt::Display for Pos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file.display(), self.line)
    }
}

/// The lines an item or expression spans in a file of the checkout, from 1, its attributes and doc comments left out. An item of a macro's output spans the lines of the first span in the checkout it came from, as its [`Pos`] is placed there, so a fact's place and its lines name one file. A span whose end lies in another file ends at its first line, and an item whose name is placed in another file than its body, as a macro that takes the name as an argument puts it, spans its name's line alone.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Span {
    /// The file, from the checkout's top.
    pub file: PathBuf,
    /// The first line.
    pub first: u32,
    /// The last line, at or after the first.
    pub last: u32,
}

/// The compile the facts come from: a `--test` build or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Compile {
    /// The library, binary or example as it ships.
    Prod,
    /// A `--test` build.
    Test,
}

/// An item. A checkout item is joined across compiles by crate, def path and name position; the def path keeps apart items a macro body names at one position. Any other item is named by crate and def path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ItemRef {
    /// An item of a crate whose sources are in the checkout.
    Checkout {
        /// Its crate's name.
        krate: CrateName,
        /// Its path in its crate, as the compiler defines it with no re-export.
        path: DefPath,
        /// Its name's place.
        at: Pos,
    },
    /// An item of a crate outside the checkout.
    External {
        /// Its crate's name.
        krate: CrateName,
        /// Its path in its crate, as the compiler defines it with no re-export.
        path: DefPath,
    },
}

impl ItemRef {
    /// Its crate's name.
    #[must_use]
    pub fn krate(&self) -> &CrateName {
        match self {
            ItemRef::Checkout { krate, .. } | ItemRef::External { krate, .. } => krate,
        }
    }

    /// Its path in its crate.
    #[must_use]
    pub fn path(&self) -> &DefPath {
        match self {
            ItemRef::Checkout { path, .. } | ItemRef::External { path, .. } => path,
        }
    }

    /// Where its name is, for an item of the checkout.
    #[must_use]
    pub fn at(&self) -> Option<&Pos> {
        match self {
            ItemRef::Checkout { at, .. } => Some(at),
            ItemRef::External { .. } => None,
        }
    }
}

/// The item's crate and path, joined by `::`.
impl fmt::Display for ItemRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}::{}", self.krate(), self.path())
    }
}

/// One of `clippy.toml`'s lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DisallowedList {
    /// `disallowed-methods`.
    Methods,
    /// `disallowed-types`.
    Types,
    /// `disallowed-macros`.
    Macros,
}

/// Its name in kebab case: the one name a report writes for it.
impl fmt::Display for DisallowedList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DisallowedList::Methods => "methods",
            DisallowedList::Types => "types",
            DisallowedList::Macros => "macros",
        })
    }
}

/// Who defines a macro: a crate of the checkout, or a crate outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Author {
    /// A crate whose sources are in the checkout.
    Checkout,
    /// A crate outside the checkout.
    Outside,
}

/// How a recorded site came to be compiled: written in the source, a macro's output at the macro's own places, or a proc macro's output placed on code of the source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    /// Written in the source, alone or as a macro call's input: the source holds each of its written tokens at the token's place.
    Source,
    /// A derive's output at its own places.
    Derive(Author),
    /// A function-like macro's output at its own places.
    Bang(Author),
    /// An attribute macro's output at its own places.
    Attr(Author),
    /// A proc macro's output placed on code of the source whose text is not the site's tokens.
    Borrowed(Author),
    /// Output placed on code of the source whose text is not the site's tokens, where no proc macro that made it can be named: a function-like macro's, in a body.
    Unnamed,
    /// The compiler's own lowering, such as `?`, `for` and the test harness.
    Desugaring,
}

impl Origin {
    /// Whether the checkout wrote the site: the source, or a macro a crate of the checkout defines.
    #[must_use]
    pub fn by_checkout(&self) -> bool {
        match self {
            Origin::Source => true,
            Origin::Derive(author)
            | Origin::Bang(author)
            | Origin::Attr(author)
            | Origin::Borrowed(author) => *author == Author::Checkout,
            Origin::Unnamed | Origin::Desugaring => false,
        }
    }

    /// Whether the source holds the site as written, outside any macro's output, the checkout's own included.
    #[must_use]
    pub fn hand_written(&self) -> bool {
        *self == Origin::Source
    }

    /// Whether clippy lints the site: anything but a derive's output and a function-like macro's output from outside the checkout.
    #[must_use]
    pub fn linted(&self) -> bool {
        !matches!(self, Origin::Derive(_) | Origin::Bang(Author::Outside))
    }
}

/// A resolved name of a checkout item. For a call through a trait, `to` is the impl's item and `trait_item` the trait's.
#[derive(Debug, Serialize, Deserialize)]
pub struct Reference {
    /// The item named.
    pub to: ItemRef,
    /// The trait's item, for a call through a trait.
    pub trait_item: Option<ItemRef>,
}

/// One `allow` or `expect` attribute, with every lint it names.
#[derive(Debug, Serialize, Deserialize)]
pub struct SwitchOff {
    /// The attribute.
    pub at: Pos,
    /// The lints it names.
    pub lints: Vec<LintName>,
    /// How the attribute came to be compiled.
    pub origin: Origin,
}

/// A use of a `clippy.toml` entry, resolved as clippy resolves it.
#[derive(Debug, Serialize, Deserialize)]
pub struct DisallowedUse {
    /// The list.
    pub list: DisallowedList,
    /// The entry's path, as the list writes it.
    pub entry: DefPath,
    /// Where it is used.
    pub at: Pos,
    /// The place of each macro call whose expansion holds it, innermost first and one per call, so a recursion's depth shows; empty for a use the source holds. Two expansions of one macro place a use at one `at`, and clippy flags each.
    pub expansion: Vec<Pos>,
    /// How the use came to be compiled.
    pub origin: Origin,
}

/// What can panic at a site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PanicKind {
    /// `Option`'s or `Result`'s `unwrap`.
    Unwrap,
    /// `Option`'s or `Result`'s `expect`.
    Expect,
    /// `panic!`.
    Panic,
}

/// Its name in kebab case: the one name a report writes for it.
impl fmt::Display for PanicKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PanicKind::Unwrap => "unwrap",
            PanicKind::Expect => "expect",
            PanicKind::Panic => "panic",
        })
    }
}

/// A call that panics on a value it does not expect.
#[derive(Debug, Serialize, Deserialize)]
pub struct Panic {
    /// What panics.
    pub kind: PanicKind,
    /// The call.
    pub at: Pos,
    /// How the call came to be compiled.
    pub origin: Origin,
}

/// Where in an item a raw form is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RawPosition {
    /// A function's parameter other than `self`.
    Param,
    /// A function's return.
    Return,
    /// A field's type.
    Field,
    /// A type alias's target.
    AliasTarget,
}

/// Its name in kebab case: the one name a report writes for it.
impl fmt::Display for RawPosition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RawPosition::Param => "param",
            RawPosition::Return => "return",
            RawPosition::Field => "field",
            RawPosition::AliasTarget => "alias-target",
        })
    }
}

/// A raw form of text or bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RawForm {
    /// `str`.
    Str,
    /// `String`.
    String,
    /// `[u8]`.
    Bytes,
    /// `Vec<u8>`.
    VecU8,
    /// `OsStr`.
    OsStr,
    /// `OsString`.
    OsString,
    /// A bound such as `AsRef<str>`, `AsRef<[u8]>`, `AsRef<OsStr>` or `Borrow<str>`.
    AsRefStr,
    /// A bound such as `Into<String>`, `Into<Vec<u8>>` or `Into<OsString>`.
    IntoString,
    /// A `Display` or `ToString` bound.
    Display,
}

/// Its name in kebab case: the one name a report writes for it.
impl fmt::Display for RawForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RawForm::Str => "str",
            RawForm::String => "string",
            RawForm::Bytes => "bytes",
            RawForm::VecU8 => "vec-u8",
            RawForm::OsStr => "os-str",
            RawForm::OsString => "os-string",
            RawForm::AsRefStr => "as-ref-str",
            RawForm::IntoString => "into-string",
            RawForm::Display => "display",
        })
    }
}

/// A position of a public item whose type holds a raw form.
#[derive(Debug, Serialize, Deserialize)]
pub struct RawType {
    /// The item.
    pub item: ItemRef,
    /// The position in it.
    pub position: RawPosition,
    /// The first raw form found there.
    pub form: RawForm,
}

/// A `match`, `if let`, `while let`, `let else`, `matches!`, `==`, `!=`, `assert_eq!` or `assert_ne!` whose patterns or operands name a variant of a checkout enum, at any depth.
#[derive(Debug, Serialize, Deserialize)]
pub struct EnumSite {
    /// The site.
    pub at: Pos,
    /// The path in its crate of the item whose body holds it, which stays when lines move.
    pub within: DefPath,
    /// The enums whose variants it names, each once.
    pub enums: Vec<ItemRef>,
    /// The arms of a `match` written as one, with no guard, that take every value: `_`, a lone binding, a borrow or `@` of one, or a tuple or or-pattern of those, an or-pattern when any alternative is one.
    pub catch_alls: Vec<Pos>,
    /// Whether it is a whole match: a `match` written as one, of a value of the one enum it names, with no catch-all arm, so with an arm for each variant of the enum.
    pub whole: bool,
    /// How the site came to be compiled.
    pub origin: Origin,
}

/// A struct, enum, union or trait nameable from outside the crate, with its name.
#[derive(Debug, Serialize, Deserialize)]
pub struct PublicType {
    /// The type.
    pub item: ItemRef,
    /// The lines it spans.
    pub span: Span,
    /// Its name.
    pub name: Name,
}

/// An enum, with its variants' names.
#[derive(Debug, Serialize, Deserialize)]
pub struct Enum {
    /// The enum.
    pub item: ItemRef,
    /// The lines it spans.
    pub span: Span,
    /// Its variants' names.
    pub variants: Vec<Name>,
    /// How the enum came to be compiled.
    pub origin: Origin,
}

/// A struct literal or constructor call that fills at least 3 of a checkout struct's or variant's fields, and three quarters of them, from the same-named fields of values of one other type.
#[derive(Debug, Serialize, Deserialize)]
pub struct FieldCopy {
    /// The literal.
    pub at: Pos,
    /// The lines the literal spans.
    pub span: Span,
    /// The type of the value copied.
    pub from: ItemRef,
    /// The struct or variant built.
    pub to: ItemRef,
    /// How the literal came to be compiled.
    pub origin: Origin,
}

/// An item that holds global state: a `static mut`, a `static` whose type has interior mutability, or a `thread_local!` key.
#[derive(Debug, Serialize, Deserialize)]
pub struct Global {
    /// Its name.
    pub at: Pos,
    /// How the item came to be compiled.
    pub origin: Origin,
}

/// A path from outside the crate to a name that is a second path or names another crate's item: a `pub use` nameable from outside, or a public alias of another crate's type.
#[derive(Debug, Serialize, Deserialize)]
pub struct Reexport {
    /// The `use` item or the alias.
    pub at: Pos,
    /// What the path names: the name's item, the glob's module or the alias's type; none for a name of no item, such as a primitive type.
    pub item: Option<ItemRef>,
    /// Whether it is a second path: a `pub use` outside the crate's root, a name or glob the root re-exports that has a path of its own or that no public signature of the crate names, or the alias.
    pub second: bool,
    /// How the item came to be compiled.
    pub origin: Origin,
}

/// An impl of a listed trait, or of a trait the crate defines that takes a listed trait among its supertraits.
#[derive(Debug, Serialize, Deserialize)]
pub struct TraitImpl {
    /// The trait's path in the impl.
    pub at: Pos,
    /// The trait.
    pub implements: ItemRef,
    /// The listed path that names the trait itself, if one does.
    pub named: Option<DefPath>,
    /// For a trait the crate defines, the listed paths that name its supertraits, directly or through others.
    pub under: Vec<DefPath>,
    /// How the impl came to be compiled.
    pub origin: Origin,
}

/// An impl of `std::error::Error` for a type of the crate, or of `Display` for such a type.
#[derive(Debug, Serialize, Deserialize)]
pub struct ErrorImpl {
    /// The trait's path in the impl.
    pub at: Pos,
    /// The type it implements the trait for.
    pub for_type: ItemRef,
    /// How the impl came to be compiled.
    pub origin: Origin,
}

/// An item `cfg` left out of the compile.
#[derive(Debug, Serialize, Deserialize)]
pub struct Stripped {
    /// Its name.
    pub at: Pos,
    /// The names of the items it sits in, innermost first.
    pub scopes: Vec<Pos>,
    /// How the item came to be compiled.
    pub origin: Origin,
}

/// A use of a struct shaped as an id that another crate of the checkout defines: a struct of one field of an integer type, beside any `PhantomData`. The use reads its field, compares it, or passes it to a function or index of the crate that defines it.
#[derive(Debug, Serialize, Deserialize)]
pub struct IdUse {
    /// The use.
    pub at: Pos,
    /// The struct.
    pub id: ItemRef,
    /// How the use came to be compiled.
    pub origin: Origin,
}

/// An impl of a trait that another crate of the checkout defines, with how many of the trait's methods restate a case.
#[derive(Debug, Serialize, Deserialize)]
pub struct ForeignImpl {
    /// The trait's path in the impl.
    pub at: Pos,
    /// The impl's path in its crate, named by its self type and trait, which stays when lines move.
    pub within: DefPath,
    /// The lines the impl spans.
    pub span: Span,
    /// The trait.
    pub implements: ItemRef,
    /// The trait's methods.
    pub methods: u32,
    /// The methods the impl leaves to the trait's provided body, and those it writes with one value that reads no argument but `self`: a literal, `()`, `None`, `Default::default()`, or one variant of an enum the impl's crate defines, alone or in `Some` or `Ok`.
    pub restating: u32,
    /// How the impl came to be compiled.
    pub origin: Origin,
}

/// A function, other than `main` and an item of a trait or trait impl, whose whole body, after any `&`, `*`, parentheses and one `?`, is one call of a function or method, or one read of a field, or a `return` of one, written in the source and not by a macro, with every argument and receiver a parameter, a literal, a constant, or a field, borrow, deref or argument-free method call of one: a forward that adds nothing to what it calls or reads. A call of a tuple struct's or variant's constructor builds a value and is no forward.
#[derive(Debug, Serialize, Deserialize)]
pub struct Forward {
    /// The function.
    pub item: ItemRef,
    /// The lines it spans.
    pub span: Span,
    /// Whether it is an inherent item of a struct or union of its crate that is nameable from outside the crate and has a field that is not: a constructor or accessor around hidden parts.
    pub hides: bool,
    /// How the function came to be compiled.
    pub origin: Origin,
}

/// An inherent associated function of a struct its crate defines, nameable from outside the crate with a field that is not, whose whole body is a struct literal or tuple constructor of `Self` with every field a parameter, a literal, a constant, or a field, borrow, deref or argument-free method call of one, written in the source and not by a macro: a constructor around hidden parts.
#[derive(Debug, Serialize, Deserialize)]
pub struct Constructor {
    /// The function.
    pub item: ItemRef,
    /// The lines it spans.
    pub span: Span,
    /// How the function came to be compiled.
    pub origin: Origin,
}

/// A function nameable from outside its crate that returns `bool`, an `Option` or a `Result`, whose whole body is one `match`, `if let` or `matches!` on a value of an enum its crate defines that is not nameable from outside the crate, that tests one variant: the arms of that one variant give `true`, or `Some` or `Ok` of a binding, and every other arm gives `false`, `None`, or `Err` of a literal, `()`, a constant or a unit variant; or that projects one to one: its two arms each name a variant of their own, one giving `Ok` and the other `Err` of a binding of its own pattern. An answer that groups variants into a fact, with `true`, `Some` or `Ok` from several, is none: it states a fact of the owner's. An arm with a guard decides on more than the variant and makes the answer none. A function that returns the owner's own enum, a verdict, is none.
#[derive(Debug, Serialize, Deserialize)]
pub struct RestatingAnswer {
    /// The function.
    pub item: ItemRef,
    /// The lines it spans.
    pub span: Span,
    /// The enum it matches.
    pub matches: ItemRef,
    /// How the function came to be compiled.
    pub origin: Origin,
}

/// A struct nameable from outside its crate whose one field beside any `PhantomData` is not nameable from outside and holds, directly or behind a `Box`, `Rc` or `Arc`, an enum its crate defines that is not nameable from outside, with the inherent methods that test one variant of that field, at least one.
#[derive(Debug, Serialize, Deserialize)]
pub struct Wrapper {
    /// The struct.
    pub item: ItemRef,
    /// The lines it spans.
    pub span: Span,
    /// The enum it wraps.
    pub wraps: ItemRef,
    /// Each inherent method nameable from outside the crate whose whole body tests one variant of the field, by a `matches!`, an `if let`, or a `match` whose arms for that variant give `true`, or `Some` or `Ok` of a binding, and the rest `false`, `None`, or `Err` of a literal, `()`, a constant or a unit variant, or give one value where a wildcard arm gives another; a `match` that names every variant and gives each a value of its own other than yes and no states a fact and tests none, and an arm with a guard decides on more than the variant and tests none.
    pub tests: Vec<VariantTest>,
    /// How the struct came to be compiled.
    pub origin: Origin,
}

/// A method of a [`Wrapper`] that tests one variant of its field.
#[derive(Debug, Serialize, Deserialize)]
pub struct VariantTest {
    /// The variant it tests.
    pub variant: Name,
    /// The lines of the method.
    pub span: Span,
}

/// A trait the crate defines, nameable from outside it, with at least two methods, that a function of the crate calls from a `match` over one of the crate's own enums, a different method in each of at least two arms, each call passing nothing but the pattern bindings of its arm or of an arm of a match around it, or borrows, derefs or clones of them, beside the receiver: a trait that hands the enum's cases to its implementers. A trait whose methods take values the owner computed (`d.add(self.eval(l), self.eval(r))`) is the owner interpreting over a domain and is none.
#[derive(Debug, Serialize, Deserialize)]
pub struct CasesTrait {
    /// The trait.
    pub item: ItemRef,
    /// The lines it spans.
    pub span: Span,
    /// The lines of each function that calls its methods from such a `match`.
    pub dispatch: Vec<Span>,
    /// How the trait came to be compiled.
    pub origin: Origin,
}

/// What a public part of a type is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartKind {
    /// A field of a struct, union or enum variant.
    Field,
    /// An inherent method whose body only returns one of its receiver's fields: by value, by reference, by deref, or through one call of `clone`, `as_ref`, `as_str`, `as_slice`, `as_deref` or `iter`.
    Getter,
    /// Any other inherent method that takes `self`.
    Method,
}

/// A public field, or a public inherent method that takes `self`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Part {
    /// The field or method.
    pub item: ItemRef,
    /// Which it is.
    pub kind: PartKind,
}

/// One member compile's facts.
#[derive(Debug, Serialize, Deserialize)]
pub struct CrateFacts {
    /// The compile.
    pub compile: Compile,
    /// Every enum.
    pub enums: Vec<Enum>,
    /// Every item nameable from outside the crate, where it is defined or through a re-export.
    pub public: Vec<ItemRef>,
    /// The structs, enums, unions and traits the crate defines that are nameable from outside it.
    pub public_types: Vec<PublicType>,
    /// The public fields, and the public inherent methods that take `self`.
    pub parts: Vec<Part>,
    /// The structs and enum variants of checkout items reachable from outside their module or crate that the compile builds, once for each struct literal, tuple constructor and unit variant it writes.
    pub constructions: Vec<ItemRef>,
    /// The fields of checkout items reachable from outside their module or crate that the compile reads: `x.f` other than as the target of an assignment, and a struct or tuple pattern's field that the pattern binds or tests.
    pub field_reads: Vec<ItemRef>,
    /// The names of checkout items reachable from outside their module or crate.
    pub references: Vec<Reference>,
    /// The checkout traits' items that an impl of this crate implements.
    pub implemented: Vec<ItemRef>,
    /// The `allow` and `expect` attributes.
    pub switch_offs: Vec<SwitchOff>,
    /// The uses of the nearest `clippy.toml`'s entries.
    pub disallowed: Vec<DisallowedUse>,
    /// The `unwrap`, `expect` and `panic!` calls.
    pub panics: Vec<Panic>,
    /// The positions of public items whose types hold raw forms.
    pub raw_types: Vec<RawType>,
    /// The sites that test a checkout enum's variants.
    pub enum_sites: Vec<EnumSite>,
    /// The literals that copy another value's fields.
    pub field_copies: Vec<FieldCopy>,
    /// The items that hold global state.
    pub globals: Vec<Global>,
    /// The impls of `std::error::Error` for the crate's types, and of `Display` for those types; their types are the crate's types that implement `std::error::Error`.
    pub error_impls: Vec<ErrorImpl>,
    /// The second paths to names.
    pub reexports: Vec<Reexport>,
    /// The items `cfg` left out.
    pub stripped: Vec<Stripped>,
    /// The listed trait paths that name a trait this compile sees.
    pub traits: Vec<DefPath>,
    /// The impls of listed traits, and of the crate's own traits that take one among their supertraits.
    pub trait_impls: Vec<TraitImpl>,
    /// The crate's structs shaped as ids that it keys its own tables by: the key of a std `HashMap`, `HashSet`, `BTreeMap` or `BTreeSet` in a field's type, the index of an `Index` or `IndexMut` impl, or, through its field and any `as` cast, the index of a `[]`.
    pub ids: Vec<ItemRef>,
    /// The uses of other crates' structs shaped as ids.
    pub id_uses: Vec<IdUse>,
    /// The impls of traits that other crates of the checkout define.
    pub foreign_impls: Vec<ForeignImpl>,
    /// The functions that forward.
    pub forwards: Vec<Forward>,
    /// The constructors around hidden parts.
    pub constructors: Vec<Constructor>,
    /// The functions that restate a hidden enum's cases as an answer.
    pub restating_answers: Vec<RestatingAnswer>,
    /// The public structs around a hidden enum.
    pub wrappers: Vec<Wrapper>,
    /// The traits that hand an enum's cases to their implementers.
    pub cases_traits: Vec<CasesTrait>,
    /// The checkout's source files the compile read: each file that holds a module or an item of the crate.
    pub files: Vec<PathBuf>,
}

impl CrateFacts {
    /// The facts file of the compile whose metadata is at `metadata`, as the driver of `build` writes it: `<metadata's file name>.trier-facts` in a folder beside the metadata that is named for the build. The facts live and die with the compile's own build folder, and a count reads only the facts of the build it runs.
    #[must_use]
    pub fn file(build: BuildId, metadata: &Path) -> PathBuf {
        let mut file = metadata.with_extension("trier-facts");
        if let Some(name) = file.file_name().map(ToOwned::to_owned) {
            file.set_file_name(build.to_string());
            file.push(name);
        }
        file
    }

    /// Writes the facts to `path`, encoded by postcard, making its folder when it is not there.
    ///
    /// # Errors
    /// The facts do not encode, or the folder or file cannot be written.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(path, postcard::to_stdvec(self).map_err(io::Error::other)?)
    }

    /// Reads the facts at `path`.
    ///
    /// # Errors
    /// The file cannot be read, or does not decode as facts.
    pub fn read(path: &Path) -> io::Result<CrateFacts> {
        postcard::from_bytes(&std::fs::read(path)?)
            .map_err(|why| io::Error::new(io::ErrorKind::InvalidData, why))
    }
}

#[cfg(test)]
mod facts_file_tests {
    use super::{DefPath, Name, Segment};

    #[test]
    fn a_path_with_impl_segments_reads_back_equal() {
        let path: DefPath = [
            Segment::Name(Name::from("m")),
            Segment::Impl {
                of: Name::from("S"),
                implements: Some(Name::from("T")),
            },
            Segment::Impl {
                of: Name::from("S"),
                implements: None,
            },
            Segment::Name(Name::from("f")),
        ]
        .into_iter()
        .collect();
        let bytes = postcard::to_stdvec(&path).unwrap();
        let read: DefPath = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(read, path);
    }
}
