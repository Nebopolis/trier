//! The fixture's sites of each measure, in each origin and compile.
#![allow(clippy::pedantic)]

use std::fs::read_to_string;

/// An enum of the fixture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A unit variant.
    A,
    /// A tuple variant.
    B(u8),
    /// A struct variant.
    C {
        /// Its field.
        x: u8,
    },
}

/// A public field of raw text.
pub struct Wrapper(pub String);

/// A positional field the other crate destructures.
pub struct Destructured(pub u8);

/// A positional field the other crate builds.
pub struct Built(pub u8);

/// A positional field no crate uses.
pub struct Unused(pub u8);

/// A record whose fields the other crate copies.
pub struct Record {
    pub first: u8,
    pub second: u8,
    pub third: u8,
    pub fourth: u8,
}

/// A raw return and a disallowed read.
pub fn read_text(path: &std::path::Path) -> std::io::Result<String> {
    read_to_string(path)
}

/// A parameter bounded by a text-taking trait.
pub fn takes<S: AsRef<str>>(text: S) -> usize {
    text.as_ref().len()
}

/// A disallowed macro, and a parameter of `impl Display`.
pub fn show(value: impl std::fmt::Display) -> String {
    format!("{value}")
}

/// A return of `impl Trait`, whose bound's self type is the opaque type.
pub fn shown(kind: Kind) -> impl std::fmt::Debug {
    kind
}

/// A match, and a switch-off in a body.
pub fn decide(kind: Kind) -> u8 {
    #[allow(unused_variables)]
    let unused = 1;
    match kind {
        Kind::A => 0,
        Kind::B(n) => n,
        _ => 9,
    }
}

/// An `if let`, a `while let` over `Option<Kind>`, a `let else`, `matches!`, `==` and `!=`.
pub fn checks(kind: Kind, maybe: Option<Kind>) -> bool {
    if let Kind::A = kind {
        return true;
    }
    let mut next = Some(kind);
    while let Some(Kind::B(_)) = next {
        next = None;
    }
    let Kind::C { x } = kind else {
        return false;
    };
    matches!(maybe, Some(Kind::A)) || kind == Kind::A || kind != Kind::B(x)
}

/// An `unwrap`, an `expect` and a `panic!` outside tests.
pub fn unwrapped(value: Option<u8>) -> u8 {
    if value == Some(0) {
        panic!("zero");
    }
    value.unwrap() + value.expect("a value")
}

/// A match and a switch-off a macro of the checkout writes.
macro_rules! decided {
    ($kind:expr) => {{
        #[allow(unreachable_patterns)]
        let decided = match $kind {
            Kind::A => 1,
            _ => 2,
        };
        decided
    }};
}

/// A call of the checkout's macro.
pub fn via_macro(kind: Kind) -> u8 {
    decided!(kind)
}

/// A trait the other crate implements.
pub trait Named {
    /// Its name.
    fn name(&self) -> String;
}

impl Named for Kind {
    fn name(&self) -> String {
        String::from("kind")
    }
}

/// A `panic!`, a disallowed read and a match that an outside macro writes on this code.
fn borrowed(kind: Kind) {
    fixture_outside::borrowed!(kind);
}

/// A function that an outside macro gives a global and a re-export.
#[fixture_outside::state]
fn stated() {}

/// A function that an outside macro gives a disallowed read at its own places.
#[fixture_outside::own]
fn owned() {}

/// Two names of a list, re-exported.
pub use std::cmp::{max, min};
/// One name, re-exported.
pub use std::num::Wrapping;
/// An alias a public signature names, re-exported.
pub use std::num::NonZeroU16;
/// A name whose one path from outside is this.
pub use inner::Flattened;
/// An alias of another crate's type.
pub type Count = std::num::NonZeroU64;
/// An alias of the crate's own type.
pub type Same = Kind;

/// A re-export outside the crate's root.
pub mod nested {
    pub use std::num::NonZeroU32;
}

/// A private module's `pub use`, which only lifts a name to the root and has no path from outside.
mod hop {
    pub use std::cmp::Reverse;
}

/// The root's re-export through the private module.
pub use hop::Reverse;

/// A signature that names a re-exported name.
pub fn nonzero(value: NonZeroU16) -> u16 {
    value.get()
}

/// Inner and `cfg_attr` switch-offs, global state and error types.
mod inner {
    #![expect(dead_code, reason = "the fixture's inner switch-off")]

    use std::cell::Cell;
    use std::sync::atomic::AtomicU32;

    /// A static with interior mutability.
    static COUNT: AtomicU32 = AtomicU32::new(0);
    /// A mutable static.
    static mut TOTAL: u32 = 0;
    /// A static with no interior mutability, which holds no state.
    static NAME: &str = "fixture";

    /// A type the crate's root re-exports.
    pub struct Flattened;

    thread_local! {
        /// A thread-local key.
        static CELL: Cell<u8> = const { Cell::new(0) };
    }

    /// The crate's first error type.
    #[derive(Debug)]
    enum ReadError {
        /// Nothing to read.
        Missing,
    }

    impl std::fmt::Display for ReadError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("missing")
        }
    }

    impl std::error::Error for ReadError {}

    /// The crate's second error type.
    #[derive(Debug)]
    struct WriteError;

    impl std::fmt::Display for WriteError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("unwritten")
        }
    }

    impl std::error::Error for WriteError {}

    /// An error type and its impls that a macro of the checkout writes.
    macro_rules! error_type {
        ($name:ident) => {
            #[derive(Debug)]
            struct $name;

            impl std::fmt::Display for $name {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("written")
                }
            }

            impl std::error::Error for $name {}
        };
    }

    error_type!(MacroError);

    /// The `Display` of a type that is no error.
    impl std::fmt::Display for Derived {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("derived")
        }
    }

    /// A switch-off through `cfg_attr`, and an inner one in a body that also names a lint by the name it had before a rename.
    #[cfg_attr(not(test), allow(non_snake_case))]
    fn Shouty() {
        #![allow(unused_variables, unused_doc_comment)]
        let quiet = 1;
    }

    /// A switch-off, a `panic!` and a global of the source in a function that an outside macro also gives a switch-off.
    #[fixture_outside::attr]
    #[allow(unused_mut)]
    fn handled() {
        static IN_ATTR: AtomicU32 = AtomicU32::new(0);
        let mut handled = IN_ATTR.load(std::sync::atomic::Ordering::Relaxed);
        if handled > 0 {
            panic!("handled");
        }
    }

    /// A type that an outside derive gives a switch-off.
    #[derive(fixture_outside::Outside)]
    struct Derived;

    /// A switch-off and an `unwrap` that an outside function-like macro writes.
    fn added() {
        fixture_outside::stmt!(added);
    }
}

#[cfg(test)]
mod sorted;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decides() {
        #[expect(unused_variables)]
        let unused = 1;
        assert_eq!(decide(Kind::A), 0);
        assert_ne!(Kind::A, Kind::B(1));
        assert_eq!(Some(1).unwrap(), 1);
    }

    /// An item `cfg` leaves out of the one compile that keeps the module it sits in.
    #[cfg(all(unix, windows))]
    fn never_tested() {}

    /// A forward in a test module, which is no forward of the shipped code.
    fn forwarded_in_tests(kind: Kind) -> u8 {
        decide(kind)
    }
}

/// An item `cfg` leaves out of every compile.
#[cfg(all(unix, windows))]
pub fn never() {}

/// An item a compile without a feature keeps, which `--all-features` leaves out.
#[cfg(not(feature = "extra"))]
pub fn without_extra() {}

/// A disallowed read that the other crate's call writes.
#[macro_export]
macro_rules! read {
    () => {
        std::fs::read_to_string("")
    };
}

/// A disallowed read a macro of the checkout writes, which clippy flags once for each expansion.
macro_rules! read_here {
    () => {
        read_to_string("")
    };
}

/// Two expansions of one macro.
fn expanded_twice() -> bool {
    read_here!().is_ok() && read_here!().is_ok()
}

/// A read in each repetition, whose expansions share their tokens and places, which clippy flags once for each.
macro_rules! read_each {
    ($($each:tt)*) => {
        $( let _ = (stringify!($each), read_here!()); )*
    };
}

/// A read at each depth, whose deeper expansions share their tokens and places, which clippy flags once for each.
macro_rules! read_deeper {
    () => {};
    ($first:tt $($rest:tt)*) => {
        let _ = read_here!();
        read_deeper!($($rest)*);
    };
}

/// Two expansions from the same tokens through a repetition, and three through a recursion.
fn expanded_alike() {
    read_each!(a b);
    read_deeper!(a b c);
}

/// The marker the fixture's count lists.
pub mod derived {
    /// A supertrait each walk trait takes.
    pub trait Walk {}
}

/// A module the other crate names only in a list import's prefix.
pub mod listed {
    /// A struct named through the module.
    pub struct One;
    /// Another struct named through the module.
    pub struct Two;
}

/// A trait that takes the marker.
pub trait Deep: derived::Walk {}

/// A walk trait for other crates, which takes the marker through another trait.
pub trait Visit: Deep {}

/// An impl of a marked trait that a macro of the checkout writes.
macro_rules! walked {
    ($ty:ty) => {
        impl Deep for $ty {}
    };
}

walked!(Kind);

/// A hand-written impl of the marker, which is not its own supertrait.
impl derived::Walk for Kind {}

/// A hand-written impl in the crate that defines the trait.
impl Visit for Kind {}

/// A type whose parts other crates read.
pub struct Parts {
    /// A field the other crate reads.
    pub read_outside: u8,
    /// A field only this crate reads.
    pub read_inside: u8,
    /// A field only the test target reads.
    pub read_in_test: u8,
    /// A field the other crate only assigns.
    pub written: u8,
    name: String,
    items: Vec<u8>,
    sum: u8,
}

impl Parts {
    /// A value.
    pub fn new() -> Parts {
        Parts {
            read_outside: 1,
            read_inside: 2,
            read_in_test: 3,
            written: 4,
            name: String::new(),
            items: Vec::new(),
            sum: 0,
        }
    }

    /// A getter the other crate calls.
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// A getter through `iter`, which the other crate calls.
    pub fn items(&self) -> impl Iterator<Item = &u8> {
        self.items.iter()
    }

    /// A getter only the test target calls.
    pub fn sum(&self) -> u8 {
        self.sum
    }

    /// A method that computes from fields, which the other crate calls.
    pub fn total(&self) -> u8 {
        self.read_outside + self.sum
    }

    /// A getter that this crate alone calls.
    pub fn first(&self) -> Option<&u8> {
        self.items.first()
    }

    /// A method that reads a field only this crate reads.
    pub fn inside(&self) -> u8 {
        self.read_inside
    }
}

/// An enum with a field in a variant that the other crate reads.
pub enum Shape {
    /// A variant with a field.
    Round {
        /// The field.
        radius: u8,
    },
}

/// An id the crate keys a map by.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Symbol(pub u32);

/// An id the crate indexes a list by, through its field.
#[derive(Clone, Copy)]
pub struct Slot(pub u32);

/// An id the crate's `Index` impl takes.
#[derive(Clone, Copy)]
pub struct Mark(pub u8);

/// The tables the crate's ids key.
pub struct Table {
    names: std::collections::HashMap<Symbol, u32>,
    slots: Vec<u8>,
}

impl Table {
    /// The lookup of a symbol.
    pub fn name(&self, symbol: Symbol) -> u32 {
        self.names.get(&symbol).copied().unwrap_or(0)
    }

    /// The lookup of a slot.
    pub fn slot(&self, slot: Slot) -> u8 {
        self.slots[slot.0 as usize]
    }
}

impl std::ops::Index<Mark> for Table {
    type Output = u8;

    fn index(&self, mark: Mark) -> &u8 {
        &self.slots[usize::from(mark.0)]
    }
}

/// A fold over `Kind` that the crate drives, with one method per shape.
pub trait Fold {
    /// What the fold gives.
    type Out;
    /// The unit shape.
    fn unit(&mut self) -> Self::Out;
    /// The tuple shape.
    fn tuple(&mut self, n: u8) -> Self::Out;
    /// The record shape.
    fn record(&mut self, x: u8) -> Self::Out;
}

/// A visitor over `Kind` that the crate drives, with a provided body for each shape.
pub trait Look {
    /// The unit shape.
    fn unit(&mut self) -> bool {
        false
    }
    /// The tuple shape.
    fn tuple(&mut self, _n: u8) -> bool {
        false
    }
    /// The record shape.
    fn record(&mut self, _x: u8) -> bool {
        false
    }
}

/// Folds `kind` with `fold`.
pub fn fold<F: Fold>(kind: Kind, fold: &mut F) -> F::Out {
    match kind {
        Kind::A => fold.unit(),
        Kind::B(n) => fold.tuple(n),
        Kind::C { x } => fold.record(x),
    }
}

/// Walks `kind` with `look`.
pub fn look(kind: Kind, look: &mut impl Look) -> bool {
    match kind {
        Kind::A => look.unit(),
        Kind::B(n) => look.tuple(n),
        Kind::C { x } => look.record(x),
    }
}

/// A trait of one method, which a match calls: no cases trait.
pub trait Single {
    /// The method.
    fn only(&self) -> u8;
}

/// Calls the one method in each arm.
pub fn single(kind: Kind, with: &impl Single) -> u8 {
    match kind {
        Kind::A => with.only(),
        _ => with.only() + 1,
    }
}

/// A trait of two methods, which a match calls the same one of in each arm: no cases trait.
pub trait Twice {
    /// The method every arm calls.
    fn first(&self) -> u8;
    /// The method no arm calls.
    fn second(&self) -> u8;
}

/// Calls the same method in each arm.
pub fn twice(kind: Kind, with: &impl Twice) -> u8 {
    match kind {
        Kind::A => with.first(),
        _ => with.first() + 1,
    }
}

/// A domain an interpreter computes in, whose methods take values the interpreter computed: no cases trait.
pub trait Domain {
    /// The unit of the domain.
    fn one(&self) -> u8;
    /// A value of the domain.
    fn lit(&self, n: u8) -> u8;
    /// A sum of values of the domain.
    fn add(&self, left: u8, right: u8) -> u8;
}

/// Interprets `kind` in `domain`, a different method in each arm: two arms pass nothing or their bindings, and one passes a value it computed, which makes the trait the owner's domain.
pub fn interpret(kind: Kind, domain: &impl Domain) -> u8 {
    match kind {
        Kind::A => domain.one(),
        Kind::B(n) => domain.add(decide(Kind::A), n),
        Kind::C { x } => domain.lit(x),
    }
}

/// Calls `Domain` with plain parts in a match of its own, which leaves it the owner's domain, since `interpret` computes values for it.
pub fn leaves(kind: Kind, domain: &impl Domain) -> u8 {
    match kind {
        Kind::A => domain.one(),
        Kind::B(n) => domain.lit(n),
        Kind::C { x } => domain.lit(x),
    }
}

/// A trait whose methods each take a case's parts: a cases trait, though its arms pass a borrow, a deref and a clone of their bindings and call by path.
pub trait Shapes {
    /// The unit shape.
    fn unit(&self) -> u8;
    /// The tuple shape.
    fn ring(&self, n: u8) -> u8;
    /// The record shape.
    fn dot(&self, x: &u8) -> u8;
}

/// Calls the methods of `Shapes` with parts of each case.
pub fn shapes(kind: &Kind, with: &impl Shapes) -> u8 {
    match kind {
        Kind::A => Shapes::unit(with),
        Kind::B(n) => with.ring(*n),
        Kind::C { x } => Shapes::dot(with, &x.clone()),
    }
}

/// A trait of two methods, which a match calls both of in each arm: no cases trait.
pub trait Both {
    /// The first method of each arm.
    fn enter(&self);
    /// The second method of each arm.
    fn leave(&self);
}

/// Calls the same two methods in each arm.
pub fn both(kind: Kind, with: &impl Both) {
    match kind {
        Kind::A => {
            with.enter();
            with.leave();
        }
        _ => {
            with.enter();
            with.leave();
        }
    }
}

/// A trait of two methods, which a match over an enum of the standard library calls: no cases trait.
pub trait Maybe {
    /// The method of one arm.
    fn some(&self) -> u8;
    /// The method of the other.
    fn none(&self) -> u8;
}

/// Calls a different method in each arm of a match over `Option`.
pub fn maybe(value: Option<u8>, with: &impl Maybe) -> u8 {
    match value {
        Some(_) => with.some(),
        None => with.none(),
    }
}

/// An enum no public signature names, which the structs and functions below answer for.
enum Mode {
    Fast(u8),
    Slow(u8),
    Idle { ms: u8 },
}

/// A struct around a hidden enum whose methods test three of its variants, so the cases come back out of it: a wrapper enum.
pub struct Gear(Mode);

impl Gear {
    /// A test of one variant by `matches!`.
    pub fn is_fast(&self) -> bool {
        matches!(self.0, Mode::Fast(_))
    }

    /// A test of another by `if let`.
    pub fn slow(&self) -> Option<u8> {
        if let Mode::Slow(n) = self.0 { Some(n) } else { None }
    }

    /// A test of a third by a `match` that gives one value for it and another for the rest.
    pub fn idle(&self) -> u8 {
        match self.0 {
            Mode::Idle { .. } => 1,
            _ => 0,
        }
    }
}

/// An enum of the struct below.
enum Bulb {
    On,
    Off,
    Dim,
}

/// A struct around a hidden enum with a method for one variant, which is a single answer and no wrapper enum.
pub struct Lamp(Bulb);

impl Lamp {
    /// A test of one variant.
    pub fn is_on(&self) -> bool {
        matches!(self.0, Bulb::On)
    }
}

/// An enum of the struct below.
enum Face {
    North,
    South,
    East,
}

/// A struct around a hidden enum behind an `Rc` whose methods each test one variant: a wrapper enum.
pub struct Shared(std::rc::Rc<Face>);

impl Shared {
    /// A test of one variant.
    pub fn is_north(&self) -> bool {
        matches!(*self.0, Face::North)
    }

    /// A test of another.
    pub fn is_south(&self) -> bool {
        matches!(*self.0, Face::South)
    }
}

/// A match whose first arm names a variant and a wildcard in one or-pattern, which takes every value: a catch-all arm.
pub fn either(kind: Kind) -> u8 {
    match kind {
        Kind::B(n) => n,
        Kind::A | _ => 0,
    }
}

/// A struct around a hidden enum whose methods each match every variant to state a fact, which the owner answers: no wrapper enum.
pub struct Dial(Face);

impl Dial {
    /// A fact of each variant.
    pub fn name(&self) -> &str {
        match self.0 {
            Face::North => "north",
            Face::South => "south",
            Face::East => "east",
        }
    }

    /// Another fact of each variant.
    pub fn arity(&self) -> u8 {
        match self.0 {
            Face::North => 1,
            Face::South => 2,
            Face::East => 3,
        }
    }
}

/// An enum of two variants, of the struct below.
enum Side {
    Left,
    Right,
}

/// A struct around a hidden enum of two variants whose methods each give every variant a value of its own to state a fact, which the owner answers: no wrapper enum.
pub struct Switch(Side);

impl Switch {
    /// A fact of each variant.
    pub fn label(&self) -> &str {
        match self.0 {
            Side::Left => "left",
            Side::Right => "right",
        }
    }

    /// Another fact of each variant, with its arms in the other order.
    pub fn sign(&self) -> i8 {
        match self.0 {
            Side::Right => 1,
            Side::Left => -1,
        }
    }
}

/// A struct around the same hidden enum whose methods each test one variant, written with every variant named: a wrapper enum, and each method a restating answer.
pub struct Latch(Side);

impl Latch {
    /// A test of one variant.
    pub fn is_left(&self) -> bool {
        match self.0 {
            Side::Left => true,
            Side::Right => false,
        }
    }

    /// A test of the other.
    pub fn is_right(&self) -> bool {
        match self.0 {
            Side::Left => false,
            Side::Right => true,
        }
    }
}

/// A projection of each variant's field, which is no test of one variant: no restating answer.
pub fn level(gear: &Gear) -> Option<u8> {
    match gear.0 {
        Mode::Fast(n) => Some(n),
        Mode::Slow(n) => Some(n),
        Mode::Idle { ms } => Some(ms),
    }
}

/// A projection of three variants into `Ok` and `Err` of their fields, two of them into `Ok`, which groups them into a fact of the owner's: no restating answer.
pub fn parsed(gear: &Gear) -> Result<u8, u8> {
    match gear.0 {
        Mode::Fast(n) => Ok(n),
        Mode::Slow(n) => Ok(n),
        Mode::Idle { ms } => Err(ms),
    }
}

/// A test of one variant into a `Result`: a restating answer.
pub fn fast_speed(gear: &Gear) -> Result<u8, u8> {
    match gear.0 {
        Mode::Fast(n) => Ok(n),
        Mode::Slow(_) => Err(0),
        Mode::Idle { .. } => Err(1),
    }
}

/// The owner's own enum, which its readers act on.
pub enum Verdict {
    /// Go on.
    Go,
    /// Stop.
    Stop,
}

/// A fact of the owner's about each variant, in an enum the owner defines: a verdict, no restating answer.
pub fn verdict(gear: &Gear) -> Verdict {
    match gear.0 {
        Mode::Fast(_) => Verdict::Go,
        Mode::Slow(_) => Verdict::Go,
        Mode::Idle { .. } => Verdict::Stop,
    }
}

/// What an answer into a `Result` gives for a variant it does not test.
const NOTHING: u8 = 0;

/// A test of one variant by `if let` into a `Result`, with a constant for the rest: a restating answer.
pub fn first(gear: &Gear) -> Result<u8, u8> {
    if let Mode::Fast(n) = gear.0 {
        Ok(n)
    } else {
        Err(NOTHING)
    }
}

/// A test of one variant into a `Result`, with a unit variant for the rest: a restating answer.
pub fn started(gear: &Gear) -> Result<u8, Verdict> {
    match gear.0 {
        Mode::Fast(n) => Ok(n),
        Mode::Slow(_) => Err(Verdict::Stop),
        Mode::Idle { .. } => Err(Verdict::Stop),
    }
}

/// An enum of two variants no public signature names, which `settled` and `late` below project one to one and the functions after them do not.
enum Outcome {
    Done(u8),
    Failed(u8),
}

/// A struct around the two-variant hidden enum, with no methods: no wrapper enum.
pub struct Hold(Outcome);

/// A projection of each of two variants into `Ok` or `Err` of its field, one to one: a restating answer.
pub fn settled(hold: &Hold) -> Result<u8, u8> {
    match hold.0 {
        Outcome::Done(n) => Ok(n),
        Outcome::Failed(n) => Err(n),
    }
}

/// A projection with its `Err` arm first, one to one: a restating answer.
pub fn late(hold: &Hold) -> Result<u8, u8> {
    match hold.0 {
        Outcome::Failed(n) => Err(n),
        Outcome::Done(n) => Ok(n),
    }
}

/// A projection that computes its `Ok`, which hands the field back changed: no restating answer.
pub fn shifted(hold: &Hold) -> Result<u8, u8> {
    match hold.0 {
        Outcome::Done(n) => Ok(n + 1),
        Outcome::Failed(n) => Err(n),
    }
}

/// A projection of both variants into `Ok`, which groups them into a fact of the owner's: no restating answer.
pub fn always(hold: &Hold) -> Result<u8, u8> {
    match hold.0 {
        Outcome::Done(n) => Ok(n),
        Outcome::Failed(n) => Ok(n),
    }
}

/// A projection of three variants into two arms, the second an or-pattern, which groups two variants into `Err`: no restating answer.
pub fn grouped(gear: &Gear) -> Result<u8, u8> {
    match gear.0 {
        Mode::Fast(n) => Ok(n),
        Mode::Slow(n) | Mode::Idle { ms: n } => Err(n),
    }
}

/// An `Ok` from one variant and an `Err` of a field from each of the other two, which groups them into `Err`: no restating answer.
pub fn lopsided(gear: &Gear) -> Result<u8, u8> {
    match gear.0 {
        Mode::Fast(n) => Ok(n),
        Mode::Slow(n) => Err(n),
        Mode::Idle { ms } => Err(ms),
    }
}

/// A test of one variant with a guard on its arm, which decides on more than the variant: no restating answer.
pub fn watched(gear: &Gear) -> Result<u8, u8> {
    match gear.0 {
        Mode::Fast(n) if n > 0 => Ok(n),
        Mode::Fast(_) => Err(0),
        Mode::Slow(_) => Err(0),
        Mode::Idle { .. } => Err(0),
    }
}

/// A struct around the hidden enum whose methods test two variants, one of them into a `Result`: a wrapper enum, its two tests each a restating answer and its guarded method neither.
pub struct Lever(Mode);

impl Lever {
    /// A test of one variant.
    pub fn is_fast(&self) -> bool {
        matches!(self.0, Mode::Fast(_))
    }

    /// A test of a third variant with a guard, one value where a wildcard arm gives another, which decides on more than the variant: no test, and no restating answer.
    pub fn is_long(&self) -> bool {
        match self.0 {
            Mode::Idle { ms } if ms > 9 => true,
            _ => false,
        }
    }

    /// A test of another into a `Result`, with `()` for the rest.
    pub fn slow_level(&self) -> Result<u8, ()> {
        match self.0 {
            Mode::Slow(n) => Ok(n),
            Mode::Fast(_) => Err(()),
            Mode::Idle { .. } => Err(()),
        }
    }
}

/// A test of one variant against the rest.
pub fn fast(gear: &Gear) -> bool {
    matches!(gear.0, Mode::Fast(_))
}

/// A grouping of two variants into one fact, which the owner states: no restating answer.
pub fn busy(gear: &Gear) -> bool {
    matches!(gear.0, Mode::Fast(_) | Mode::Slow(_))
}

/// A test of the rest against one variant, which gives yes for every variant but one: no restating answer.
pub fn rushed(gear: &Gear) -> bool {
    match gear.0 {
        Mode::Idle { .. } => false,
        _ => true,
    }
}

/// An answer about a public enum, which is no hidden enum.
pub fn is_a(kind: Kind) -> bool {
    matches!(kind, Kind::A)
}

/// A test of one variant that no one outside the crate can name.
fn private_fast(gear: &Gear) -> bool {
    matches!(gear.0, Mode::Fast(_))
}

/// A tuple struct with a hidden field: a constructor and an accessor around it.
pub struct Wrap(u8);

impl Wrap {
    /// A constructor around the hidden field, which builds a value and forwards nothing.
    pub fn new(x: u8) -> Wrap {
        Wrap(x)
    }

    /// A constructor around the hidden field written through `Self`.
    pub fn zero(x: u8) -> Self {
        Self(x)
    }

    /// An accessor that forwards a read of the hidden field.
    pub fn get(&self) -> &u8 {
        &self.0
    }

    /// Two statements: no forward.
    fn both(&self) -> u8 {
        self.0.clone();
        self.read()
    }

    fn read(&self) -> u8 {
        0
    }
}

/// A struct with a hidden field that a literal builds.
pub struct Knob {
    level: u8,
}

impl Knob {
    /// A constructor around the hidden field.
    pub fn new(level: u8) -> Knob {
        Knob { level }
    }
}

/// Types of the accessor below, which no public signature names.
struct Typing {
    sigs: Sigs,
}

/// A type the accessor reaches through.
struct Sigs;

impl Sigs {
    fn written(&self) -> bool {
        true
    }
}

/// A struct whose accessor forwards through two hidden fields.
pub struct Typed {
    typing: Typing,
}

impl Typed {
    /// A call of a method of a field of a field.
    pub fn written(&self) -> bool {
        self.typing.sigs.written()
    }
}

/// The cases of `forwards`: each function's verdict is in its doc.
mod shaped {
    use super::Wrap;

    const LIMIT: u8 = 3;

    struct Rec {
        y: u8,
        i: &'static u8,
    }

    impl Rec {
        /// A borrow of a deref of a field: yes.
        fn inner(&self) -> &u8 {
            &*self.i
        }

        /// A method call on an argument-free method call of the receiver: yes.
        fn bits(&self) -> u32 {
            self.c().count_ones()
        }

        fn z(&self) -> u8 {
            0
        }

        fn f(&self, n: u8) -> u8 {
            n
        }

        fn c(&self) -> u8 {
            1
        }
    }

    fn sink(_x: &Rec, _n: u8, _y: &u8, _z: u8) -> u8 {
        0
    }

    fn head(x: &Rec) -> &Rec {
        x
    }

    fn id(x: u8) -> u8 {
        x
    }

    fn nested(_x: u8) -> Result<Result<u8, ()>, ()> {
        Ok(Ok(0))
    }

    /// A call whose arguments are a parameter, a literal, a field borrow and a method call: yes.
    fn simple(x: &Rec) -> u8 {
        sink(x, 1, &x.y, x.z())
    }

    /// A call with a constant for an argument: yes.
    fn limited(x: &Rec) -> u8 {
        sink(x, LIMIT, &x.y, x.z())
    }

    /// A call with a deref of a parameter: yes.
    fn dereferenced(x: &u8) -> u8 {
        id(*x)
    }

    /// A forward of an item a feature keeps: yes, since the count builds every feature.
    #[cfg(feature = "extra")]
    fn featured(x: u8) -> u8 {
        id(x)
    }

    /// A forward of an item kept outside tests: yes.
    #[cfg(not(test))]
    fn untested(x: u8) -> u8 {
        id(x)
    }

    /// A `return` of a call as the tail, which is the body: yes.
    fn returned(x: u8) -> u8 {
        return id(x)
    }

    /// A call whose receiver is a call: no.
    fn chained(x: &Rec) -> u8 {
        head(x).c()
    }

    /// A field borrow in parentheses: yes.
    fn borrowed(x: &Rec) -> &u8 {
        (&x.y)
    }

    /// A call of a tuple constructor, which builds a value: no.
    fn built(x: u8) -> Wrap {
        Wrap(x)
    }

    /// A call of a function that builds one: yes.
    fn made(x: u8) -> Wrap {
        Wrap::new(x)
    }

    /// A call by its path from the crate with a `?`: yes.
    fn tried(x: u8) -> Result<u8, ()> {
        crate::shaped::nested(x)?
    }

    /// A call with an argument that is a method call with an argument: no.
    fn deep(x: &Rec) -> u8 {
        id(x.f(1))
    }

    /// A call of a local that no parameter holds: no.
    fn through(x: u8) -> u8 {
        let y = x;
        id(y)
    }

    /// A call that a macro writes: no.
    fn unfinished() -> u8 {
        todo!()
    }

    /// A trait whose default body forwards, and its impl: no.
    trait Speak {
        fn speak(&self) -> u8;

        fn loud(&self) -> u8 {
            self.speak()
        }
    }

    impl Speak for Rec {
        fn speak(&self) -> u8 {
            self.z()
        }
    }
}
