//! The names of a script as [`JsString`]s, each made once.

use crate::{ToJsString, expression::Identifier};
use boa_interner::{Interner, Sym};
use boa_string::JsString;
use rustc_hash::FxHashMap;
use std::cell::RefCell;

/// An [`Interner`] that remembers the [`JsString`] of each symbol it was asked for.
///
/// The scope analysis needs the name of every identifier at every place where it is used. With one
/// string for each name it allocates once per name, and two equal names are the same pointer, which
/// is the first thing that the comparison of two strings looks at.
pub(crate) struct NameCache<'interner> {
    interner: &'interner Interner,
    names: RefCell<FxHashMap<Sym, JsString>>,
}

impl<'interner> NameCache<'interner> {
    pub(crate) fn new(interner: &'interner Interner) -> Self {
        Self {
            interner,
            names: RefCell::default(),
        }
    }
}

/// [`ToJsString`] through a [`NameCache`].
pub(crate) trait ToCachedJsString {
    fn to_js_string(&self, names: &NameCache<'_>) -> JsString;
}

impl ToCachedJsString for Sym {
    fn to_js_string(&self, names: &NameCache<'_>) -> JsString {
        names
            .names
            .borrow_mut()
            .entry(*self)
            .or_insert_with(|| ToJsString::to_js_string(self, names.interner))
            .clone()
    }
}

impl ToCachedJsString for Identifier {
    fn to_js_string(&self, names: &NameCache<'_>) -> JsString {
        ToCachedJsString::to_js_string(&self.sym(), names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_made_once_and_is_the_name() {
        let mut interner = Interner::new();
        let latin1 = interner.get_or_intern("caf\u{e9}");
        let wide = interner.get_or_intern("\u{4e2d}");
        let names = NameCache::new(&interner);
        for (sym, text) in [(latin1, "caf\u{e9}"), (wide, "\u{4e2d}")] {
            let first = ToCachedJsString::to_js_string(&sym, &names);
            let second = ToCachedJsString::to_js_string(&sym, &names);
            assert_eq!(first, JsString::from(text));
            assert_eq!(first, second);
            // The cache, `first` and `second` hold one string.
            assert_eq!(first.refcount(), Some(3));
        }
    }
}
