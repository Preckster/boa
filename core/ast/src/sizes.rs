//! The sizes of the nodes that the parser moves from function to function.
//!
//! A node is as large as its largest kind, and every move copies all of it. A kind that would make
//! its type larger than the limit here belongs in a `Box`.

use crate::expression::{Expression, literal::PropertyDefinition};
use std::mem::size_of;

#[test]
fn nodes_stay_small() {
    assert!(size_of::<Expression>() <= 64);
    assert!(size_of::<PropertyDefinition>() <= 136);
}
