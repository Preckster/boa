//! What a value keeps outside the collector's heap brings the next collection nearer (topic
//! `gc-growth` of the Preckster fork of Boa). Each script drops far more than 64 MiB outside the
//! heap and far less than 16 MiB inside it, so it collects only if those bytes are reported.
#![allow(unused_crate_dependencies)]

use boa_engine::{
    Context, Source,
    object::builtins::{AlignedVec, JsArrayBuffer},
};

/// Runs `script` in a new context and returns how many collections ran meanwhile.
fn collections_during(script: &str) -> usize {
    let mut context = Context::default();
    boa_gc::force_collect();
    let before = boa_gc::control::collections();
    context.eval(Source::from_bytes(script)).unwrap();
    boa_gc::control::collections() - before
}

/// 200 MiB outside the heap, at most 64 MiB of it between two collections.
fn assert_collected(script: &str) {
    let collections = collections_during(script);
    assert!(
        (2..100).contains(&collections),
        "{collections} collections: {script}"
    );
}

#[test]
fn array_buffers_are_reported() {
    assert_collected("for (let i = 0; i < 200; i++) { new Uint8Array(1 << 20); }");
}

#[test]
fn resizable_array_buffers_are_reported() {
    assert_collected(
        "for (let i = 0; i < 200; i++) { new ArrayBuffer(0, { maxByteLength: 1 << 20 }); }",
    );
}

#[test]
fn shared_array_buffers_are_reported() {
    assert_collected("for (let i = 0; i < 200; i++) { new SharedArrayBuffer(1 << 20); }");
}

#[cfg(feature = "experimental")]
#[test]
fn transferred_array_buffers_are_reported() {
    assert_collected("for (let i = 0; i < 200; i++) { new ArrayBuffer(8).transfer(1 << 20); }");
}

#[test]
fn array_buffers_from_the_embedder_are_reported() {
    let mut context = Context::default();
    boa_gc::force_collect();
    let before = boa_gc::control::collections();
    for _ in 0..200 {
        let block = AlignedVec::from_iter(64, std::iter::repeat_n(0_u8, 1 << 20));
        JsArrayBuffer::from_byte_block(block, &mut context).unwrap();
    }
    let collections = boa_gc::control::collections() - before;
    assert!((2..100).contains(&collections), "{collections} collections");
}

#[test]
fn long_strings_that_were_concatenated_are_reported() {
    assert_collected(
        "const x = 'x'.repeat(1 << 19); for (let i = 0; i < 200; i++) { const o = { s: x + x + i }; o.s.charAt(0); }",
    );
}

#[test]
fn long_strings_that_were_built_are_reported() {
    assert_collected(
        "const x = 'x'.repeat(1 << 20); for (let i = 0; i < 200; i++) { const o = { s: x.toUpperCase() }; }",
    );
}

#[test]
fn elements_that_were_pushed_are_reported() {
    // 200 arrays of 2^17 numbers of 4 bytes, and the smaller vectors they outgrew.
    assert_collected(
        "for (let i = 0; i < 400; i++) { const a = []; for (let j = 0; j < (1 << 17); j++) a.push(j); }",
    );
}

#[test]
fn elements_that_were_assigned_are_reported() {
    assert_collected(
        "for (let i = 0; i < 200; i++) { const a = []; for (let j = 0; j < (1 << 17); j++) a[j] = j + 0.5; }",
    );
}

#[test]
fn elements_of_arrays_made_whole_are_reported() {
    assert_collected(
        "const x = []; for (let j = 0; j < (1 << 17); j++) x.push({}); \
         for (let i = 0; i < 200; i++) { x.slice(); }",
    );
}

#[test]
fn elements_of_arrays_made_from_a_list_are_reported() {
    assert_collected(
        "const x = []; for (let j = 0; j < (1 << 17); j++) x.push(j); \
         for (let i = 0; i < 200; i++) { Object.values(x); }",
    );
}

#[test]
fn entries_of_maps_are_reported() {
    assert_collected(
        "for (let i = 0; i < 100; i++) { const m = new Map(); for (let j = 0; j < (1 << 16); j++) m.set(j, j); }",
    );
}

#[test]
fn elements_of_sets_are_reported() {
    assert_collected(
        "for (let i = 0; i < 100; i++) { const s = new Set(); for (let j = 0; j < (1 << 16); j++) s.add(j); }",
    );
}

#[test]
fn elements_of_copied_sets_are_reported() {
    assert_collected(
        "const x = new Set(); for (let j = 0; j < (1 << 16); j++) x.add(j); \
         const none = new Set(); for (let i = 0; i < 200; i++) { x.union(none); }",
    );
}
