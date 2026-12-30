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
//!
//! Only realms of one [`ReaderGroup`] share any of it. All contexts of the process together keep up to a
//! number of bytes. A context can drop only what it keeps itself, so it never keeps more than it leaves free:
//! the next one always finds room. What was not used for the longest time goes first.

use std::{
    cell::Cell,
    collections::BTreeMap,
    hash::{BuildHasher, RandomState},
    num::NonZeroU64,
    rc::Rc,
};

use boa_ast::function::FunctionTable;
use boa_parser::check::{self, Goal};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    bytecompiler::{CodeKey, KeptCode},
    spanned_source_text::{SourceId, SourceText},
};

/// Shorter scripts are read again sooner than they are looked up and kept.
const MIN_SCRIPT: usize = 1024;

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

/// Which realms share what is kept. Whoever reads a text can find out by time whether it was read before, so
/// that may only be learned of realms that the host put together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ReaderGroup {
    /// One realm by itself: the host said nothing about it.
    OneRealm(u64),
    /// All realms with this number.
    Numbered(NonZeroU64),
}

/// How much is kept, for all contexts of the process together, and how often the host asked to forget it.
///
/// In the tests of this crate each thread counts for itself, since they run beside each other.
pub(crate) mod kept_bytes {
    pub(crate) use counts::*;

    /// How many bytes all contexts of the process keep together.
    const LIMIT: usize = 32 << 20;

    #[cfg(not(test))]
    mod counts {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

        static BYTES: AtomicUsize = AtomicUsize::new(0);
        static FORGOTTEN: AtomicU64 = AtomicU64::new(0);

        pub(crate) fn add(bytes: usize) {
            BYTES.fetch_add(bytes, Ordering::Relaxed);
        }

        pub(crate) fn remove(bytes: usize) {
            BYTES.fetch_sub(bytes, Ordering::Relaxed);
        }

        pub(crate) fn get() -> usize {
            BYTES.load(Ordering::Relaxed)
        }

        pub(crate) fn forget() {
            FORGOTTEN.fetch_add(1, Ordering::Release);
        }

        pub(crate) fn forgotten() -> u64 {
            FORGOTTEN.load(Ordering::Acquire)
        }

        pub(crate) const fn limit() -> usize {
            super::LIMIT
        }
    }

    #[cfg(test)]
    mod counts {
        use std::cell::Cell;

        thread_local! {
            static BYTES: Cell<usize> = const { Cell::new(0) };
            static FORGOTTEN: Cell<u64> = const { Cell::new(0) };
            static MAX: Cell<usize> = const { Cell::new(super::LIMIT) };
        }

        pub(crate) fn add(bytes: usize) {
            BYTES.set(BYTES.get() + bytes);
        }

        pub(crate) fn remove(bytes: usize) {
            BYTES.set(BYTES.get().checked_sub(bytes).expect("it was added"));
        }

        pub(crate) fn get() -> usize {
            BYTES.get()
        }

        pub(crate) fn forget() {
            FORGOTTEN.set(FORGOTTEN.get() + 1);
        }

        pub(crate) fn forgotten() -> u64 {
            FORGOTTEN.get()
        }

        pub(crate) fn limit() -> usize {
            MAX.get()
        }

        pub(crate) fn set_limit(bytes: usize) {
            MAX.set(bytes);
        }
    }
}

/// How many bytes one context keeps. They count for the process too.
#[derive(Clone, Debug, Default)]
pub(crate) struct OwnBytes(Rc<Cell<usize>>);

impl OwnBytes {
    pub(crate) fn add(&self, bytes: usize) {
        self.0.set(self.0.get() + bytes);
        kept_bytes::add(bytes);
    }

    pub(crate) fn remove(&self, bytes: usize) {
        self.0.set(self.0.get() - bytes);
        kept_bytes::remove(bytes);
    }

    /// Whether the context keeps more than is free. If one context is alone, it gets half of all there is; of
    /// several that all read much, each gets as much as is left over for the next.
    fn is_too_much(&self) -> bool {
        self.0.get() + kept_bytes::get() > kept_bytes::limit()
    }
}

/// How many bytes all contexts of this process keep of scripts, modules and functions that were read, for when
/// one of them is read again. A source text counts only if no script that is alive holds it anyway.
#[must_use]
pub fn kept_script_bytes() -> usize {
    kept_bytes::get()
}

/// Asks every context of this process to drop what it keeps of the scripts, modules and functions that were
/// read. From now on none is used again. Each context lets go of it when it next reads a script, compiles a
/// function or runs its jobs; [`Context::tidy_read_scripts`](crate::Context::tidy_read_scripts) does it at once.
pub fn forget_read_scripts() {
    kept_bytes::forget();
}

/// Who may take the script, the hash of its text, its length and what it was read as.
pub(crate) type Key = (ReaderGroup, u64, usize, Goal);

/// What an entry takes in the tables here, about.
const ENTRY: usize = 256;

/// What a note takes, and how many there can be.
const NOTE: usize = 64;
const MAX_NOTES: usize = 1 << 16;

#[derive(Debug)]
struct Entry<T> {
    kept: T,
    /// Its place in [`ReadBefore::uses`].
    used: u64,
    bytes: usize,
    source: SourceId,
}

/// A source that entries hold.
#[derive(Debug)]
struct Source {
    /// Its text as it is held here: see `SourceText::to_keep`.
    text: SourceText,
    /// How many entries hold it.
    entries: usize,
    /// What the table of its functions takes.
    bytes: usize,
}

#[derive(Debug, Clone, Copy)]
enum Used {
    Script(Key),
    Code(CodeKey),
}

#[derive(Debug, Default)]
pub(crate) struct ReadBefore {
    /// How much is kept here.
    own: OwnBytes,
    hasher: RandomState,
    scripts: FxHashMap<Key, Entry<Rc<FunctionTable>>>,
    /// The finished code of functions by their text.
    codes: FxHashMap<CodeKey, Entry<Box<KeptCode>>>,
    /// What was read once. Most of a page is never read again, so only the second reading keeps it.
    noted_scripts: FxHashSet<Key>,
    noted_codes: FxHashSet<CodeKey>,
    /// A source that is in here is alive, so no other one has its address.
    sources: FxHashMap<SourceId, Source>,
    /// All entries, the one first that was not used for the longest time.
    uses: BTreeMap<u64, Used>,
    last_use: u64,
    /// `kept_bytes::forgotten` when this was last emptied.
    forgotten: u64,
}

impl ReadBefore {
    /// The table of the functions of `units`, a script or a module: the one from the last time, or what
    /// the check makes now. With a new table that is to be kept comes the key for [`Self::keep`].
    pub(crate) fn table(
        &mut self,
        group: ReaderGroup,
        units: &[u16],
        goal: Goal,
    ) -> Option<(Rc<FunctionTable>, Option<Key>)> {
        self.tidy();
        let check = || check::functions(units, goal, 0);
        if units.len() < MIN_SCRIPT {
            return check().map(|table| (Rc::new(table), None));
        }
        let key = (group, self.hasher.hash_one(units), units.len(), goal);
        if let Some(script) = self.scripts.get_mut(&key) {
            // The hash only finds the script. This decides.
            if self.sources[&script.source].text.units() == units {
                self.last_use += 1;
                self.uses.remove(&script.used);
                self.uses.insert(self.last_use, Used::Script(key));
                script.used = self.last_use;
                return Some((script.kept.clone(), None));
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
        if source.units() != units || !self.is_second_script(key) {
            return;
        }
        let text = self.source_to_keep(source);
        let Some((source, used)) = self.add(text, &table, 0, Used::Script(key)) else {
            return;
        };
        let entry = Entry {
            kept: table,
            used,
            bytes: 0,
            source,
        };
        let earlier = self.scripts.insert(key, entry);
        debug_assert!(earlier.is_none(), "a script that is kept is not kept again");
        self.tidy();
    }

    fn is_second_script(&mut self, key: Key) -> bool {
        if self.noted_scripts.remove(&key) {
            self.own.remove(NOTE);
            return true;
        }
        self.make_room_for_a_note();
        self.noted_scripts.insert(key);
        self.own.add(NOTE);
        false
    }

    /// Whether the code of a function with this key is to be kept: it was compiled before. If not, that is noted.
    pub(crate) fn is_second_code(&mut self, key: CodeKey) -> bool {
        if self.codes.contains_key(&key) {
            return true;
        }
        if self.noted_codes.remove(&key) {
            self.own.remove(NOTE);
            return true;
        }
        self.make_room_for_a_note();
        self.noted_codes.insert(key);
        self.own.add(NOTE);
        false
    }

    fn make_room_for_a_note(&mut self) {
        if self.noted_codes.len() + self.noted_scripts.len() >= MAX_NOTES {
            self.drop_notes();
        }
    }

    fn drop_notes(&mut self) {
        self.own
            .remove(NOTE * (self.noted_codes.len() + self.noted_scripts.len()));
        self.noted_codes.clear();
        self.noted_scripts.clear();
    }

    /// `source` as it is held here, for [`KeptCode`].
    pub(crate) fn source_to_keep(&self, source: &SourceText) -> SourceText {
        self.sources
            .get(&source.id())
            .map_or_else(|| source.to_keep(), |source| source.text.clone())
    }

    /// The code of the last function with this key that was compiled.
    pub(crate) fn code(&mut self, key: CodeKey) -> Option<&KeptCode> {
        self.tidy();
        let entry = self.codes.get_mut(&key)?;
        self.last_use += 1;
        self.uses.remove(&entry.used);
        self.uses.insert(self.last_use, Used::Code(key));
        entry.used = self.last_use;
        Some(&entry.kept)
    }

    /// Keeps the code of a function in place of an earlier one with this key.
    pub(crate) fn keep_code(&mut self, key: CodeKey, kept: KeptCode) {
        self.remove(Used::Code(key));
        let bytes = kept.bytes();
        let Some((source, used)) = self.add(kept.source(), kept.table(), bytes, Used::Code(key))
        else {
            return;
        };
        let entry = Entry {
            kept: Box::new(kept),
            used,
            bytes,
            source,
        };
        self.codes.insert(key, entry);
        self.tidy();
    }

    /// Counts an entry that holds `bytes`, the source `text` and its `table`. Gives its source and its place in
    /// [`Self::uses`], or nothing if it can never have room.
    fn add(
        &mut self,
        text: SourceText,
        table: &FunctionTable,
        bytes: usize,
        used: Used,
    ) -> Option<(SourceId, u64)> {
        let id = text.id();
        if let Some(source) = self.sources.get_mut(&id) {
            source.entries += 1;
        } else {
            let of_table = table.heap_size();
            // The text will count too, when the page that read it has left.
            if text.bytes() + of_table + bytes + ENTRY > kept_bytes::limit() / 2 {
                return None;
            }
            text.set_kept(Some(&self.own));
            self.own.add(of_table);
            let source = Source {
                text,
                entries: 1,
                bytes: of_table,
            };
            self.sources.insert(id, source);
        }
        self.own.add(bytes + ENTRY);
        self.last_use += 1;
        self.uses.insert(self.last_use, used);
        Some((id, self.last_use))
    }

    fn remove(&mut self, which: Used) {
        let removed = match which {
            Used::Script(key) => self
                .scripts
                .remove(&key)
                .map(|entry| (entry.used, entry.bytes, entry.source)),
            Used::Code(key) => self
                .codes
                .remove(&key)
                .map(|entry| (entry.used, entry.bytes, entry.source)),
        };
        let Some((used, bytes, id)) = removed else {
            return;
        };
        self.uses.remove(&used);
        self.own.remove(bytes + ENTRY);
        if let Some(source) = self.sources.get_mut(&id) {
            source.entries -= 1;
            if source.entries == 0 {
                source.text.set_kept(None);
                self.own.remove(source.bytes);
                self.sources.remove(&id);
            }
        }
    }

    /// Drops all if the host asked for that, and else the entries that were not used for the longest time until
    /// no more is kept here than is free.
    pub(crate) fn tidy(&mut self) {
        let forgotten = kept_bytes::forgotten();
        if self.forgotten != forgotten {
            self.forgotten = forgotten;
            self.clear();
        }
        while self.own.is_too_much()
            && let Some((_, oldest)) = self.uses.first_key_value()
        {
            self.remove(*oldest);
        }
    }

    /// Drops all.
    pub(crate) fn clear(&mut self) {
        self.drop_notes();
        while let Some((_, oldest)) = self.uses.first_key_value() {
            self.remove(*oldest);
        }
    }

    /// How many functions have their code kept.
    #[cfg(test)]
    pub(crate) fn kept_codes(&self) -> usize {
        self.codes.len()
    }

    /// How many scripts are kept.
    #[cfg(test)]
    pub(crate) fn scripts(&self) -> usize {
        self.scripts.len()
    }

    /// How many sources are held.
    #[cfg(test)]
    pub(crate) fn sources(&self) -> usize {
        self.sources.len()
    }
}

impl Drop for ReadBefore {
    fn drop(&mut self) {
        self.clear();
    }
}
