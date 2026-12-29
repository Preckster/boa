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
//! The text of a script is not held twice: what is kept shares it with the source of the script that
//! was read first.
//!
//! The finished code of functions is kept too, by the text of the function alone: see
//! `bytecompiler/same_text.rs`. It is all that is in here of the collector's heap, and nothing in it holds a
//! realm or an object of one.

use std::{
    hash::{BuildHasher, RandomState},
    rc::Rc,
};

use boa_ast::{
    Span, Spanned, StatementList,
    function::{FunctionBody, FunctionTable},
    stack::DeepTree,
};
use boa_parser::check::{self, Goal};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    bytecompiler::{CodeKey, KeptCode},
    spanned_source_text::SourceText,
};

/// Shorter scripts are read again sooner than they are looked up and kept.
const MIN_SCRIPT: usize = 1024;

/// How many code units of scripts are kept. A script that does not fit makes room by dropping all.
/// Small in the tests of this crate, so that they can get there.
const MAX_SCRIPTS: usize = if cfg!(test) { 4 << 10 } else { 32 << 20 };

/// How many code units of function bodies are kept parsed.
const MAX_BODIES: usize = 4 << 20;

/// How many code units of functions whose code is kept [`ReadBefore::codes`] takes before it is emptied into
/// [`ReadBefore::older_codes`].
const MAX_CODES: usize = if cfg!(test) { 4 << 10 } else { 2 << 20 };

/// The hash of a text, its length and what it was read as.
pub(crate) type Key = (u64, usize, Goal);

/// The functions that can wait of a text which `eval` or `Function` compiles. It is not kept: a page can
/// make any number of such texts, and most of them are run once.
pub(crate) fn table_of_a_string(units: &[u16], goal: Goal) -> Option<Rc<FunctionTable>> {
    if !may_have_a_function(units) {
        return None;
    }
    check::functions(units, goal, 0).map(Rc::new)
}

/// Whether a `{` follows a `)` or a `=>` somewhere, as that of a function does. Much of what `eval` gets is
/// data and has none, so the check would be for nothing. Pages give it texts of a million units again and
/// again, so the search for a `{` goes by blocks, which the compiler turns into vector instructions.
#[allow(
    clippy::needless_bitwise_bool,
    reason = "`||` would end early, and the block would go unit by unit"
)]
pub(crate) fn may_have_a_function(units: &[u16]) -> bool {
    const BLOCK: usize = 32;
    const OPEN: u16 = b'{' as u16;
    units.chunks(BLOCK).enumerate().any(|(number, block)| {
        // No early end: that would keep the compiler from it.
        let found = block
            .iter()
            .fold(false, |found, &unit| found | (unit == OPEN));
        found
            && block.iter().enumerate().any(|(index, &unit)| {
                let before = &units[..number * BLOCK + index];
                unit == OPEN
                    && before
                        .iter()
                        .rfind(|unit| !matches!(**unit, 0x20 | 0x09 | 0x0A | 0x0D))
                        .is_some_and(|&unit| unit == u16::from(b')') || unit == u16::from(b'>'))
            })
    })
}

#[derive(Debug)]
struct Script {
    /// What the parser collected of the script, which the script holds too. The hash only finds the
    /// script. This decides.
    source: SourceText,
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
    /// The finished code of functions by their text: what was kept or taken lately, and what was before that.
    /// So a page that has left gives its code back when others were read.
    codes: FxHashMap<CodeKey, KeptCode>,
    older_codes: FxHashMap<CodeKey, KeptCode>,
    code_units: usize,
}

fn address(table: &Rc<FunctionTable>) -> usize {
    Rc::as_ptr(table) as usize
}

impl ReadBefore {
    /// The table of the functions of `units`, a script or a module: the one from the last time, or what
    /// the check makes now. With a new table that is to be kept comes the key for [`Self::keep`].
    pub(crate) fn table(
        &mut self,
        units: &[u16],
        goal: Goal,
    ) -> Option<(Rc<FunctionTable>, Option<Key>)> {
        let check = || check::functions(units, goal, 0);
        if !(MIN_SCRIPT..=MAX_SCRIPTS).contains(&units.len()) {
            return check().map(|table| (Rc::new(table), None));
        }
        let key = (self.hasher.hash_one(units), units.len(), goal);
        if let Some(script) = self.scripts.get(&key) {
            if script.source.units() == units {
                self.again.insert(address(&script.table));
                return Some((script.table.clone(), None));
            }
            return check().map(|table| (Rc::new(table), None));
        }
        Some((Rc::new(check()?), Some(key)))
    }

    /// Keeps the script `units`, which was just parsed: `source` is what the parser collected of it,
    /// `key` and `table` are from [`Self::table`]. The collector takes a text as it stands. If it ever
    /// did not, the script is not kept: what is looked for is the text that was checked.
    pub(crate) fn keep(
        &mut self,
        key: Key,
        table: Rc<FunctionTable>,
        units: &[u16],
        source: &SourceText,
    ) {
        if source.units() != units {
            return;
        }
        if self.script_units + units.len() > MAX_SCRIPTS {
            self.scripts.clear();
            self.again.clear();
            self.bodies.clear();
            self.script_units = 0;
            self.body_units = 0;
        }
        self.script_units += units.len();
        let source = source.clone();
        self.scripts.insert(key, Script { source, table });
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

    /// The code of the last function with this key that was compiled.
    pub(crate) fn code(&mut self, key: CodeKey) -> Option<&KeptCode> {
        if let Some(kept) = self.older_codes.remove(&key) {
            self.keep_code(key, kept);
        }
        self.codes.get(&key)
    }

    /// Keeps the code of a function.
    pub(crate) fn keep_code(&mut self, key: CodeKey, kept: KeptCode) {
        if self.code_units + key.1 > MAX_CODES {
            self.older_codes = std::mem::take(&mut self.codes);
            self.code_units = 0;
        }
        if key.1 <= MAX_CODES && self.codes.insert(key, kept).is_none() {
            self.code_units += key.1;
        }
    }

    /// The codes that are kept: how many lately, and how many before.
    #[cfg(test)]
    pub(crate) fn kept_codes(&self) -> (usize, usize) {
        (self.codes.len(), self.older_codes.len())
    }

    /// How many function bodies are kept.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> usize {
        self.bodies.len()
    }

    /// How many scripts are kept.
    #[cfg(test)]
    pub(crate) fn scripts(&self) -> usize {
        self.scripts.len()
    }

    /// How many scripts are known to have been read a second time.
    #[cfg(test)]
    pub(crate) fn read_twice(&self) -> usize {
        self.again.len()
    }
}
