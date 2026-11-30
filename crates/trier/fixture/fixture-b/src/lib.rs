//! The fixture's crate that names the other's items: an impl of its trait, matches over its enum, and twins of its types.

use fixture_a::{Destructured, Kind, Named};

/// A re-export of the other member's type, which a public signature names.
pub use fixture_a::Built;

/// Destructures one positional field of the other crate and builds another.
pub fn positional(destructured: Destructured) -> Built {
    let Destructured(value) = destructured;
    Built(value)
}

/// A type that implements the other crate's trait.
pub struct Other;

impl Named for Other {
    fn name(&self) -> String {
        String::new()
    }
}

/// A match over the other crate's enum, with a binding as its catch-all, and a call through the trait.
pub fn other(kind: Kind) -> u8 {
    let named = kind.name().len();
    match kind {
        Kind::A => u8::try_from(named).unwrap_or(0),
        other => fixture_a::decide(other),
    }
}

/// A `matches!` and a `panic!` that a macro of the checkout writes.
macro_rules! is_a {
    ($kind:expr) => {{
        let is_a = matches!($kind, Kind::A);
        if is_a && false {
            panic!("never");
        }
        is_a
    }};
}

/// A call of the checkout's macro.
pub fn via_macro(kind: Kind) -> bool {
    is_a!(kind)
}

/// A disallowed read that the other crate's macro writes, which clippy flags.
pub fn read_by_other() -> bool {
    fixture_a::read!().is_ok()
}

/// A twin of the other crate's enum.
pub enum Mirror {
    A,
    B(u8),
    C { x: u8 },
}

/// A match over the other crate's enum that builds its twin.
pub fn mirrored(kind: Kind) -> Mirror {
    match kind {
        Kind::A => Mirror::A,
        Kind::B(n) => Mirror::B(n),
        Kind::C { x } => Mirror::C { x },
    }
}

/// An `if let` and a comparison over the other crate's enum, which count apart from the whole matches.
pub fn compared(kind: Kind) -> bool {
    if let Kind::B(_) = kind {
        return true;
    }
    kind == Kind::A
}

/// A whole match over the other crate's enum: an arm for each variant and no catch-all arm.
pub fn code(kind: Kind) -> u8 {
    match kind {
        Kind::A => 0,
        Kind::B(n) => n,
        Kind::C { x } => x,
    }
}

/// A whole match over a borrow of the other crate's enum.
pub fn by_ref(kind: &Kind) -> u8 {
    match kind {
        Kind::A => 0,
        Kind::B(n) => *n,
        Kind::C { x } => *x,
    }
}

/// A match whose last arm is a binding of a wildcard, which takes every value: a catch-all arm.
pub fn tagged(kind: Kind) -> u8 {
    match kind {
        Kind::B(n) => n,
        other @ _ => fixture_a::decide(other),
    }
}

/// A small enum that shares two names with the other crate's, which is no twin.
pub enum Pair {
    A,
    B(u8),
    Other,
}

/// A match over the other crate's enum with a catch-all.
pub fn paired(kind: Kind) -> Pair {
    match kind {
        Kind::A => Pair::A,
        Kind::B(n) => Pair::B(n),
        _ => Pair::Other,
    }
}

/// An enum with a twin in its own crate.
pub enum Order {
    Less,
    Equal,
    Greater,
}

/// The twin of `Order`.
pub enum Rank {
    Less,
    Equal,
    Greater,
}

/// A twin of three of the other crate's record's fields.
pub struct Copied {
    pub first: u8,
    pub second: u8,
    pub third: u8,
}

/// A literal that copies three fields, one through a destructuring `let`.
pub fn copied(record: fixture_a::Record) -> Copied {
    let fixture_a::Record { third, .. } = record;
    Copied {
        first: record.first,
        second: record.second,
        third,
    }
}

/// A literal that copies two fields, which does not count.
pub fn two(record: &fixture_a::Record) -> Copied {
    Copied {
        first: record.first,
        second: record.second,
        third: 0,
    }
}

impl fixture_a::derived::Walk for Other {}

impl fixture_a::Deep for Other {}

/// A hand-written impl of the other crate's marked trait, which does not count.
impl fixture_a::Visit for Other {}

/// A type that shares its name with the other crate's.
pub struct Record;

/// A trait that shares its name with the other crate's.
pub trait Deep {}

use fixture_a::listed::{One, Two};

/// A signature that names the other crate's items through a list import.
pub fn listed(_one: One, _two: Two) {}

/// Reads and calls parts of the other crate, assigns one, and builds a variant of a struct kind and one of a unit kind.
pub fn parts(parts: &mut fixture_a::Parts, shape: &fixture_a::Shape) -> usize {
    parts.written = 5;
    let _round = fixture_a::Shape::Round { radius: 1 };
    let _kind = Kind::A;
    let fixture_a::Shape::Round { radius } = shape;
    usize::from(parts.read_outside + parts.total() + radius) + parts.name().len() + parts.items().count()
}

/// Compares the other crate's id, reads its field, and passes ids back to its lookups and its index.
pub fn resolved(
    table: &fixture_a::Table,
    symbol: fixture_a::Symbol,
    other: fixture_a::Symbol,
    slot: fixture_a::Slot,
    mark: fixture_a::Mark,
) -> u32 {
    let same = symbol == other;
    u32::from(same) + symbol.0 + u32::from(table.slot(slot)) + u32::from(table[mark]) + table.name(symbol)
}

/// This crate's own enum, one case for each shape of the other crate's.
enum Form {
    Unit,
    Tuple,
    Record,
}

/// A fold that gives one case of its own enum for each shape and reads no argument.
struct Shaped;

impl fixture_a::Fold for Shaped {
    type Out = Form;

    fn unit(&mut self) -> Form {
        Form::Unit
    }

    fn tuple(&mut self, _n: u8) -> Form {
        Form::Tuple
    }

    fn record(&mut self, _x: u8) -> Form {
        Form::Record
    }
}

/// A visitor that answers one question and leaves the other shapes to the provided bodies.
struct IsUnit;

impl fixture_a::Look for IsUnit {
    fn unit(&mut self) -> bool {
        true
    }
}

/// A fold that builds its results from its arguments.
struct Doubled;

impl fixture_a::Fold for Doubled {
    type Out = u16;

    fn unit(&mut self) -> u16 {
        0
    }

    fn tuple(&mut self, n: u8) -> u16 {
        u16::from(n)
    }

    fn record(&mut self, x: u8) -> u16 {
        u16::from(x) * 2
    }
}

/// A call of the other crate's function with this function's parameter: a forward.
pub fn forwarded(kind: Kind) -> u8 {
    fixture_a::decide(kind)
}

/// An impl of a trait of one method that a match of the other crate calls, which is no cases trait's.
impl fixture_a::Single for Other {
    fn only(&self) -> u8 {
        0
    }
}

/// An impl of a trait whose match calls one method in each arm, which is no cases trait's.
impl fixture_a::Twice for Other {
    fn first(&self) -> u8 {
        0
    }

    fn second(&self) -> u8 {
        1
    }
}

/// An impl of a trait whose arms pass their parts by borrow, deref and clone, which is a cases trait's.
impl fixture_a::Shapes for Other {
    fn unit(&self) -> u8 {
        0
    }

    fn ring(&self, n: u8) -> u8 {
        n
    }

    fn dot(&self, x: &u8) -> u8 {
        *x
    }
}

/// An impl of a domain trait that an interpreter of the other crate computes in, which is no cases trait's.
impl fixture_a::Domain for Other {
    fn one(&self) -> u8 {
        1
    }

    fn lit(&self, n: u8) -> u8 {
        n
    }

    fn add(&self, left: u8, right: u8) -> u8 {
        left + right
    }
}

/// An impl of a trait whose match calls the same two methods in each arm, which is no cases trait's.
impl fixture_a::Both for Other {
    fn enter(&self) {}

    fn leave(&self) {}
}

/// An impl of a trait that a match over `Option` calls, which is no cases trait's.
impl fixture_a::Maybe for Other {
    fn some(&self) -> u8 {
        0
    }

    fn none(&self) -> u8 {
        1
    }
}

mod probe {
    pub(crate) struct Probe;
}

use probe::Probe;

trait Peek {
    fn peek(&self, kind: Kind) -> bool;
}

/// A trait impl for a reference to a struct, whose method matches over the other crate's enum.
impl Peek for &Probe {
    fn peek(&self, kind: Kind) -> bool {
        matches!(kind, Kind::A)
    }
}

/// A call of the trait impl for a reference.
pub fn peeked(kind: Kind) -> bool {
    let probe = Probe;
    (&probe).peek(kind)
}
