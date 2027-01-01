use boa_ast::Position;

use super::{Entry, SourceMap, SourcePath, packed};

/// Looks up `pc` in the packed table of `entries`.
fn find_entry(entries: &[Entry], pc: u32) -> Option<Position> {
    SourceMap::new(entries.iter().copied(), SourcePath::None).find(pc)
}

#[test]
fn find_empty() {
    let entries = &[];

    assert_eq!(find_entry(entries, 0), None);
}

#[test]
fn find_unit_ranges() {
    let entries = &[
        Entry {
            pc: 0,
            position: Some((1, 1).into()),
        },
        Entry {
            pc: 1,
            position: Some((2, 1).into()),
        },
        Entry {
            pc: 2,
            position: Some((3, 1).into()),
        },
        Entry {
            pc: 3,
            position: Some((4, 1).into()),
        },
    ];

    assert_eq!(find_entry(entries, 0), Some((1, 1).into()));
    assert_eq!(find_entry(entries, 1), Some((2, 1).into()));
    assert_eq!(find_entry(entries, 2), Some((3, 1).into()));
    assert_eq!(find_entry(entries, 3), Some((4, 1).into()));

    assert_eq!(find_entry(entries, 4), Some((4, 1).into()));
    assert_eq!(find_entry(entries, u32::MAX), Some((4, 1).into()));
}

#[test]
fn find_before_first_entry() {
    let entries = &[Entry {
        pc: 10,
        position: Some((1, 1).into()),
    }];

    assert_eq!(find_entry(entries, 0), None);
    assert_eq!(find_entry(entries, 5), None);
    assert_eq!(find_entry(entries, 10), Some((1, 1).into()));
}

#[test]
fn find_past_last_entry() {
    let entries = &[Entry {
        pc: 0,
        position: Some((1, 1).into()),
    }];

    assert_eq!(find_entry(entries, 0), Some((1, 1).into()));
    assert_eq!(find_entry(entries, 10), Some((1, 1).into()));
    assert_eq!(find_entry(entries, u32::MAX), Some((1, 1).into()));
}

#[test]
fn find_wide_spaced_ranges_odd() {
    let entries = &[
        Entry {
            pc: 0,
            position: Some((1, 1).into()),
        },
        Entry {
            pc: 10,
            position: Some((2, 1).into()),
        },
        Entry {
            pc: 20,
            position: Some((3, 1).into()),
        },
        Entry {
            pc: 30,
            position: Some((4, 1).into()),
        },
    ];

    assert_eq!(find_entry(entries, 0), Some((1, 1).into()));
    assert_eq!(find_entry(entries, 5), Some((1, 1).into()));
    assert_eq!(find_entry(entries, 9), Some((1, 1).into()));

    assert_eq!(find_entry(entries, 10), Some((2, 1).into()));
    assert_eq!(find_entry(entries, 15), Some((2, 1).into()));
    assert_eq!(find_entry(entries, 19), Some((2, 1).into()));

    assert_eq!(find_entry(entries, 20), Some((3, 1).into()));
    assert_eq!(find_entry(entries, 25), Some((3, 1).into()));
    assert_eq!(find_entry(entries, 29), Some((3, 1).into()));

    assert_eq!(find_entry(entries, 30), Some((4, 1).into()));
    assert_eq!(find_entry(entries, 35), Some((4, 1).into()));
    assert_eq!(find_entry(entries, 39), Some((4, 1).into()));
}

#[test]
fn find_wide_spaced_ranges_even() {
    let entries = &[
        Entry {
            pc: 0,
            position: Some((1, 1).into()),
        },
        Entry {
            pc: 10,
            position: Some((2, 1).into()),
        },
        Entry {
            pc: 20,
            position: Some((3, 1).into()),
        },
        Entry {
            pc: 30,
            position: Some((4, 1).into()),
        },
        Entry {
            pc: 40,
            position: Some((5, 1).into()),
        },
    ];

    assert_eq!(find_entry(entries, 0), Some((1, 1).into()));
    assert_eq!(find_entry(entries, 5), Some((1, 1).into()));
    assert_eq!(find_entry(entries, 9), Some((1, 1).into()));

    assert_eq!(find_entry(entries, 10), Some((2, 1).into()));
    assert_eq!(find_entry(entries, 15), Some((2, 1).into()));
    assert_eq!(find_entry(entries, 19), Some((2, 1).into()));

    assert_eq!(find_entry(entries, 20), Some((3, 1).into()));
    assert_eq!(find_entry(entries, 25), Some((3, 1).into()));
    assert_eq!(find_entry(entries, 29), Some((3, 1).into()));

    assert_eq!(find_entry(entries, 30), Some((4, 1).into()));
    assert_eq!(find_entry(entries, 35), Some((4, 1).into()));
    assert_eq!(find_entry(entries, 39), Some((4, 1).into()));

    assert_eq!(find_entry(entries, 40), Some((5, 1).into()));
    assert_eq!(find_entry(entries, 45), Some((5, 1).into()));
    assert_eq!(find_entry(entries, 49), Some((5, 1).into()));
}

#[test]
fn find_with_single_entry() {
    let entries = &[
        Entry {
            pc: 22,
            position: Some((1, 1).into()),
        },
        Entry {
            pc: 33,
            position: None,
        },
    ];

    assert_eq!(find_entry(entries, 0), None);
    assert_eq!(find_entry(entries, 10), None);
    assert_eq!(find_entry(entries, 21), None);

    assert_eq!(find_entry(entries, 22), Some((1, 1).into()));
    assert_eq!(find_entry(entries, 30), Some((1, 1).into()));
    assert_eq!(find_entry(entries, 32), Some((1, 1).into()));

    assert_eq!(find_entry(entries, 33), None);
    assert_eq!(find_entry(entries, u32::MAX), None);
}

/// Numbers of all sizes, from a fixed seed.
fn random_entries(seed: &mut u64, count: usize) -> Vec<Entry> {
    fn next(seed: &mut u64, limit: u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed % limit
    }
    // A number below one of five limits, small and large.
    fn any(seed: &mut u64, limits: u64) -> u64 {
        let choice = next(seed, limits) as usize;
        next(
            seed,
            [2, 100, 20_000, 5_000_000, u64::from(u32::MAX) - 1][choice],
        )
    }
    let mut pc = next(seed, 3) as u32;
    let (mut line, mut column) = (1, 1);
    (0..count)
        .map(|_| {
            if next(seed, 3) == 0 {
                line = 1 + any(seed, 5) as u32;
            }
            if next(seed, 2) == 0 {
                column = 1 + any(seed, 5) as u32;
            }
            let entry = Entry {
                pc,
                position: (next(seed, 5) != 0).then(|| (line, column).into()),
            };
            pc = pc.saturating_add(1 + any(seed, 3) as u32);
            entry
        })
        .collect()
}

/// What is packed comes back, and each `pc` has the position of the last entry that is not after it.
#[test]
fn a_packed_table_has_the_positions_of_its_entries() {
    const B: usize = packed::BLOCK;
    let mut seed = 0x1234_5678_9abc_def1;
    let counts = [1, 2, B - 1, B, B + 1, 2 * B, 2 * B + 1, 7 * B + 3, 200 * B];
    for count in counts.into_iter().cycle().take(20 * counts.len()) {
        let entries = random_entries(&mut seed, count);
        let map = SourceMap::new(entries.iter().copied(), SourcePath::None);
        assert_eq!(map.entries().collect::<Vec<_>>(), entries);

        let expected = |pc: u32| {
            let after = entries.partition_point(|entry| entry.pc <= pc);
            after.checked_sub(1).and_then(|last| entries[last].position)
        };
        for entry in &entries {
            for pc in [
                entry.pc.saturating_sub(1),
                entry.pc,
                entry.pc.saturating_add(1),
            ] {
                assert_eq!(map.find(pc), expected(pc), "pc {pc} of {count} entries");
            }
        }
        for pc in [0, u32::MAX] {
            assert_eq!(map.find(pc), expected(pc), "pc {pc} of {count} entries");
        }
    }
}

/// A list that is not in the order of the `pc` (from a script of a site) keeps what was found in it.
#[test]
fn a_list_out_of_order_keeps_its_positions() {
    let entries: Vec<_> = [
        (403, 398),
        (412, 319),
        (444, 405),
        (486, 319),
        (545, 444),
        (554, 460),
        (618, 442),
        (554, 453),
        (567, 447),
        (577, 449),
        (645, 463),
        (656, 466),
    ]
    .into_iter()
    .map(|(pc, column)| Entry {
        pc,
        position: Some((68, column).into()),
    })
    .collect();
    let map = SourceMap::new(entries.iter().copied(), SourcePath::None);

    // The columns that the search of the whole list gave.
    for (pc, column) in [
        (403, 398),
        (553, 444),
        (554, 460),
        (567, 460),
        (618, 449),
        (700, 466),
    ] {
        assert_eq!(map.find(pc), Some((68, column).into()), "pc {pc}");
    }
    assert_eq!(map.find(402), None);
    assert!(map.entries().map(|entry| entry.pc).is_sorted());
}

/// Entries that are near each other take 2 bytes, or 3 with another line.
#[test]
fn near_entries_take_few_bytes() {
    let entries = (0..30).map(|i| Entry {
        pc: 9 * i,
        position: Some((1 + i / 10, 5 + i % 10).into()),
    });
    let table = packed::pack(entries).expect("there are entries");
    assert_eq!(table.len(), 1 + 30 * 2 + 3);
}

/// The table and the record around it lie in the code block. With the 16 bytes that the collector puts before
/// it, it has to stay within 200 bytes: the most that takes 208 of glibc's allocator. Pages hold hundreds of
/// thousands of them.
#[test]
#[cfg(target_pointer_width = "64")]
fn a_code_block_stays_small() {
    let size = size_of::<crate::vm::CodeBlock>();
    assert!(size <= 184, "a code block is {size} bytes");
}

/// A function that waits for its first call has one of these beside its code block.
#[test]
#[cfg(target_pointer_width = "64")]
fn what_waits_for_a_call_stays_small() {
    let size = size_of::<crate::bytecompiler::LateFunction>();
    assert!(size <= 184, "a late function is {size} bytes");
}
