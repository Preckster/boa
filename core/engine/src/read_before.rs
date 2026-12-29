//! What a context keeps of the scripts that it has read, for when it reads one of them again.
//!
//! This file belongs to the topic `read-before` of the Preckster fork of Boa (see `PRECK.md`). It is
//! not part of Boa 0.22.0.
//!
//! A page with frames of one origin runs the same script in each of them, and each time the script was
//! checked again. Here the table of the check is kept.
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

use boa_ast::function::FunctionTable;
use boa_parser::check::{self, Goal};
use rustc_hash::FxHashMap;

use crate::{
    bytecompiler::{CodeKey, KeptCode},
    spanned_source_text::{SourceId, SourceText},
};

/// Shorter scripts are read again sooner than they are looked up and kept.
const MIN_SCRIPT: usize = 1024;

/// How many code units of scripts are kept. A script that does not fit makes room by dropping all.
/// Small in the tests of this crate, so that they can get there.
const MAX_SCRIPTS: usize = if cfg!(test) { 4 << 10 } else { 32 << 20 };

/// How many code units of functions whose code is kept [`ReadBefore::codes`] takes before it is emptied into
/// [`ReadBefore::older_codes`].
const MAX_CODES: usize = if cfg!(test) { 4 << 10 } else { 2 << 20 };

/// The same for the sources that these functions are in. One small function keeps the whole text of its
/// script, so the length of the functions alone is no bound.
const MAX_SOURCES: usize = if cfg!(test) { 32 << 10 } else { 16 << 20 };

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

/// The finished code of functions by their text, and how much text it holds.
#[derive(Debug, Default)]
struct Codes {
    kept: FxHashMap<CodeKey, KeptCode>,
    function_units: usize,
    /// How many of the functions are in each source. A source that is in here is alive, so no other one has
    /// its address.
    sources: FxHashMap<SourceId, usize>,
    /// The length of all sources, each counted once.
    source_units: usize,
}

impl Codes {
    fn has_room_for(&self, key: CodeKey, kept: &KeptCode) -> bool {
        let (source, units) = kept.source();
        self.function_units + key.1 <= MAX_CODES
            && (self.sources.contains_key(&source) || self.source_units + units <= MAX_SOURCES)
    }

    /// There must be no function with this key.
    fn insert(&mut self, key: CodeKey, kept: KeptCode) {
        let (source, units) = kept.source();
        let functions = self.sources.entry(source).or_default();
        if *functions == 0 {
            self.source_units += units;
        }
        *functions += 1;
        self.function_units += key.1;
        self.kept.insert(key, kept);
    }

    fn remove(&mut self, key: CodeKey) -> Option<KeptCode> {
        let kept = self.kept.remove(&key)?;
        let (source, units) = kept.source();
        self.function_units -= key.1;
        if let Some(functions) = self.sources.get_mut(&source) {
            *functions -= 1;
            if *functions == 0 {
                self.sources.remove(&source);
                self.source_units -= units;
            }
        }
        Some(kept)
    }
}

#[derive(Debug, Default)]
pub(crate) struct ReadBefore {
    hasher: RandomState,
    scripts: FxHashMap<Key, Script>,
    script_units: usize,
    /// The finished code of functions by their text: what was kept or taken lately, and what was before that.
    /// So a page that has left gives its code back when others were read.
    codes: Codes,
    older_codes: Codes,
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
            self.script_units = 0;
        }
        self.script_units += units.len();
        let source = source.clone();
        self.scripts.insert(key, Script { source, table });
    }

    /// The code of the last function with this key that was compiled.
    pub(crate) fn code(&mut self, key: CodeKey) -> Option<&KeptCode> {
        if let Some(kept) = self.older_codes.remove(key) {
            self.keep_code(key, kept);
        }
        self.codes.kept.get(&key)
    }

    /// Keeps the code of a function in place of an earlier one with this key.
    pub(crate) fn keep_code(&mut self, key: CodeKey, kept: KeptCode) {
        if key.1 > MAX_CODES || kept.source().1 > MAX_SOURCES {
            return;
        }
        self.codes.remove(key);
        if !self.codes.has_room_for(key, &kept) {
            self.older_codes = std::mem::take(&mut self.codes);
        }
        self.codes.insert(key, kept);
    }

    /// The codes that are kept: how many lately, and how many before.
    #[cfg(test)]
    pub(crate) fn kept_codes(&self) -> (usize, usize) {
        (self.codes.kept.len(), self.older_codes.kept.len())
    }

    /// The length of all sources that the kept codes hold: looked up in the codes, not in what was counted.
    #[cfg(test)]
    pub(crate) fn kept_source_units(&self) -> usize {
        let codes = self
            .codes
            .kept
            .values()
            .chain(self.older_codes.kept.values());
        let sources: FxHashMap<_, _> = codes.map(KeptCode::source).collect();
        sources.values().sum()
    }

    /// How many scripts are kept.
    #[cfg(test)]
    pub(crate) fn scripts(&self) -> usize {
        self.scripts.len()
    }
}
