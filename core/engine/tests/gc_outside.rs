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

/// More than 100 MiB outside the heap, at most 64 MiB of it between two collections.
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

#[test]
fn short_strings_are_reported() {
    // 1,200,000 strings of 200 characters.
    assert_collected(
        "const x = 'x'.repeat(190); const kept = new Array(100); \
         for (let i = 0; i < 1200000; i++) { kept[i % 100] = x + i; kept[i % 100].charCodeAt(0); }",
    );
}

#[test]
fn shared_slices_are_counted_with_the_strings() {
    assert_collected(
        "const x = 'x'.repeat(1000); const kept = new Array(100); \
         for (let i = 0; i < 3000000; i++) { kept[i % 100] = x.slice(1); }",
    );
}

/// A script that drops `objects` objects of `names` named properties each.
fn objects(objects: u32, names: u32, value: &str) -> String {
    format!(
        "const n = []; for (let j = 0; j < {names}; j++) n.push('p' + j); \
         for (let i = 0; i < {objects}; i++) {{ const o = {{}}; for (let j = 0; j < {names}; j++) o[n[j]] = {value}; }}"
    )
}

#[test]
fn named_properties_are_reported() {
    // Shared shapes: only the storage of each object grows.
    assert_collected(&objects(4000, 1000, "j"));
}

#[test]
fn property_tables_of_large_objects_are_reported() {
    // Above 1,024 properties each object has a shape and a property table of its own.
    assert_collected(&objects(300, 3000, "j"));
}

#[test]
fn storage_of_objects_made_from_a_template_is_reported() {
    // Each array is made with the storage of its `length`.
    assert_collected("for (let i = 0; i < 6000000; i++) { []; }");
}

#[test]
fn sparse_elements_are_reported() {
    assert_collected(
        "for (let i = 0; i < 600; i++) { const a = []; for (let j = 0; j < 1000; j++) a[j * 100 + 5000] = j; }",
    );
}

#[test]
fn sparse_elements_made_from_dense_ones_are_reported() {
    assert_collected(
        "for (let i = 0; i < 100; i++) { const a = []; for (let j = 0; j < (1 << 14); j++) a.push(j); \
         delete a[0]; }",
    );
}

#[test]
fn big_integers_are_reported() {
    assert_collected("const b = 1n << 800000n; for (let i = 0; i < 2000; i++) { b + 1n; }");
}

#[test]
fn environment_bindings_are_reported() {
    let declarations: String = (0..1000).map(|i| format!("let a{i}; ")).collect();
    let reads: String = (0..1000).map(|i| format!("a{i}, ")).collect();
    assert_collected(&format!(
        "function f() {{ {declarations} return () => [{reads}]; }} \
         for (let i = 0; i < 10000; i++) {{ f(); }}"
    ));
}
