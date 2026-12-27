//! What a context keeps of the scripts that it has read, for when it reads one of them again.
//!
//! This file belongs to the topic `read-before` of the Preckster fork of Boa (see `PRECK.md`). It is
//! not part of Boa 0.22.0.
//!
//! A page with frames of one origin runs the same script in each of them, and each time the script was
//! checked and each function that it calls was parsed again. Here the table of the check is kept, and
//! from the second time on also what was parsed of each function, as it came from the parser: the
//! analysis of the scopes and the compiler work on a copy.
//!
//! Nothing of the collector's heap is in here.

use std::{
    hash::{BuildHasher, RandomState},
    rc::Rc,
};

use boa_ast::{
    Span, Spanned, StatementList,
    function::{FunctionBody, FunctionTable},
    stack::DeepTree,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// Shorter scripts are read again sooner than they are looked up and kept.
const MIN_SCRIPT: usize = 1024;

/// How many code units of scripts are kept. A script that does not fit makes room by dropping all.
/// Small in the tests of this crate, so that they can get there.
const MAX_SCRIPTS: usize = if cfg!(test) { 4 << 10 } else { 32 << 20 };

/// How many code units of function bodies are kept parsed.
const MAX_BODIES: usize = 4 << 20;

/// The hash of a text, its length and whether the context is strict.
type Key = (u64, usize, bool);

#[derive(Debug)]
struct Script {
    /// The hash only finds the script. This decides.
    units: Box<[u16]>,
    table: Rc<FunctionTable>,
}

#[derive(Debug, Default)]
pub(crate) struct ReadBefore {
    hasher: RandomState,
    scripts: FxHashMap<Key, Script>,
    /// The tables, by address, of the scripts that were read a second time. `scripts` holds each of
    /// them, so no other table can be at its address.
    again: FxHashSet<usize>,
    /// By the address of the table and the number of the function in it.
    bodies: FxHashMap<(usize, usize), (DeepTree<StatementList>, Span)>,
    script_units: usize,
    body_units: usize,
}

fn address(table: &Rc<FunctionTable>) -> usize {
    Rc::as_ptr(table) as usize
}

impl ReadBefore {
    /// The table of the functions of the script `units`: the one from the last time, or what `check`
    /// makes now. A script that the check refuses is not kept.
    pub(crate) fn table(
        &mut self,
        units: &[u16],
        strict: bool,
        check: impl FnOnce() -> Option<FunctionTable>,
    ) -> Option<Rc<FunctionTable>> {
        if !(MIN_SCRIPT..=MAX_SCRIPTS).contains(&units.len()) {
            return check().map(Rc::new);
        }
        let key = (self.hasher.hash_one(units), units.len(), strict);
        if let Some(script) = self.scripts.get(&key) {
            if *script.units == *units {
                self.again.insert(address(&script.table));
                return Some(script.table.clone());
            }
            return check().map(Rc::new);
        }
        let table = Rc::new(check()?);
        if self.script_units + units.len() > MAX_SCRIPTS {
            self.scripts.clear();
            self.again.clear();
            self.bodies.clear();
            self.script_units = 0;
            self.body_units = 0;
        }
        self.script_units += units.len();
        self.scripts.insert(
            key,
            Script {
                units: units.into(),
                table: table.clone(),
            },
        );
        Some(table)
    }

    /// A copy of what the parser made of function `index` of `table`, if it was kept.
    pub(crate) fn body(&self, table: &Rc<FunctionTable>, index: usize) -> Option<FunctionBody> {
        let (statements, span) = self.bodies.get(&(address(table), index))?;
        Some(FunctionBody::new(StatementList::clone(statements), *span))
    }

    /// Keeps a copy of `body`, which the parser just made of a text of `units` code units, if its
    /// script has been read more than once and there is room.
    pub(crate) fn keep_body(
        &mut self,
        table: &Rc<FunctionTable>,
        index: usize,
        body: &FunctionBody,
        units: usize,
    ) {
        let table = address(table);
        if !self.again.contains(&table) || self.body_units + units > MAX_BODIES {
            return;
        }
        self.body_units += units;
        let copy = DeepTree::new(body.statement_list().clone());
        self.bodies.insert((table, index), (copy, body.span()));
    }

    /// How many function bodies are kept.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> usize {
        self.bodies.len()
    }

    /// How many scripts are known to have been read a second time.
    #[cfg(test)]
    pub(crate) fn read_twice(&self) -> usize {
        self.again.len()
    }
}
