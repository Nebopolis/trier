//! A match of the crate's own enum outside the enum's file.

use super::Kind;

#[test]
fn sorts() {
    assert!(matches!(Kind::C { x: 1 }, Kind::C { .. }));
}
