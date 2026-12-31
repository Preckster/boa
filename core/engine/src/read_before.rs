//! What a context keeps of the scripts that it has read, for when it reads one of them again.
//!
//! This file belongs to the topic `read-before` of the Preckster fork of Boa (see `PRECK.md`). It is
//! not part of Boa 0.22.0.
//!
//! A page with frames of one origin runs the same script in each of them, and each time the script was
//! checked again. Here the table of the check is kept.
//!
//! The text of a script is not held twice: whoever reads it again takes the source that is there, from what is
//! kept or from the page that read it before.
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
//! number of bytes. A text that a page holds is there anyway: it counts when the last such page is gone. A context
//! can drop only what it keeps itself, so it never keeps more than it leaves free: the next one always finds room.
//! What was not used for the longest time goes first. A name that several entries hold counts once
//! (`read_before/names.rs`).
//!
//! The host can give one context more room
//! ([`Context::set_more_for_read_scripts`](crate::Context::set_more_for_read_scripts)), as a browser does for the
//! tab in front. What such a context keeps counts among what all share as it would without the room, and only what
//! has no place there fills the room. If the others come to need more, some of it moves into the room. So a context
//! that keeps little loses nothing when the room is taken back. What filled the room goes then, and never counts
//! among what all share: no other context has to drop anything because the room is taken back.
//!
//! A page that has more functions than there is room for reads them in the same order each time. If each new one
//! took the place of the oldest, every one would go right before it is needed. So a script or a function takes a
//! place only from one that was not used since it was itself wanted the time before.
//!
//! The host can ask for more ([`Context::set_keep_what_is_read_once`](crate::Context::set_keep_what_is_read_once)):
//! then scripts and functions that were read once are kept when their page leaves, but only while there is room, and
//! those first that the page needed first. The same goes for what was read twice and finds no place. All of these go
//! before anything with a place.
//!
//! With the table of a script goes the finished code of its top level: see `bytecompiler/whole.rs`.

mod names;

pub(crate) use names::Held;

use std::{
    cell::Cell,
    collections::BTreeMap,
    hash::{BuildHasher, Hash, Hasher, RandomState},
    num::NonZeroU64,
    rc::{Rc, Weak},
};

use boa_ast::function::FunctionTable;
use boa_gc::{Ephemeron, Gc, Trace};
use boa_parser::check::{self, Goal};
use rustc_hash::{FxHashMap, FxHasher};

use self::names::SharedNames;
use crate::{
    bytecompiler::{CodeKey, CompiledOnce, KeptCode, LateFunction, WholeCode, WholeOnce},
    optimizer::OptimizerOptions,
    spanned_source_text::{SourceId, SourceText, WeakSourceText, texts_left_by_pages},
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

    /// How many bytes all contexts of the process keep together, beside what the host gave single ones.
    const LIMIT: usize = 32 << 20;

    #[cfg(not(test))]
    mod counts {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

        static BYTES: AtomicUsize = AtomicUsize::new(0);
        static SHARED: AtomicUsize = AtomicUsize::new(0);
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

        pub(crate) fn add_shared(bytes: usize) {
            SHARED.fetch_add(bytes, Ordering::Relaxed);
        }

        pub(crate) fn remove_shared(bytes: usize) {
            SHARED.fetch_sub(bytes, Ordering::Relaxed);
        }

        pub(crate) fn shared() -> usize {
            SHARED.load(Ordering::Relaxed)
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
            static SHARED: Cell<usize> = const { Cell::new(0) };
            static FORGOTTEN: Cell<u64> = const { Cell::new(0) };
            static MAX: Cell<usize> = const { Cell::new(super::LIMIT) };
            static MOST_SHARED: Cell<usize> = const { Cell::new(0) };
            static TIMES_MORE_SHARED: Cell<usize> = const { Cell::new(0) };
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

        pub(crate) fn add_shared(bytes: usize) {
            SHARED.set(SHARED.get() + bytes);
            MOST_SHARED.set(MOST_SHARED.get().max(SHARED.get()));
            TIMES_MORE_SHARED.set(TIMES_MORE_SHARED.get() + 1);
        }

        /// How often [`shared`] went up.
        pub(crate) fn times_more_shared() -> usize {
            TIMES_MORE_SHARED.get()
        }

        pub(crate) fn remove_shared(bytes: usize) {
            SHARED.set(SHARED.get().checked_sub(bytes).expect("it was added"));
        }

        pub(crate) fn shared() -> usize {
            SHARED.get()
        }

        /// The most that [`shared`] was since this was last asked.
        pub(crate) fn most_shared() -> usize {
            MOST_SHARED.replace(SHARED.get())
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
#[derive(Debug, Default)]
struct OwnBytes {
    bytes: Cell<usize>,
    /// How many of them count among what all contexts share. The others fill the room of this context.
    shared: Cell<usize>,
    /// How large that room is, which the host gave this context beside what all share.
    more: Cell<usize>,
    /// Bytes that have just come and are not shared out yet: [`Self::arrive`].
    arriving: Cell<usize>,
}

impl OwnBytes {
    fn add(&self, bytes: usize) {
        kept_bytes::add(bytes);
        self.bytes.set(self.bytes.get() + bytes);
        self.share(self.shared.get() + bytes);
    }

    /// Adds bytes that the others do not see before [`Self::have_arrived`], so that what is too much can go first.
    fn arrive(&self, bytes: usize) {
        kept_bytes::add(bytes);
        self.bytes.set(self.bytes.get() + bytes);
        self.arriving.set(self.arriving.get() + bytes);
    }

    /// Lets the others see them, as far as they do not fill the room. Moves into it what the others need now.
    fn have_arrived(&self) {
        self.share(self.shared.get() + self.arriving.take());
    }

    fn remove(&self, bytes: usize) {
        kept_bytes::remove(bytes);
        self.bytes.set(self.bytes.get() - bytes);
        self.settle();
    }

    fn set_more(&self, more: usize) {
        self.more.set(more);
        self.settle();
    }

    /// Moves what the others need now into the room. Nothing ever comes back from there, or the others would have
    /// less room without anything new: only new bytes make the shared part larger.
    fn settle(&self) {
        self.share(self.shared.get());
    }

    /// Counts `at_most` so many bytes among what all share: no more than this context would get without its room,
    /// but always what the room does not hold.
    fn share(&self, at_most: usize) {
        let bytes = self.bytes.get();
        let free = kept_bytes::limit().saturating_sub(self.others()) / 2;
        let now = at_most
            .min(bytes)
            .min(free)
            .max(bytes.saturating_sub(self.more.get() + self.arriving.get()));
        let before = self.shared.replace(now);
        if now > before {
            kept_bytes::add_shared(now - before);
        } else {
            kept_bytes::remove_shared(before - now);
        }
    }

    fn get(&self) -> usize {
        self.bytes.get()
    }

    /// How many of them count among what all share.
    fn shared(&self) -> usize {
        self.shared.get()
    }

    /// What the other contexts count for among what all share.
    fn others(&self) -> usize {
        kept_bytes::shared().saturating_sub(self.shared.get())
    }

    /// Whether the context may keep so many bytes in all. If one context is alone, it gets half of what all share;
    /// of several that all read much, each gets as much as is left over for the next.
    fn may_be(&self, bytes: usize) -> bool {
        2 * bytes.saturating_sub(self.more.get()) + self.others() <= kept_bytes::limit()
    }

    /// Whether the context keeps more than is free.
    fn is_too_much(&self) -> bool {
        !self.may_be(self.bytes.get())
    }

    /// Whether it would not be too much with so many bytes more.
    fn has_room_for(&self, bytes: usize) -> bool {
        self.may_be(self.bytes.get() + bytes)
    }

    /// The most that the context can ever keep, if it is alone.
    fn most(&self) -> usize {
        kept_bytes::limit() / 2 + self.more.get()
    }
}

/// How many bytes all contexts of this process keep of scripts, modules and functions that were read, for when
/// one of them is read again. A source text counts from when no page holds it any more and its context next reads
/// a script, compiles a function or runs its jobs.
#[must_use]
pub fn kept_script_bytes() -> usize {
    kept_bytes::get()
}

/// Asks every context of this process to drop what it keeps of the scripts, modules and functions that were
/// read. From now on none is used again. Each context lets go of it when it next reads a script, compiles a
/// function or runs its jobs; [`Context::tidy_read_scripts`](crate::Context::tidy_read_scripts) does it at once.
///
/// A script that was read before this and runs after it still takes the code that was found for it. Only its own
/// page can tell.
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
    /// When it was wanted before, if it was.
    before: Option<u64>,
}

impl ToKeep {
    /// What [`ReadBefore::compiled_whole`] needs of the script, whose functions are in `table`.
    pub(crate) fn wanted(self, table: &Rc<FunctionTable>) -> Wanted {
        Wanted {
            key: self.key,
            table: table.clone(),
            before: self.before,
        }
    }
}

/// A script whose finished code is to be given to [`ReadBefore::compiled_whole`].
#[derive(Clone, Debug)]
pub(crate) struct Wanted {
    pub(crate) key: Key,
    pub(crate) table: Rc<FunctionTable>,
    /// As in [`ToKeep`].
    before: Option<u64>,
}

/// What [`ReadBefore::table`] knows of a script.
#[derive(Debug)]
pub(crate) enum Reading {
    /// It is too short to be kept, or another text has its hash.
    Alone,
    /// It is to be given to [`ReadBefore::keep`].
    New(ToKeep),
    /// It was read before.
    Again {
        wanted: Wanted,
        text: SourceText,
        /// Its finished code, if that is kept or a page still has it.
        whole: Option<Rc<WholeCode>>,
    },
}

/// What is kept of a script or module, beside its text.
#[derive(Debug)]
struct KeptScript {
    table: Rc<FunctionTable>,
    whole: Option<Rc<WholeCode>>,
}

/// Whether an entry has a place, and when it was used last. One without a place goes before all that have one.
type LastUse = (bool, u64);

/// Where some code is, with what others need to take it. Of the pages that have it one can stay while others come
/// and go, or each can leave before the next one. So two are known, and who takes a copy fills a gap.
#[derive(Debug)]
struct Holders<T: Trace + 'static> {
    first: Ephemeron<CodeBlock, Box<T>>,
    last: Option<Ephemeron<CodeBlock, Box<T>>>,
}

impl<T: Trace> Holders<T> {
    fn new(code: &Gc<CodeBlock>, once: T) -> Self {
        Self {
            first: Ephemeron::new(code, Box::new(once)),
            last: None,
        }
    }

    /// One that is still there.
    fn get(&self) -> Option<&Ephemeron<CodeBlock, Box<T>>> {
        [Some(&self.first), self.last.as_ref()]
            .into_iter()
            .flatten()
            .find(|holder| holder.has_value())
    }

    /// Whether one of the two is missing. A page with many frames takes the same code again and again, and a note
    /// for each would cost more than it gives.
    fn has_place(&self) -> bool {
        !(self.first.has_value() && self.last.as_ref().is_some_and(Ephemeron::has_value))
    }

    /// Notes another one, which is the last now.
    fn add(&mut self, code: &Gc<CodeBlock>, once: T) {
        let new = Ephemeron::new(code, Box::new(once));
        let before = self.last.replace(new);
        if !self.first.has_value()
            && let Some(first) = before
                .filter(Ephemeron::has_value)
                .or_else(|| self.last.take())
        {
            self.first = first;
        }
    }
}

/// The page that leaves, for [`ReadBefore::make_room`].
#[derive(Clone, Copy, Debug)]
struct Leaving {
    /// When it first wanted something that is not kept yet. What was last used before gives way to it.
    first: u64,
    /// What the entries without a place take that do not give way, at least.
    stays: usize,
}

/// Where the text and the table of a script are that was read once.
#[derive(Debug)]
struct ScriptNote {
    text: WeakSourceText,
    table: Weak<FunctionTable>,
    /// The code of its top level, once that is compiled.
    whole: Option<Holders<WholeOnce>>,
    /// [`ReadBefore::last_use`] when it was last wanted and was not kept.
    wanted: u64,
}

/// Where the code of a function is that was compiled once.
#[derive(Debug)]
struct CodeNote {
    code: Holders<CompiledOnce>,
    /// As in [`ScriptNote`].
    wanted: u64,
}

#[derive(Debug)]
struct Entry<T> {
    kept: T,
    /// Its place in [`ReadBefore::uses`].
    used: LastUse,
    held: Held,
    source: SourceId,
}

/// A source that entries hold.
#[derive(Debug)]
struct Source {
    text: SourceText,
    /// How many entries hold it.
    entries: usize,
    /// How many of them have a place.
    placed: usize,
    /// What it takes, with the table of its functions.
    bytes: usize,
    /// Whether that counts: no page held it when this was last looked at.
    counts: bool,
}

#[derive(Debug, Clone, Copy)]
enum Used {
    Script(Key),
    Code(CodeKey),
}

/// Where the hashes of the texts start: another number in each context. That does not keep a page from making two
/// texts with one hash, since some pairs collide wherever [`FxHasher`] starts. The second one is then read as if
/// nothing were kept, and only realms of that page's own group can meet the two. A hash only finds a text, and then
/// the whole text is compared: it has to be quick, since a page reads millions of units.
#[derive(Debug)]
struct Seed(u64);

impl Default for Seed {
    fn default() -> Self {
        Self(RandomState::new().hash_one(0))
    }
}

impl Seed {
    fn hash(&self, units: &[u16]) -> u64 {
        let mut hasher = FxHasher::default();
        hasher.write_u64(self.0);
        units.hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Debug, Default)]
pub(crate) struct ReadBefore {
    /// How much is kept here.
    own: OwnBytes,
    /// The names of the entries.
    names: SharedNames,
    seed: Seed,
    scripts: FxHashMap<Key, Entry<KeptScript>>,
    /// The finished code of functions by their text.
    codes: FxHashMap<CodeKey, Entry<Box<KeptCode>>>,
    /// What was read, by the last page that had to do it by itself. If something of the two tables above had to
    /// go, it can be kept again from here while that page is there.
    script_notes: FxHashMap<Key, ScriptNote>,
    code_notes: FxHashMap<CodeKey, CodeNote>,
    /// A source that is in here is alive, so no other one has its address.
    sources: FxHashMap<SourceId, Source>,
    /// What the entries with a place take, as if no page held their texts: so that those that are there when the
    /// pages have left are the ones that are needed most.
    placed: usize,
    /// What the sources take that do not count, since a page holds them.
    held_by_pages: usize,
    /// All entries, the one first that was not used for the longest time.
    uses: BTreeMap<LastUse, Used>,
    /// Goes up with each use of an entry, and each time that something is wanted which is not kept.
    last_use: u64,
    /// `kept_bytes::forgotten` when this was last emptied.
    forgotten: u64,
    /// Whether what was read once is kept while there is room.
    keeps_once: bool,
    /// [`texts_left_by_pages`] when the sources were last looked at.
    left: u64,
}

impl ReadBefore {
    /// The table of the functions of `units`, a script or a module: the one from the last time, or what
    /// the check makes now. With a new table comes what [`Self::keep`] needs.
    pub(crate) fn table(
        &mut self,
        group: ReaderGroup,
        units: &[u16],
        goal: Goal,
    ) -> Option<(Rc<FunctionTable>, Reading)> {
        self.tidy();
        let check = || check::functions(units, goal, 0).map(Rc::new);
        let alone = || Some((check()?, Reading::Alone));
        if units.len() < MIN_SCRIPT {
            return alone();
        }
        let key = (group, self.seed.hash(units), units.len(), goal);
        self.last_use += 1;
        let now = self.last_use;
        if let Some(script) = self.scripts.get_mut(&key)
            && let Some(source) = self.sources.get_mut(&script.source)
        {
            // The hash only finds the script. This decides.
            if !source.text.is(units) {
                return alone();
            }
            // The page that reads it now holds it.
            let text = source.text.held_by(false);
            if std::mem::replace(&mut source.counts, false) {
                self.own.remove(source.bytes);
                self.held_by_pages += source.bytes;
            }
            let table = script.kept.table.clone();
            let whole = script.kept.whole.clone();
            let wanted = Wanted {
                key,
                table: table.clone(),
                before: Some(script.used.1),
            };
            self.used_again(Used::Script(key), now);
            return Some((table, self.again(wanted, text, whole)));
        }
        let mut before = None;
        if let Some(note) = self.script_notes.get_mut(&key) {
            let wanted = std::mem::replace(&mut note.wanted, now);
            if let Some(text) = note.text.upgrade()
                && let Some(table) = note.table.upgrade()
            {
                if !text.is(units) {
                    return alone();
                }
                self.keep_script(key, table.clone(), &text, wanted);
                let wanted = Wanted {
                    key,
                    table: table.clone(),
                    before: Some(wanted),
                };
                return Some((table, self.again(wanted, text, None)));
            }
            before = Some(wanted);
        }
        Some((check()?, Reading::New(ToKeep { key, before })))
    }

    /// A script that was read before. If its finished code is not kept, it is made from that of a page.
    fn again(&mut self, wanted: Wanted, text: SourceText, kept: Option<Rc<WholeCode>>) -> Reading {
        let whole = kept.or_else(|| {
            let whole = Rc::new(self.whole_of_a_page(&wanted.key, &text, &wanted.table)?);
            self.keep_whole(&wanted, &text, || Some(whole.clone()));
            Some(whole)
        });
        Reading::Again {
            wanted,
            text,
            whole,
        }
    }

    /// The finished code of a script with the text `text`, if a page still has it.
    fn whole_of_a_page(
        &self,
        key: &Key,
        text: &SourceText,
        table: &Rc<FunctionTable>,
    ) -> Option<WholeCode> {
        let note = self.script_notes.get(key)?;
        let whole = note.whole.as_ref()?.get()?;
        let (once, code) = (whole.value()?, whole.key()?);
        // Another text can have this hash.
        if note.text.id() != text.id() {
            return None;
        }
        WholeCode::new(&code, &once, text, table)
    }

    /// Notes the code of the top level of a script or module, which was just compiled. It is kept if the script was
    /// wanted before too and it gets a place.
    pub(crate) fn compiled_whole(
        &mut self,
        wanted: &Wanted,
        source: &SourceText,
        code: &Gc<CodeBlock>,
        once: WholeOnce,
    ) {
        if wanted.before.is_some() {
            self.keep_whole(wanted, source, || {
                WholeCode::new(code, &once, source, &wanted.table).map(Rc::new)
            });
        }
        self.note_whole(wanted, source, code, once);
    }

    /// Notes the code of the top level of a script or module, for as long as it is there.
    pub(crate) fn note_whole(
        &mut self,
        wanted: &Wanted,
        source: &SourceText,
        code: &Gc<CodeBlock>,
        once: WholeOnce,
    ) {
        let Wanted { key, table, .. } = wanted;
        self.make_room_for_a_note();
        if let Some(note) = self.script_notes.get_mut(key) {
            if note.text.id() != source.id() {
                return;
            }
            match &mut note.whole {
                Some(whole) => whole.add(code, once),
                none => *none = Some(Holders::new(code, once)),
            }
            return;
        }
        let note = ScriptNote {
            text: source.downgrade(),
            table: Rc::downgrade(table),
            whole: Some(Holders::new(code, once)),
            wanted: self.last_use,
        };
        self.script_notes.insert(*key, note);
        self.own.add(NOTE);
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
        if !source.is(units) {
            return;
        }
        let ToKeep { key, before } = to_keep;
        self.make_room_for_a_note();
        let note = ScriptNote {
            text: source.downgrade(),
            table: Rc::downgrade(&table),
            whole: None,
            wanted: self.last_use,
        };
        if self.script_notes.insert(key, note).is_none() {
            self.own.add(NOTE);
        }
        if let Some(before) = before {
            self.keep_script(key, table, source, before);
        }
    }

    /// Keeps a script that was wanted `before` too, if it gets a place.
    fn keep_script(
        &mut self,
        key: Key,
        table: Rc<FunctionTable>,
        source: &SourceText,
        before: u64,
    ) {
        if let Some(place) = self.way_in(key.0, source, &table, &Held::default(), before) {
            self.add_script(key, table, source, None, place);
        }
    }

    fn add_script(
        &mut self,
        key: Key,
        table: Rc<FunctionTable>,
        source: &SourceText,
        whole: Option<Rc<WholeCode>>,
        place: bool,
    ) {
        let held = whole
            .as_ref()
            .map_or_else(Held::default, |whole| whole.held().clone());
        let Some((source, used)) = self.add(source, &table, &held, Used::Script(key), place) else {
            return;
        };
        let entry = Entry {
            kept: KeptScript { table, whole },
            used,
            held,
            source,
        };
        let earlier = self.scripts.insert(key, entry);
        debug_assert!(earlier.is_none(), "a script that is kept is not kept again");
        self.give_up_places();
        self.tidy();
    }

    /// Gives this context room for so many bytes that do not count among what all contexts share.
    ///
    /// If it gets less than before, what filled the rest goes first, while it still has that room. So this context
    /// never counts for more among what all share than it did, and the others keep what they have.
    ///
    /// The texts that pages hold count once those pages have left, as for any context: [`Self::tidy`] sees to that,
    /// also for pages that have left since it last looked.
    pub(crate) fn set_more(&mut self, bytes: usize) {
        if bytes < self.own.more.get() {
            // What counts there can get less meanwhile, if the others came to need more. It must not come back.
            self.drop_oldest_while(|kept| kept.own.get() > bytes + kept.own.shared());
        }
        self.own.set_more(bytes);
        self.give_up_places();
        self.drop_oldest_while(|kept| kept.own.is_too_much());
    }

    /// Goes up when a script or function is wanted that could be kept.
    pub(crate) const fn last_use(&self) -> u64 {
        self.last_use
    }

    /// Whether what was read once is kept while there is room.
    pub(crate) const fn set_keeps_once(&mut self, keeps_once: bool) {
        self.keeps_once = keeps_once;
    }

    /// Whether what realms of `group` read once is kept: a realm that shares with no other hardly reads a text
    /// twice.
    const fn keeps_once_for(&self, group: ReaderGroup) -> bool {
        self.keeps_once && matches!(group, ReaderGroup::Numbered(_))
    }

    /// Keeps the code of the top level of a script or module, which `make` gives, if the script is kept or can be,
    /// and if the code gets a place too.
    fn keep_whole(
        &mut self,
        wanted: &Wanted,
        source: &SourceText,
        make: impl FnOnce() -> Option<Rc<WholeCode>>,
    ) {
        let Wanted { key, table, before } = wanted;
        let key = *key;
        self.tidy();
        if let Some(script) = self.scripts.get(&key) {
            // Another text can have this hash, and a text can be read twice before it is compiled.
            if script.source != source.id() || !Rc::ptr_eq(&script.kept.table, table) {
                return;
            }
            let Some(whole) = make() else {
                return;
            };
            let (held, earlier, has_place) = (whole.held(), script.held.bytes(), script.used.0);
            let placed = self.names.placed_by(held).saturating_sub(earlier);
            let more = self.names.added_by(held).saturating_sub(earlier);
            if !(has_place && self.has_a_place(placed, before.unwrap_or(0))) {
                if !(self.keeps_once_for(key.0) && self.can_stay(more, self.last_use)) {
                    return;
                }
                if has_place {
                    self.give_up_place(Used::Script(key));
                }
            }
            self.put_whole(key, whole);
            return;
        }
        let of_source = self.bytes_of_source(source, table) + ENTRY;
        if self.keeps_once_for(key.0)
            && self.can_stay(of_source, self.last_use)
            && let Some(whole) = make()
            && self.can_stay(of_source + self.names.added_by(whole.held()), self.last_use)
        {
            self.add_script(key, table.clone(), source, Some(whole), false);
        }
    }

    /// Puts the finished code to a script that is kept.
    fn put_whole(&mut self, key: Key, whole: Rc<WholeCode>) {
        if let Some(script) = self.scripts.get_mut(&key) {
            let held = whole.held().clone();
            let earlier = std::mem::replace(&mut script.held, held.clone());
            // The new names first: most of the earlier ones are among them.
            self.own.add(held.bytes() + self.names.hold(&held));
            if script.used.0 {
                self.placed += held.bytes() + self.names.place(&held);
                self.placed -= earlier.bytes() + self.names.displace(&earlier);
            }
            self.own
                .remove(earlier.bytes() + self.names.let_go(&earlier));
            script.kept.whole = Some(whole);
        }
        self.give_up_places();
        self.tidy();
    }

    /// Keeps the scripts and functions that realms of `group` compiled and that are not kept yet, those first that
    /// they needed first, while there is room for them and their texts. A page that leaves takes its code with it.
    pub(crate) fn keep_code_of(&mut self, group: ReaderGroup) {
        self.tidy();
        if !self.keeps_once_for(group) {
            return;
        }
        let scripts = self.script_notes.iter().filter(|(key, note)| {
            let is_kept = |script: &Entry<KeptScript>| script.kept.whole.is_some();
            let is_there = |whole: &Holders<_>| whole.get().is_some();
            key.0 == group
                && note.whole.as_ref().is_some_and(is_there)
                && !self.scripts.get(key).is_some_and(is_kept)
        });
        let codes = self.code_notes.iter().filter(|(key, note)| {
            key.0 == group && note.code.get().is_some() && !self.codes.contains_key(key)
        });
        let mut left: Vec<_> = scripts
            .map(|(key, note)| (note.wanted, Used::Script(*key)))
            .chain(codes.map(|(key, note)| (note.wanted, Used::Code(*key))))
            .collect();
        left.sort_unstable_by_key(|(wanted, _)| *wanted);
        let Some(&(first, _)) = left.first() else {
            return;
        };
        let stays = self.uses.range((false, first)..(true, 0));
        let mut leaving = Leaving {
            first,
            stays: stays
                .map(|(_, which)| self.bytes_without_names(*which))
                .sum(),
        };
        for (_, which) in left {
            let is_kept = match which {
                Used::Script(key) => self.keep_script_of_a_page(key, &mut leaving),
                Used::Code(key) => self.keep_code_of_a_page(key, &mut leaving),
            };
            if is_kept == Some(false) {
                break;
            }
        }
    }

    /// Keeps the code of a script that a page still has. `Some(false)` if there is no room for it beside its text,
    /// `None` if there is none for the text either, or if the code cannot be had.
    fn keep_script_of_a_page(&mut self, key: Key, leaving: &mut Leaving) -> Option<bool> {
        let note = self.script_notes.get(&key)?;
        let (text, table) = (note.text.upgrade()?, note.table.upgrade()?);
        if let Some(script) = self.scripts.get(&key)
            && script.source != text.id()
        {
            return None;
        }
        if !self.can_have_room(&text, &table, &Held::default(), leaving) {
            return None;
        }
        let whole = self.whole_of_a_page(&key, &text, &table)?;
        if !self.make_room(&text, &table, whole.held(), leaving) {
            return Some(false);
        }
        let whole = Rc::new(whole);
        if self.scripts.contains_key(&key) {
            self.put_whole(key, whole);
        } else {
            let of_text = self.text_needed(&text, &table);
            self.add_script(key, table, &text, Some(whole), false);
            leaving.stays += of_text + self.bytes_without_names(Used::Script(key));
        }
        Some(true)
    }

    /// [`Self::keep_script_of_a_page`] for a function.
    fn keep_code_of_a_page(&mut self, key: CodeKey, leaving: &mut Leaving) -> Option<bool> {
        let once = self.code_notes.get(&key)?.code.get()?.value()?;
        let (text, table) = (once.source(), once.table().clone());
        drop(once);
        if !self.sources.contains_key(&text.id())
            && !self.can_have_room(&text, &table, &Held::default(), leaving)
        {
            return None;
        }
        let holder = self.code_notes.get(&key)?.code.get()?;
        let (once, code) = (holder.value()?, holder.key()?);
        let kept = KeptCode::new(&code, &once)?;
        drop(once);
        if !self.make_room(&text, &table, kept.held(), leaving) {
            return Some(false);
        }
        let of_text = self.text_needed(&text, &table);
        self.keep_code(key, kept, false);
        leaving.stays += of_text + self.bytes_without_names(Used::Code(key));
        Some(true)
    }

    /// Whether there is room for `held` and the text beside all that is kept, when no page holds any of the texts.
    fn has_room_later(&self, text: &SourceText, table: &FunctionTable, bytes: usize) -> bool {
        let text = self.text_needed(text, table);
        self.own
            .may_be(self.own.get() + self.held_by_pages + text + bytes + ENTRY)
    }

    /// What the text and the table of its functions take once no page holds them, if nothing here holds them yet.
    fn text_needed(&self, text: &SourceText, table: &FunctionTable) -> usize {
        if self.sources.contains_key(&text.id()) {
            0
        } else {
            text.bytes() + table.heap_size()
        }
    }

    /// What an entry takes beside its text and the strings of its names.
    fn bytes_without_names(&self, which: Used) -> usize {
        let held = match which {
            Used::Script(key) => self.scripts.get(&key).map(|entry| &entry.held),
            Used::Code(key) => self.codes.get(&key).map(|entry| &entry.held),
        };
        held.map_or(0, |held| held.bytes() + ENTRY)
    }

    /// Whether there is room for `held` and the text if all goes that gives way to the page.
    fn can_have_room(
        &self,
        text: &SourceText,
        table: &FunctionTable,
        held: &Held,
        leaving: &Leaving,
    ) -> bool {
        let needed = self.text_needed(text, table) + self.names.placed_by(held) + ENTRY;
        !self.places_are_too_much(leaving.stays + needed)
    }

    /// Makes that room, if it helps that entries go which have no place and were last used before the page came.
    /// If all of them were not enough, none goes.
    fn make_room(
        &mut self,
        text: &SourceText,
        table: &FunctionTable,
        held: &Held,
        leaving: &Leaving,
    ) -> bool {
        if !self.can_have_room(text, table, held, leaving) {
            return false;
        }
        // Meanwhile `held` counts as one that has its names: what goes gives back only the others.
        let names = self.names.hold(held);
        let has_room = loop {
            if self.has_room_later(text, table, held.bytes() + names) {
                break true;
            }
            match self.uses.first_key_value() {
                Some((&(false, oldest), &which)) if oldest < leaving.first => self.remove(which),
                _ => break false,
            }
        };
        // With it go the names that only it has now.
        let left = self.names.let_go(held);
        self.own.remove(left - names);
        has_room
    }

    /// Whether something without a place can stay: there is room, or the oldest of its kind was last used `before`.
    /// That one goes then, so what is left of a page is not in the way of the next ones for ever.
    fn can_stay(&self, bytes: usize, before: u64) -> bool {
        self.own.has_room_for(bytes)
            || self
                .uses
                .first_key_value()
                .is_some_and(|((has_place, oldest), _)| !has_place && *oldest < before)
    }

    /// Whether a script or function that takes `held` beside its text can be kept, and then whether it has a place.
    /// It was wanted `before` too.
    fn way_in(
        &self,
        group: ReaderGroup,
        source: &SourceText,
        table: &FunctionTable,
        held: &Held,
        before: u64,
    ) -> Option<bool> {
        let is_placed = self
            .sources
            .get(&source.id())
            .is_some_and(|source| source.placed > 0);
        let text = if is_placed {
            0
        } else {
            source.bytes() + table.heap_size()
        };
        if self.has_a_place(text + self.names.placed_by(held) + ENTRY, before) {
            return Some(true);
        }
        let bytes = self.bytes_of_source(source, table) + self.names.added_by(held) + ENTRY;
        (self.keeps_once_for(group) && self.can_stay(bytes, self.last_use)).then_some(false)
    }

    /// Notes that an entry is used `now`. If it had no place it may get one.
    fn used_again(&mut self, which: Used, now: u64) {
        let (used, id, held) = match which {
            Used::Script(key) => {
                let entry = &self.scripts[&key];
                (entry.used, entry.source, entry.held.clone())
            }
            Used::Code(key) => {
                let entry = &self.codes[&key];
                (entry.used, entry.source, entry.held.clone())
            }
        };
        let source = &self.sources[&id];
        let text = if source.placed > 0 { 0 } else { source.bytes };
        let gets_place =
            !used.0 && self.has_a_place(text + self.names.placed_by(&held) + ENTRY, used.1);
        self.set_used(which, (used.0 || gets_place, now));
        if gets_place {
            self.place(id, &held);
            self.give_up_places();
        }
    }

    fn set_used(&mut self, which: Used, used: LastUse) {
        let of_entry = match which {
            Used::Script(key) => self.scripts.get_mut(&key).map(|entry| &mut entry.used),
            Used::Code(key) => self.codes.get_mut(&key).map(|entry| &mut entry.used),
        };
        if let Some(of_entry) = of_entry {
            self.uses.remove(of_entry);
            *of_entry = used;
            self.uses.insert(used, which);
        }
    }

    /// Counts an entry that holds `held` and the source `id` among those with a place.
    fn place(&mut self, id: SourceId, held: &Held) {
        self.placed += held.bytes() + self.names.place(held) + ENTRY;
        if let Some(source) = self.sources.get_mut(&id) {
            source.placed += 1;
            if source.placed == 1 {
                self.placed += source.bytes;
            }
        }
    }

    /// Takes back [`Self::place`].
    fn displace(&mut self, id: SourceId, held: &Held) {
        self.placed -= held.bytes() + self.names.displace(held) + ENTRY;
        if let Some(source) = self.sources.get_mut(&id) {
            source.placed -= 1;
            if source.placed == 0 {
                self.placed -= source.bytes;
            }
        }
    }

    /// Takes the place of an entry. It stays while there is room.
    fn give_up_place(&mut self, which: Used) {
        let (used, id, held) = match which {
            Used::Script(key) => {
                let entry = &self.scripts[&key];
                (entry.used, entry.source, entry.held.clone())
            }
            Used::Code(key) => {
                let entry = &self.codes[&key];
                (entry.used, entry.source, entry.held.clone())
            }
        };
        self.displace(id, &held);
        self.set_used(which, (false, used.1));
    }

    /// Takes the places of the entries that were not used for the longest time until all that have one fit.
    fn give_up_places(&mut self) {
        while self.places_are_too_much(0)
            && let Some((_, &oldest)) = self.uses.range((true, 0)..).next()
        {
            if self.keeps_once {
                self.give_up_place(oldest);
            } else {
                self.remove(oldest);
            }
        }
    }

    /// Whether the entries with a place would take more than is free with so many bytes more.
    fn places_are_too_much(&self, more: usize) -> bool {
        !self.own.may_be(self.placed + self.notes() * NOTE + more)
    }

    /// What `source` and its `table` add to what is counted.
    fn bytes_of_source(&self, source: &SourceText, table: &FunctionTable) -> usize {
        if source.is_held_by_a_page() || self.sources.contains_key(&source.id()) {
            0
        } else {
            source.bytes() + table.heap_size()
        }
    }

    /// Copies the code of an earlier function with this key for `function`, if it is kept or still there. In the
    /// second case it is kept from now on, if it gets a place.
    pub(crate) fn code(
        &mut self,
        key: CodeKey,
        function: &LateFunction,
        options: OptimizerOptions,
    ) -> Option<Gc<CodeBlock>> {
        self.tidy();
        self.last_use += 1;
        let now = self.last_use;
        if self.codes.contains_key(&key) {
            self.used_again(Used::Code(key), now);
            let copy = self.codes.get(&key)?.kept.copy_for(function, options)?;
            return Some(copy.0);
        }
        let note = self.code_notes.get(&key)?;
        let holder = note.code.get()?;
        let (once, code, before) = (holder.value()?, holder.key()?, note.wanted);
        let kept = KeptCode::new(&code, &once);
        drop(once);
        let kept = kept?;
        // If it is not taken it is compiled now, and `compiled` still needs to know when it was wanted before.
        let (code, ids) = kept.copy_for(function, options)?;
        if let Some(note) = self.code_notes.get_mut(&key) {
            if note.code.has_place() {
                note.code.add(&code, kept.once_for(function, ids));
            }
            note.wanted = now;
        }
        if let Some(place) = self.way_in_for(key, &kept, before) {
            self.keep_code(key, kept, place);
        }
        Some(code)
    }

    /// [`Self::way_in`] for a function.
    fn way_in_for(&self, key: CodeKey, kept: &KeptCode, before: u64) -> Option<bool> {
        self.way_in(key.0, &kept.source(), kept.table(), kept.held(), before)
    }

    /// Whether something that takes `bytes` with its text gets a place: there is room, or the oldest entry with a
    /// place was not used since this one was wanted `before`. Then this one is needed more often.
    fn has_a_place(&self, bytes: usize, before: u64) -> bool {
        !self.places_are_too_much(bytes)
            || self
                .uses
                .range((true, 0)..)
                .next()
                .is_some_and(|((_, oldest), _)| *oldest < before)
    }

    /// Notes that a function was compiled, or keeps its `code` if one with this key was compiled before.
    pub(crate) fn compiled(&mut self, key: CodeKey, code: &Gc<CodeBlock>, once: CompiledOnce) {
        let replaces = self.codes.contains_key(&key);
        let before = self.code_notes.get(&key).map(|note| note.wanted);
        // About as much as the others: what is not kept need not be made.
        let about = self.placed / self.uses.len().max(1);
        let may_be_kept = replaces
            || before.is_some_and(|before| {
                self.has_a_place(about, before)
                    || self.keeps_once_for(key.0) && self.can_stay(about, self.last_use)
            });
        if may_be_kept && let Some(kept) = KeptCode::new(code, &once) {
            let place = before.and_then(|before| self.way_in_for(key, &kept, before));
            if replaces || place.is_some() {
                self.keep_code(key, kept, place.unwrap_or(true));
            }
        }
        self.make_room_for_a_note();
        let note = CodeNote {
            code: Holders::new(code, once),
            wanted: self.last_use,
        };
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
    fn keep_code(&mut self, key: CodeKey, kept: KeptCode, place: bool) {
        self.remove(Used::Code(key));
        let held = kept.held().clone();
        let Some((source, used)) =
            self.add(&kept.source(), kept.table(), &held, Used::Code(key), place)
        else {
            return;
        };
        let entry = Entry {
            kept: Box::new(kept),
            used,
            held,
            source,
        };
        self.codes.insert(key, entry);
        self.give_up_places();
        self.tidy();
    }

    /// Counts an entry that holds `held`, the source `text` and its `table`, and has a `place` or not. Gives its
    /// source and its place in [`Self::uses`], or nothing if it can never have room.
    fn add(
        &mut self,
        text: &SourceText,
        table: &FunctionTable,
        held: &Held,
        used: Used,
        place: bool,
    ) -> Option<(SourceId, LastUse)> {
        let id = text.id();
        if let Some(source) = self.sources.get_mut(&id) {
            source.entries += 1;
        } else {
            let of_source = text.bytes() + table.heap_size();
            if of_source + self.names.added_by(held) + ENTRY > self.own.most() {
                return None;
            }
            let counts = !text.is_held_by_a_page();
            if counts {
                self.own.add(of_source);
            } else {
                self.held_by_pages += of_source;
            }
            let source = Source {
                text: text.held_by(true),
                entries: 1,
                placed: 0,
                bytes: of_source,
                counts,
            };
            self.sources.insert(id, source);
        }
        self.own.add(held.bytes() + self.names.hold(held) + ENTRY);
        if place {
            self.place(id, held);
        }
        self.last_use += 1;
        let last_use = (place, self.last_use);
        self.uses.insert(last_use, used);
        Some((id, last_use))
    }

    fn remove(&mut self, which: Used) {
        let removed = match which {
            Used::Script(key) => self
                .scripts
                .remove(&key)
                .map(|entry| (entry.used, entry.held, entry.source)),
            Used::Code(key) => self
                .codes
                .remove(&key)
                .map(|entry| (entry.used, entry.held, entry.source)),
        };
        let Some((used, held, id)) = removed else {
            return;
        };
        self.uses.remove(&used);
        if used.0 {
            self.displace(id, &held);
        }
        self.own
            .remove(held.bytes() + self.names.let_go(&held) + ENTRY);
        if let Some(source) = self.sources.get_mut(&id) {
            source.entries -= 1;
            if source.entries == 0 {
                if source.counts {
                    self.own.remove(source.bytes);
                } else {
                    self.held_by_pages -= source.bytes;
                }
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
        let left = texts_left_by_pages();
        if self.left != left {
            self.left = left;
            for source in self.sources.values_mut() {
                let counts = !source.text.is_held_by_a_page();
                if counts && !source.counts {
                    self.own.arrive(source.bytes);
                    self.held_by_pages -= source.bytes;
                } else if source.counts && !counts {
                    self.own.remove(source.bytes);
                    self.held_by_pages += source.bytes;
                }
                source.counts = counts;
            }
        }
        debug_assert_eq!(
            self.uses.len(),
            self.scripts.len() + self.codes.len(),
            "each entry has a use of its own, or it would never go"
        );
        self.drop_oldest_while(|kept| kept.own.is_too_much());
        self.own.have_arrived();
    }

    /// Drops the entries that were not used for the longest time, and the notes, while `is_too_much` says so.
    fn drop_oldest_while(&mut self, is_too_much: impl Fn(&Self) -> bool) {
        while is_too_much(self) {
            // The notes get no more than half of the room.
            if let Some((_, oldest)) = self.uses.first_key_value()
                && 2 * NOTE * self.notes() <= self.own.get()
            {
                self.remove(*oldest);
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
            self.remove(*oldest);
        }
        debug_assert_eq!(self.placed, 0, "what had a place gave it back");
        debug_assert_eq!(self.held_by_pages, 0, "no text is left");
        debug_assert!(self.names.is_empty(), "no name is left");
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

    /// How many scripts and modules have the code of their top level kept.
    #[cfg(test)]
    pub(crate) fn wholes(&self) -> usize {
        self.scripts
            .values()
            .filter(|script| script.kept.whole.is_some())
            .count()
    }

    /// Whether the source `text` is held.
    #[cfg(test)]
    pub(crate) fn holds(&self, text: &str) -> bool {
        self.sources
            .values()
            .any(|source| source.text.units().iter().copied().eq(text.encode_utf16()))
    }

    /// What the texts take that do not count.
    #[cfg(test)]
    pub(crate) fn held_by_pages(&self) -> usize {
        self.held_by_pages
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

#[cfg(test)]
mod tests {
    use super::{OwnBytes, kept_bytes};

    /// A context that has more than is free, since another one came, counts for all of it until it drops something.
    /// Else some of it would count for nobody once the other one has gone.
    #[test]
    fn what_the_room_does_not_hold_always_counts() {
        kept_bytes::set_limit(400);
        let (one, other) = (OwnBytes::default(), OwnBytes::default());
        for (more, shared) in [(0, 200), (50, 150)] {
            one.set_more(more);
            one.add(200);
            other.add(180);
            assert!(one.is_too_much());
            one.settle();
            assert_eq!(kept_bytes::shared(), shared + 180, "{more}");
            other.remove(180);
            one.settle();
            assert_eq!(kept_bytes::shared(), shared, "{more}");
            one.remove(200);
            assert_eq!((kept_bytes::get(), kept_bytes::shared()), (0, 0));
        }
    }
}
