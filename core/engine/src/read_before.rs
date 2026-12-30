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
//! Most of what a page reads is never read again. So the first reading only leaves a note, which holds nothing:
//! it finds the table and the code for as long as the page is there that they were made for. The second reading
//! keeps them, and has to make them again only if that page has left.
//!
//! Only realms of one [`ReaderGroup`] share any of it. All contexts of the process together keep up to a
//! number of bytes. A context can drop only what it keeps itself, so it never keeps more than it leaves free:
//! the next one always finds room. What was not used for the longest time goes first.
//!
//! A page that has more functions than there is room for reads them in the same order each time. If each new one
//! took the place of the oldest, every one would go right before it is needed. So a script or a function takes a
//! place only from one that was not used while many others were turned away.

use std::{
    cell::Cell,
    collections::BTreeMap,
    hash::{BuildHasher, RandomState},
    num::NonZeroU64,
    rc::{Rc, Weak},
};

use boa_ast::function::FunctionTable;
use boa_gc::{Ephemeron, Gc};
use boa_parser::check::{self, Goal};
use rustc_hash::FxHashMap;

use crate::{
    bytecompiler::{CodeKey, CompiledOnce, KeptCode},
    spanned_source_text::{SourceId, SourceText, WeakSourceText},
    vm::CodeBlock,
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

    fn get(&self) -> usize {
        self.0.get()
    }

    /// Whether the context keeps more than is free. If one context is alone, it gets half of all there is; of
    /// several that all read much, each gets as much as is left over for the next.
    fn is_too_much(&self) -> bool {
        self.0.get() + kept_bytes::get() > kept_bytes::limit()
    }

    /// Whether it would not be too much with so many bytes more, which count here and for the process.
    fn has_room_for(&self, bytes: usize) -> bool {
        self.0.get() + kept_bytes::get() + 2 * bytes <= kept_bytes::limit()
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

/// What a note takes once the page has left, about.
const NOTE: usize = 128;

/// Of more texts it is not noted that they were read once: then all notes go.
const MAX_NOTES: usize = 1 << 16;

/// A script that was just checked and is to be given to [`ReadBefore::keep`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct ToKeep {
    key: Key,
    /// Whether it was read before.
    again: bool,
}

/// Where the text and the table of a script are that was read once.
#[derive(Debug)]
struct ScriptNote {
    text: WeakSourceText,
    table: Weak<FunctionTable>,
}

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

/// The last use of an entry.
#[derive(Debug, Clone, Copy)]
struct LastUse {
    of: Used,
    /// [`ReadBefore::turned_away`] at that time.
    turned_away: u64,
}

#[derive(Debug, Default)]
pub(crate) struct ReadBefore {
    /// How much is kept here.
    own: OwnBytes,
    hasher: RandomState,
    scripts: FxHashMap<Key, Entry<Rc<FunctionTable>>>,
    /// The finished code of functions by their text.
    codes: FxHashMap<CodeKey, Entry<Box<KeptCode>>>,
    /// What was read, by the last page that had to do it by itself. If something of the two tables above had to
    /// go, it can be kept again from here while that page is there.
    script_notes: FxHashMap<Key, ScriptNote>,
    code_notes: FxHashMap<CodeKey, Ephemeron<CodeBlock, Box<CompiledOnce>>>,
    /// A source that is in here is alive, so no other one has its address.
    sources: FxHashMap<SourceId, Source>,
    /// All entries, the one first that was not used for the longest time.
    uses: BTreeMap<u64, LastUse>,
    last_use: u64,
    /// How often a script or the code of a function was not kept because all places were taken.
    turned_away: u64,
    /// `kept_bytes::forgotten` when this was last emptied.
    forgotten: u64,
}

impl ReadBefore {
    /// The table of the functions of `units`, a script or a module: the one from the last time, or what
    /// the check makes now. With a new table comes what [`Self::keep`] needs.
    pub(crate) fn table(
        &mut self,
        group: ReaderGroup,
        units: &[u16],
        goal: Goal,
    ) -> Option<(Rc<FunctionTable>, Option<ToKeep>)> {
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
                let now = LastUse {
                    of: Used::Script(key),
                    turned_away: self.turned_away,
                };
                self.uses.insert(self.last_use, now);
                script.used = self.last_use;
                return Some((script.kept.clone(), None));
            }
            return check().map(|table| (Rc::new(table), None));
        }
        let note = self.script_notes.get(&key);
        if let Some(note) = note
            && let Some(text) = note.text.upgrade()
            && let Some(table) = note.table.upgrade()
        {
            if text.units() != units {
                return check().map(|table| (Rc::new(table), None));
            }
            self.keep_script(key, table.clone(), &text);
            return Some((table, None));
        }
        let again = note.is_some();
        Some((Rc::new(check()?), Some(ToKeep { key, again })))
    }

    /// Keeps the script `units`, which was just parsed, or notes that it was read: `source` is what the parser
    /// collected of it, `to_keep` and `table` are from [`Self::table`]. The collector takes a text as it stands. If
    /// it ever did not, the script is not kept: what is looked for is the text that was checked.
    pub(crate) fn keep(
        &mut self,
        to_keep: ToKeep,
        table: Rc<FunctionTable>,
        units: &[u16],
        source: &SourceText,
    ) {
        if source.units() != units {
            return;
        }
        let ToKeep { key, again } = to_keep;
        self.make_room_for_a_note();
        let note = ScriptNote {
            text: source.downgrade(),
            table: Rc::downgrade(&table),
        };
        if self.script_notes.insert(key, note).is_none() {
            self.own.add(NOTE);
        }
        if again {
            self.keep_script(key, table, source);
        }
    }

    fn keep_script(&mut self, key: Key, table: Rc<FunctionTable>, source: &SourceText) {
        if !self.has_a_place() {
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

    /// `source` as it is held here, for [`KeptCode`].
    fn source_to_keep(&self, source: &SourceText) -> SourceText {
        self.sources
            .get(&source.id())
            .map_or_else(|| source.to_keep(), |source| source.text.clone())
    }

    /// Gives `take` the code of the last function with this key that was compiled, if it is kept or still there. In
    /// the second case it is kept from now on, if it gets a place.
    pub(crate) fn code<T>(
        &mut self,
        key: CodeKey,
        take: impl FnOnce(&KeptCode) -> Option<T>,
    ) -> Option<T> {
        self.tidy();
        if let Some(entry) = self.codes.get_mut(&key) {
            self.last_use += 1;
            self.uses.remove(&entry.used);
            let now = LastUse {
                of: Used::Code(key),
                turned_away: self.turned_away,
            };
            self.uses.insert(self.last_use, now);
            entry.used = self.last_use;
            return take(&entry.kept);
        }
        let note = self.code_notes.get(&key)?;
        let (once, code) = (note.value()?, note.key()?);
        let source = self.source_to_keep(&once.source());
        let kept = KeptCode::new(&code, &once, source);
        drop(once);
        let kept = kept?;
        let taken = take(&kept);
        if self.has_a_place() {
            self.keep_code(key, kept);
        }
        taken
    }

    /// Whether one more script or function can be kept: there is room, or the oldest entry was not used while
    /// twice as many were turned away as there are entries. If not, this one is turned away.
    fn has_a_place(&mut self) -> bool {
        let entries = self.uses.len();
        let Some((_, oldest)) = self.uses.first_key_value() else {
            return true;
        };
        if self.own.has_room_for(self.own.get() / entries)
            || self.turned_away - oldest.turned_away > 2 * entries as u64
        {
            return true;
        }
        self.turned_away += 1;
        false
    }

    /// Notes that a function was compiled, or keeps its `code` if one with this key was compiled before.
    pub(crate) fn compiled(&mut self, key: CodeKey, code: &Gc<CodeBlock>, once: CompiledOnce) {
        if self.codes.contains_key(&key)
            || self.code_notes.contains_key(&key) && self.has_a_place()
        {
            let source = self.source_to_keep(&once.source());
            if let Some(kept) = KeptCode::new(code, &once, source) {
                self.keep_code(key, kept);
            }
        }
        self.make_room_for_a_note();
        let note = Ephemeron::new(code, Box::new(once));
        if self.code_notes.insert(key, note).is_none() {
            self.own.add(NOTE);
        }
    }

    fn make_room_for_a_note(&mut self) {
        if self.notes() >= MAX_NOTES {
            self.drop_notes();
        }
    }

    fn notes(&self) -> usize {
        self.script_notes.len() + self.code_notes.len()
    }

    fn drop_notes(&mut self) {
        let notes = self.notes();
        self.script_notes.clear();
        self.code_notes.clear();
        self.own.remove(notes * NOTE);
    }

    /// Keeps the code of a function in place of an earlier one with this key.
    fn keep_code(&mut self, key: CodeKey, kept: KeptCode) {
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
        let now = LastUse {
            of: used,
            turned_away: self.turned_away,
        };
        self.uses.insert(self.last_use, now);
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
        while self.own.is_too_much() {
            // The notes get no more than half of the room.
            if let Some((_, oldest)) = self.uses.first_key_value()
                && 2 * NOTE * self.notes() <= self.own.get()
            {
                self.remove(oldest.of);
            } else if self.notes() > 0 {
                self.drop_notes();
            } else {
                break;
            }
        }
    }

    /// Drops all.
    pub(crate) fn clear(&mut self) {
        self.drop_notes();
        while let Some((_, oldest)) = self.uses.first_key_value() {
            self.remove(oldest.of);
        }
    }

    /// How many functions have their code kept.
    #[cfg(test)]
    pub(crate) fn kept_codes(&self) -> usize {
        self.codes.len()
    }

    /// How many functions are noted, with or without their code.
    #[cfg(test)]
    pub(crate) fn noted_codes(&self) -> usize {
        self.code_notes.len()
    }

    /// How many scripts are noted.
    #[cfg(test)]
    pub(crate) fn noted_scripts(&self) -> usize {
        self.script_notes.len()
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
