use std::{
    fmt::Display,
    path::{Path, PathBuf},
    rc::Rc,
};

use boa_ast::Position;

mod builder;
mod packed;

use boa_gc::{Finalize, Trace};
use boa_string::JsString;
pub(crate) use builder::SourceMapBuilder;
pub(crate) use packed::Entries;

use crate::SpannedSourceText;

#[cfg(test)]
mod tests;

/// Source information. It lies in its code block.
#[derive(Debug, Default, Clone, Finalize, Trace)]
// SAFETY: Nothing in it needs tracing, so this is safe.
#[boa_gc(unsafe_empty_trace)]
pub(crate) struct SourceInfo {
    map: SourceMap,
    function_name: JsString,
    text_spanned: SpannedSourceText,
}

impl SourceInfo {
    pub(crate) fn new(
        source_map: SourceMap,
        function_name: JsString,
        source_text_spanned: SpannedSourceText,
    ) -> Self {
        Self {
            map: source_map,
            function_name,
            text_spanned: source_text_spanned,
        }
    }

    pub(crate) fn map(&self) -> &SourceMap {
        &self.map
    }

    pub(crate) fn function_name(&self) -> &JsString {
        &self.function_name
    }

    pub(crate) fn text_spanned(&self) -> &SpannedSourceText {
        &self.text_spanned
    }
}

/// Bytecode to source code mapping.
#[derive(Debug, Default, Clone)]
pub(crate) struct SourceMap {
    /// Packed (see [`packed`]) and shared as the instructions are. `None` if there are none, as in a function
    /// that waits for its first call.
    entries: Option<Rc<[u8]>>,
    path: SourcePath,
}

impl SourceMap {
    pub(crate) fn new(entries: impl IntoIterator<Item = Entry>, path: SourcePath) -> Self {
        let mut entries: Vec<Entry> = entries.into_iter().collect();
        if !entries.is_sorted_by_key(Entry::pc) {
            entries = in_order(&entries);
        }
        let entries = packed::pack(entries.into_iter()).map(Rc::from);
        Self::of_shared(entries, path)
    }

    pub(crate) const fn of_shared(entries: Option<Rc<[u8]>>, path: SourcePath) -> Self {
        Self { entries, path }
    }

    /// The table as it is kept. Two tables with the same entries are the same bytes.
    pub(crate) fn shared_entries(&self) -> Option<Rc<[u8]>> {
        self.entries.clone()
    }

    pub(crate) fn entries(&self) -> Entries<'_> {
        Entries::new(self.entries.as_deref())
    }

    pub(crate) fn find(&self, pc: u32) -> Option<Position> {
        packed::find(self.entries.as_deref()?, pc)
    }

    pub(crate) fn path(&self) -> &SourcePath {
        &self.path
    }
}

/// The builder does not always list the entries in the order of their `pc`. This is the list in that order that
/// has the same position at every `pc` as [`search`] finds in `entries`, which is what a lookup has always given.
fn in_order(entries: &[Entry]) -> Vec<Entry> {
    let mut starts: Vec<u32> = entries.iter().map(Entry::pc).collect();
    starts.sort_unstable();
    starts.dedup();
    starts
        .into_iter()
        .map(|pc| Entry {
            pc,
            position: search(entries, pc),
        })
        .collect()
}

/// The binary search that a lookup was before the table was packed. It only compares `pc` with the `pc` of
/// entries, so what it finds changes nowhere but at those.
fn search(entries: &[Entry], pc: u32) -> Option<Position> {
    if pc < entries.first()?.pc {
        return None;
    }

    let mut low = 0;
    let mut high = entries.len() - 1;
    while low <= high {
        let mid = low.midpoint(high);
        let end = entries.get(mid + 1).map_or(u32::MAX, |entry| entry.pc);
        if pc < entries[mid].pc {
            high = mid;
        } else if pc >= end {
            low = mid + 1;
        } else {
            return entries[mid].position;
        }
    }
    entries.last().and_then(Entry::position)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Represents the start of a bytecode range that falls under the given position.
    ///
    /// The end of the range is the pc of the next entry.
    /// If the entry is the last, the end of the range is [`u32::MAX`].
    pub(crate) pc: u32,

    /// Source code [`Position`].
    pub(crate) position: Option<Position>,
}

impl Entry {
    pub(crate) const fn pc(&self) -> u32 {
        self.pc
    }

    pub(crate) const fn position(&self) -> Option<Position> {
        self.position
    }
}

/// The Path and type of [`boa_engine::Source`]. This applies to functions and objects.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum SourcePath {
    /// There was no source associated with this call.
    #[default]
    None,
    /// The source is from an `eval()` call.
    // TODO: Could add more information, like path in which the eval is located.
    Eval,
    /// The source is from a `JSON.parse()` call.
    // TODO: Could add more information, like path in which the JSON.parse is located.
    Json,
    /// The source is from a file or module. This contains the [`Path`] of the
    /// module (e.g. the absolute file path).
    Path(Rc<Path>),
}

impl From<Option<PathBuf>> for SourcePath {
    fn from(value: Option<PathBuf>) -> Self {
        match value {
            None => Self::None,
            Some(path) => Self::Path(path.into()),
        }
    }
}

impl From<Option<Rc<Path>>> for SourcePath {
    fn from(value: Option<Rc<Path>>) -> Self {
        match value {
            None => Self::None,
            Some(path) => Self::Path(path),
        }
    }
}

impl Display for SourcePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SourcePath::None => f.write_str("unknown at "),
            SourcePath::Eval => f.write_str("eval at "),
            SourcePath::Json => f.write_str("json at "),
            SourcePath::Path(path) => write!(f, "{}", path.display()),
        }
    }
}

/// A struct containing information about native source code.
///
/// # Note
///
/// If the `native-backtrace` feature is not enabled the this becomes [zero sized type][zst].
///
/// [zst]: https://doc.rust-lang.org/nomicon/exotic-sizes.html#zero-sized-types-zsts
#[derive(Debug, Clone, Copy)]
pub struct NativeSourceInfo {
    #[cfg(feature = "native-backtrace")]
    inner: &'static std::panic::Location<'static>,

    #[cfg(not(feature = "native-backtrace"))]
    inner: std::marker::PhantomData<()>,
}

impl NativeSourceInfo {
    /// Returns the source location of the caller of this function.
    ///
    /// If that function’s caller is annotated with `#[track_caller]`, then its call
    /// location will be returned, and so on up the stack to the first call within
    /// a non-tracked function body.
    #[inline]
    #[must_use]
    #[cfg_attr(feature = "native-backtrace", track_caller)]
    pub const fn caller() -> Self {
        Self {
            #[cfg(feature = "native-backtrace")]
            inner: std::panic::Location::caller(),

            #[cfg(not(feature = "native-backtrace"))]
            inner: std::marker::PhantomData,
        }
    }

    /// Return a [`std::panic::Location`].
    ///
    /// # Note
    ///
    /// If the `native-backtrace` feature is not enabled, then this always returns [`None`].
    #[inline]
    #[must_use]
    pub const fn as_location(self) -> Option<&'static std::panic::Location<'static>> {
        #[cfg(feature = "native-backtrace")]
        return Some(self.inner);

        #[cfg(not(feature = "native-backtrace"))]
        return None;
    }
}
