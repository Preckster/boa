//! The sizes of the nodes that the parser moves from function to function.
//!
//! A node is as large as its largest kind, and every move copies all of it. A kind that would make
//! its type larger than the limit here belongs in a `Box`.

use crate::expression::{Expression, literal::PropertyDefinition};
use crate::function::FormalParameter;
use crate::statement::Statement;
use crate::{Declaration, StatementListItem};
use std::mem::size_of;

#[test]
fn nodes_stay_small() {
    assert!(size_of::<Expression>() <= 56);
    assert!(size_of::<PropertyDefinition>() <= 112);
    assert!(size_of::<Statement>() <= 80);
    // Boxing the functions of a declaration made reading no faster, so it is only kept from
    // growing. An item of a list holds it behind a pointer.
    assert!(size_of::<Declaration>() <= 176);
    assert!(size_of::<StatementListItem>() <= 16);
    // Boxing its variable made reading no faster, so it is only kept from growing.
    assert!(size_of::<FormalParameter>() <= 104);
}
