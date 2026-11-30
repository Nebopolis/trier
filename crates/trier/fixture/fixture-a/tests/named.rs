//! A test target's sites.

use fixture_a::{Kind, checks};

#[test]
fn checks_a() {
    assert!(checks(Kind::A, None));
    assert_eq!(Kind::A, Kind::A);
}

/// A type of the test target, which is a crate of its own.
struct Walked;

impl fixture_a::derived::Walk for Walked {}

impl fixture_a::Deep for Walked {}

/// A hand-written impl of the library's marked trait in the package's test target, which does not count.
impl fixture_a::Visit for Walked {}

#[test]
fn parts() {
    let parts = fixture_a::Parts::new();
    assert_eq!(parts.read_in_test, 3);
    assert_eq!(parts.sum(), 0);
}

#[test]
fn symbol() {
    let symbol = fixture_a::Symbol(1);
    assert!(symbol.0 == 1);
}

fn helper() {}

/// A test that forwards, which is no forward of the shipped code.
#[test]
fn forwarded() {
    helper()
}
