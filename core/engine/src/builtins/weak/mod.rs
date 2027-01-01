//! Boa's implementation of ECMAScript's `WeakRef` object.

mod collection;
mod weak_ref;

#[cfg(test)]
mod tests;

pub(crate) use collection::{WeakCollection, WeakKey};
pub(crate) use weak_ref::WeakRef;
