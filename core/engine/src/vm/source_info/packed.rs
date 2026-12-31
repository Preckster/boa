//! The table of source positions of a function, packed.
//!
//! This file belongs to the topic `packed-places` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.
//!
//! An entry is the difference to the entry before it, in numbers of variable length (7 bits in each byte,
//! the top bit says that another byte follows):
//!
//! - the difference of the `pc`, times 2, plus 1 if the line is another one;
//! - if the line is another one, the difference of the line;
//! - the difference of the column, plus 1. A 0 stands for no position, which leaves line and column as they
//!   were for the entry after it.
//!
//! Differences that can be negative have their sign in the lowest bit. Most entries take 2 or 3 bytes.
//!
//! The entries are in blocks of [`BLOCK`]. The first entry of a block is the difference to nothing, so a
//! block can be read on its own, and [`find`] reads one block only. The table begins with the number of
//! blocks after the first one and, for each of them, the offset of its first byte in the entries (4 bytes).
//! A table of one block is a 0 and its entries.

use std::iter::FusedIterator;

use boa_ast::Position;

use super::Entry;

/// How many entries a block has. All but the last one are full.
pub(super) const BLOCK: usize = 32;

/// What an entry is the difference to.
#[derive(Debug, Default, Clone, Copy)]
struct Before {
    pc: u32,
    line: u32,
    column: u32,
}

fn write(bytes: &mut Vec<u8>, mut number: u64) {
    while number >= 0x80 {
        bytes.push(number as u8 | 0x80);
        number >>= 7;
    }
    bytes.push(number as u8);
}

#[inline]
fn read(bytes: &[u8], at: &mut usize) -> u64 {
    let mut number = 0;
    let mut shift = 0;
    loop {
        let byte = bytes[*at];
        *at += 1;
        number |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return number;
        }
        shift += 7;
    }
}

/// The difference from `before` to `number`, with the sign in the lowest bit.
fn difference(number: u32, before: u32) -> u64 {
    let difference = i64::from(number) - i64::from(before);
    ((difference << 1) ^ (difference >> 63)) as u64
}

/// The number that is `difference` from `before`.
fn add(before: u32, difference: u64) -> u32 {
    let difference = (difference >> 1) as i64 ^ -((difference & 1) as i64);
    (i64::from(before) + difference) as u32
}

/// The table of `entries`, which are in the order of their `pc`. Nothing if there are none.
pub(super) fn pack(entries: impl Iterator<Item = Entry>) -> Option<Box<[u8]>> {
    let mut entries = entries.peekable();
    entries.peek()?;

    // The number of blocks after the first one, which is not known yet.
    let mut bytes = Vec::with_capacity(1 + 3 * entries.size_hint().0);
    bytes.push(0);
    let mut offsets = Vec::new();
    let mut before = Before::default();

    for (index, entry) in entries.enumerate() {
        if index % BLOCK == 0 && index != 0 {
            let offset = u32::try_from(bytes.len() - 1).expect("a table is shorter than 4 GiB");
            offsets.extend_from_slice(&offset.to_le_bytes());
            before = Before::default();
        }
        debug_assert!(
            entry.pc >= before.pc,
            "the entries are in the order of the pc"
        );
        let pc = u64::from(entry.pc.wrapping_sub(before.pc)) << 1;
        before.pc = entry.pc;

        let Some(position) = entry.position else {
            write(&mut bytes, pc);
            write(&mut bytes, 0);
            continue;
        };
        let (line, column) = (position.line_number(), position.column_number());
        if line == before.line {
            write(&mut bytes, pc);
        } else {
            write(&mut bytes, pc | 1);
            write(&mut bytes, difference(line, before.line));
            before.line = line;
        }
        write(&mut bytes, difference(column, before.column) + 1);
        before.column = column;
    }

    if !offsets.is_empty() {
        let mut blocks = Vec::new();
        write(&mut blocks, (offsets.len() / 4) as u64);
        blocks.append(&mut offsets);
        bytes.splice(..1, blocks);
    }
    Some(bytes.into_boxed_slice())
}

/// The number of blocks of `table`, the offsets of all but the first, and the entries.
fn parts(table: &[u8]) -> (usize, &[u8], &[u8]) {
    let mut at = 0;
    let after_the_first = read(table, &mut at) as usize;
    let (offsets, entries) = table[at..].split_at(4 * after_the_first);
    (after_the_first + 1, offsets, entries)
}

/// The entries of a table, from the first one.
#[derive(Debug, Clone)]
pub(crate) struct Entries<'a> {
    bytes: &'a [u8],
    at: usize,
    /// How many were read since a block began.
    in_block: usize,
    before: Before,
}

impl<'a> Entries<'a> {
    /// Those of `table`, or none.
    pub(crate) fn new(table: Option<&'a [u8]>) -> Self {
        Self::from(table.map_or(&[], |table| parts(table).2))
    }

    /// Those from the begin of a block on.
    fn from(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            at: 0,
            in_block: 0,
            before: Before::default(),
        }
    }
}

impl Iterator for Entries<'_> {
    type Item = Entry;

    #[inline]
    fn next(&mut self) -> Option<Entry> {
        if self.at == self.bytes.len() {
            return None;
        }
        if self.in_block == BLOCK {
            self.in_block = 0;
            self.before = Before::default();
        }
        self.in_block += 1;

        let first = read(self.bytes, &mut self.at);
        let before = &mut self.before;
        before.pc = before.pc.wrapping_add((first >> 1) as u32);
        if first & 1 != 0 {
            before.line = add(before.line, read(self.bytes, &mut self.at));
        }
        let column = read(self.bytes, &mut self.at);
        let position = (column != 0).then(|| {
            before.column = add(before.column, column - 1);
            Position::new(before.line, before.column)
        });
        Some(Entry {
            pc: before.pc,
            position,
        })
    }
}

impl FusedIterator for Entries<'_> {}

/// The position of the last entry that is at `pc` or before it.
pub(super) fn find(table: &[u8], pc: u32) -> Option<Position> {
    let (blocks, offsets, entries) = parts(table);
    let start = |block: usize| {
        block.checked_sub(1).map_or(0, |index| {
            let offset = offsets[4 * index..][..4].try_into().expect("4 bytes");
            u32::from_le_bytes(offset) as usize
        })
    };

    // The last block that does not begin after `pc`, or the first one.
    let (mut low, mut high) = (0, blocks);
    while high - low > 1 {
        let middle = low.midpoint(high);
        // A block begins with the whole `pc` of its first entry.
        if (read(entries, &mut start(middle)) >> 1) as u32 <= pc {
            low = middle;
        } else {
            high = middle;
        }
    }

    Entries::from(&entries[start(low)..])
        .take(BLOCK)
        .take_while(|entry| entry.pc <= pc)
        .last()
        .and_then(|entry| entry.position)
}
