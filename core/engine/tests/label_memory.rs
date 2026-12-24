//! A long row of labels takes memory in proportion to its length (issue 694 of the browser).

#![allow(unused_crate_dependencies, unsafe_code)]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use boa_engine::{Context, Script, Source};

/// Counts all the bytes that are asked for.
struct Counting;

static ASKED: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ASKED.fetch_add(layout.size(), Relaxed);
        // SAFETY: the caller keeps the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller keeps the contract of `dealloc`.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The bytes that parsing a row of `count` labels asks for.
fn asked_for(count: usize) -> usize {
    let script: String = (0..count)
        .map(|i| format!("l{i}:"))
        .collect::<Vec<_>>()
        .concat()
        + ";";
    let context = &mut Context::default();
    let before = ASKED.load(Relaxed);
    Script::parse(Source::from_bytes(&script), None, context).expect("the script is right");
    ASKED.load(Relaxed) - before
}

/// This is the only test of the file, so no other thread adds to the count.
#[test]
fn a_row_of_labels_takes_memory_in_proportion() {
    // Each label is a level of recursion, which needs stack in a debug build.
    let (short, long) = std::thread::Builder::new()
        .stack_size(1 << 29)
        .spawn(|| (asked_for(1_000), asked_for(4_000)))
        .expect("the thread starts")
        .join()
        .expect("the thread ends");
    // Four times the labels: four times the memory if it is in proportion, sixteen if it grows
    // with the square.
    assert!(long < short * 7, "{short} bytes, then {long} bytes");
}
