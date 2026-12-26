//! An `ArrayBuffer` that is transferred to length 0 never reallocates a block to zero bytes, which
//! `GlobalAlloc::realloc` does not allow.

#![allow(unused_crate_dependencies, unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::NonNull;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicIsize, AtomicUsize};

use boa_engine::object::builtins::JsArrayBuffer;
use boa_engine::property::Attribute;
use boa_engine::{Context, JsValue, Source, js_string};

/// Counts the reallocations to zero bytes, and the bytes in use of the blocks that are aligned to
/// 64, as a buffer's are.
struct Checking;

static TO_ZERO: AtomicUsize = AtomicUsize::new(0);
static IN_USE: AtomicIsize = AtomicIsize::new(0);

fn count(layout: Layout, bytes: isize) {
    if layout.align() == 64 {
        IN_USE.fetch_add(bytes, Relaxed);
    }
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Checking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout, layout.size().cast_signed());
        // SAFETY: the caller keeps the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        count(layout, -layout.size().cast_signed());
        // SAFETY: the caller keeps the contract of `dealloc`.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size == 0 {
            TO_ZERO.fetch_add(1, Relaxed);
        }
        count(layout, new_size.cast_signed() - layout.size().cast_signed());
        // SAFETY: passed on as it came; a size of 0 is counted above and fails the test.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Checking = Checking;

fn transfer_to_empty_buffers() {
    let context = &mut Context::default();

    // Sixteen bytes of the host, which `release` frees.
    let memory = Box::into_raw(Box::new([0_u8; 16]));
    let start = NonNull::new(memory.cast::<u8>()).expect("a box");
    // SAFETY: the box lives until `release`, which is called once.
    let host = unsafe {
        JsArrayBuffer::from_foreign(
            start,
            16,
            move || drop(Box::from_raw(memory)),
            JsValue::undefined(),
            context,
        )
    }
    .expect("a buffer");
    context
        .register_global_property(js_string!("host"), host, Attribute::all())
        .expect("a new global");

    let result = context
        .eval(Source::from_bytes(
            "var a = new ArrayBuffer(8);
             var b = a.transfer(0);
             var c = new ArrayBuffer(8).transferToFixedLength(0);
             var d = new ArrayBuffer(8, { maxByteLength: 16 }).transferToFixedLength(0);
             var e = host.transfer(0);
             var f = b.transfer(4);
             [a.detached, b.detached, host.detached, c.byteLength, d.byteLength, e.byteLength,
              new Uint8Array(f).join('')].join()",
        ))
        .expect("the script runs");
    assert_eq!(
        result
            .as_string()
            .expect("a string")
            .to_std_string_escaped(),
        "true,true,true,0,0,0,0000"
    );
}

/// This is the only test of the file, so no other thread adds to the counts.
#[test]
fn a_transfer_to_length_zero_does_not_reallocate_to_zero_bytes() {
    let run = || {
        transfer_to_empty_buffers();
        boa_gc::force_collect();
    };
    // Once before counting, for what the engine keeps for the thread.
    run();
    let before = IN_USE.load(Relaxed);
    run();

    assert_eq!(TO_ZERO.load(Relaxed), 0, "reallocations to zero bytes");
    assert_eq!(
        IN_USE.load(Relaxed),
        before,
        "every block is freed with the size it was allocated with"
    );
}
