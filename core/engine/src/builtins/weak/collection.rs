//! The entries of a `WeakMap` or a `WeakSet`, whose keys are objects or symbols.

use boa_gc::{Finalize, Trace};
use rustc_hash::FxHashMap;

use crate::{JsData, JsObject, JsValue, builtins::symbol::Symbol, symbol::JsSymbol};

/// How many symbol keys a collection takes before it looks for the first time for those that
/// nothing else holds.
const FIRST_SWEEP: usize = 16;

/// A value that can be held weakly.
///
/// [`CanBeHeldWeakly ( v )`](https://tc39.es/ecma262/#sec-canbeheldweakly)
pub(crate) enum WeakKey {
    Object(JsObject),
    Symbol(JsSymbol),
}

impl WeakKey {
    /// An object, or a symbol that is not in the registry of `Symbol.for`.
    pub(crate) fn new(value: &JsValue) -> Option<Self> {
        if let Some(object) = value.as_object() {
            return Some(Self::Object(object));
        }
        value
            .as_symbol()
            .filter(|symbol| !Symbol::is_registered(symbol))
            .map(Self::Symbol)
    }
}

/// The data of a `WeakMap` (`V` is the value) and of a `WeakSet` (`V` is `()`).
///
/// A symbol is counted and not collected, so its entry holds it. Once the entry is its only
/// holder, no script can ask for it again; such entries are thrown out each time the number of
/// symbol keys has doubled. An entry whose value holds its key, or whose key is in two
/// collections, stays as long as its collection.
#[derive(Trace, Finalize, JsData)]
pub(crate) struct WeakCollection<V: Trace + Clone + 'static> {
    objects: boa_gc::WeakMap<crate::object::ErasedVTableObject, V>,
    symbols: FxHashMap<JsSymbol, V>,
    sweep_at: usize,
}

impl<V: Trace + Clone + 'static> WeakCollection<V> {
    pub(crate) fn new() -> Self {
        Self {
            objects: boa_gc::WeakMap::new(),
            symbols: FxHashMap::default(),
            sweep_at: FIRST_SWEEP,
        }
    }

    pub(crate) fn get(&self, key: &WeakKey) -> Option<V> {
        match key {
            WeakKey::Object(object) => self
                .objects
                .get(object.inner())
                .and_then(|entry| entry.value().map(|value| value.clone())),
            WeakKey::Symbol(symbol) => self.symbols.get(symbol).cloned(),
        }
    }

    pub(crate) fn contains(&self, key: &WeakKey) -> bool {
        match key {
            WeakKey::Object(object) => self.objects.contains_key(object.inner()),
            WeakKey::Symbol(symbol) => self.symbols.contains_key(symbol),
        }
    }

    pub(crate) fn insert(&mut self, key: &WeakKey, value: V) {
        match key {
            WeakKey::Object(object) => self.objects.insert(object.inner(), value),
            WeakKey::Symbol(symbol) => {
                if self.symbols.len() >= self.sweep_at {
                    self.symbols.retain(|symbol, _| !symbol.has_one_holder());
                    self.sweep_at = FIRST_SWEEP.max(self.symbols.len() * 2);
                }
                self.symbols.insert(symbol.clone(), value);
            }
        }
    }

    pub(crate) fn remove(&mut self, key: &WeakKey) -> bool {
        match key {
            WeakKey::Object(object) => self.objects.remove(object.inner()),
            WeakKey::Symbol(symbol) => self.symbols.remove(symbol).is_some(),
        }
    }

    #[cfg(test)]
    pub(crate) fn symbol_entries(&self) -> usize {
        self.symbols.len()
    }
}
