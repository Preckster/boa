//! What a value keeps outside the collector's heap brings the next collection nearer (topic
//! `gc-growth` of the Preckster fork of Boa). Each script drops far more than 64 `MiB` outside the
//! heap and far less than 16 `MiB` inside it, so it collects only if those bytes are reported.
#![allow(unused_crate_dependencies)]

use boa_engine::{
    Context, JsString, JsValue, Source,
    object::builtins::{AlignedVec, JsArrayBuffer},
};
use boa_gc::Gc;

/// Runs `script` in a new context and returns how many collections ran meanwhile.
fn collections_during(script: &str) -> usize {
    let mut context = Context::default();
    boa_gc::force_collect();
    let before = boa_gc::control::collections();
    context.eval(Source::from_bytes(script)).unwrap();
    boa_gc::control::collections() - before
}

/// More than 100 `MiB` outside the heap, at most 64 `MiB` of it between two collections.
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

/// Moving bytes from buffer to buffer allocates nothing, so they are reported once. A byte stream of
/// the browser moves its reader's buffer at every read.
#[test]
fn array_buffers_that_the_embedder_moves_are_reported_once() {
    const LEN: usize = 20 << 20;
    let mut context = Context::default();
    boa_gc::force_collect();
    let before = boa_gc::control::collections();
    let mut buffer = JsArrayBuffer::new(LEN, &mut context).unwrap();
    for _ in 0..200 {
        let block = buffer.detach(&JsValue::undefined()).unwrap();
        buffer = JsArrayBuffer::from_detached(block, &mut context).unwrap();
    }
    assert_eq!(buffer.byte_length(), LEN);
    let collections = boa_gc::control::collections() - before;
    assert!(collections <= 1, "{collections} collections");
}

#[test]
fn array_buffers_that_a_script_moves_are_reported_once() {
    let collections = collections_during(
        "let b = new ArrayBuffer(20 << 20); for (let i = 0; i < 200; i++) { b = b.transfer(); }",
    );
    assert!(collections <= 1, "{collections} collections");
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

/// How many full collections run while `script` does. The first one is 100 `MiB` away.
fn full_collections_during(script: &str) -> usize {
    let mut context = Context::default();
    boa_gc::force_collect();
    boa_gc::control::set_threshold(100 << 20);
    let before = boa_gc::control::full_collections();
    context.eval(Source::from_bytes(script)).unwrap();
    boa_gc::control::full_collections() - before
}

/// A long text is freed when its last handle goes, and counts no longer then. A page that makes one
/// after the other would bring a full collection every few texts, for nothing.
#[test]
fn long_strings_that_are_freed_do_not_bring_a_full_collection() {
    // 540 `MiB` in all. Each text is alive when a young collection may run, and freed soon after.
    let collections = full_collections_during(
        "const x = 'x'.repeat(9 << 20); \
         function f() { const s = x.toUpperCase(); for (let j = 0; j < 50; j++) ({ s }); } \
         for (let i = 0; i < 60; i++) { f(); ({}); }",
    );
    assert_eq!(collections, 0);
}

/// Short texts too, which are most of what a page makes. They bring no young collection either.
#[test]
fn short_strings_that_are_freed_bring_no_collection() {
    let script = "const x = 'x'.repeat(1000); let n = 0; \
         for (let i = 0; i < 300000; i++) { n += (x + i).length; if (i % 100 === 0) ({}); }";
    // 300 `MiB` in all.
    assert_eq!(full_collections_during(script), 0);
    let collections = collections_during(script);
    assert!(collections <= 1, "{collections} collections");
}

/// The same texts, each freed by the young collection that finds its object dead.
#[test]
fn long_strings_that_a_young_collection_frees_do_not_bring_a_full_one() {
    let before = boa_gc::control::collections();
    let collections = full_collections_during(
        "const x = 'x'.repeat(9 << 20); \
         function f() { const o = {}; o.o = o; o.s = x.toUpperCase(); } \
         for (let i = 0; i < 60; i++) { f(); for (let j = 0; j < 50; j++) ({}); }",
    );
    assert_eq!(collections, 0);
    let young = boa_gc::control::collections() - before;
    assert!(young >= 20, "{young} collections");
}

/// Each text is alive in one young collection, which charges it to the old objects, and is freed
/// before the next one, which has to take it out again.
#[test]
fn long_strings_that_were_charged_are_taken_out_when_they_are_freed() {
    boa_gc::force_collect();
    boa_gc::control::set_threshold(31 << 20);
    let (all, full) = (
        boa_gc::control::collections(),
        boa_gc::control::full_collections(),
    );
    let mut kept = JsString::default();
    // Each round reports 18 `MiB` in small blocks, which bring its second collection. No collection
    // finds more than 27 `MiB`; if the texts stayed in the count, the last one would find 36.
    for _ in 0..3 {
        let text = JsString::from("x".repeat(9 << 20).as_str());
        drop(Gc::new(0_u8));
        kept = text;
        for _ in 0..2048 {
            boa_gc::external_memory::allocated(9 << 10);
        }
        drop(Gc::new(0_u8));
    }
    assert_eq!(kept.len(), 9 << 20);
    assert_eq!(boa_gc::control::collections() - all, 6);
    assert_eq!(boa_gc::control::full_collections(), full);
}

/// The same texts, each kept by an object that is old when it is dropped: only a full collection
/// frees them.
#[test]
fn long_strings_that_old_garbage_keeps_bring_a_full_collection() {
    let collections = full_collections_during(
        "const x = 'x'.repeat(9 << 20); let o; \
         for (let i = 0; i < 60; i++) { \
             o = { s: x.toUpperCase() }; o.o = o; for (let j = 0; j < 50; j++) ({ o }); \
         }",
    );
    // 540 `MiB` in all, at most about 100 `MiB` of them between two full collections.
    assert!(collections >= 4, "{collections} full collections");
}

/// Short texts, each kept by a small object that lives through one young collection. By its share of
/// the new bytes such an object would be charged next to nothing, but the texts say when they are
/// freed. Large texts that come and go do not count.
#[test]
fn short_strings_that_old_garbage_keeps_bring_a_full_collection() {
    // 186 `MiB` of short texts, at most 10 `MiB` of them alive, and 260 `MiB` of large ones.
    let collections = full_collections_during(
        "const k = 'z'.repeat(15000), m = 'y'.repeat(1 << 20), ring = []; \
         function f(i) { \
             const o = { s: k + i }; o.o = o; ring[i % 700] = o; for (let j = 0; j < 60; j++) ({ j }); \
         } \
         for (let i = 0; i < 13000; i++) { f(i); if (i % 50 === 0) { const t = m.toUpperCase(); ({ t }); } }",
    );
    assert!(collections >= 1, "{collections} full collections");
}

/// The same with less text than any bound on reports: 75 `MiB`, at most 10 `MiB` of them alive. They
/// count whole, so the threshold finds them.
#[test]
fn short_strings_that_old_garbage_keeps_count_whole() {
    let mut context = Context::default();
    boa_gc::force_collect();
    boa_gc::control::set_threshold(40 << 20);
    let before = boa_gc::control::full_collections();
    let script = "const k = 'z'.repeat(15000), ring = []; \
         for (let i = 0; i < 5000; i++) { \
             const o = { s: k + i }; o.o = o; ring[i % 700] = o; for (let j = 0; j < 60; j++) ({ j }); \
         }";
    context.eval(Source::from_bytes(script)).unwrap();
    let collections = boa_gc::control::full_collections() - before;
    assert!(collections >= 1, "{collections} full collections");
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
    // Each array holds 2^17 empty strings, which are not allocated.
    assert_collected(
        "const x = ','.repeat(1 << 17); for (let i = 0; i < 200; i++) { x.split(','); }",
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
    assert_collected(&objects(200, 3000, "j"));
}

#[test]
fn sparse_elements_are_reported() {
    assert_collected(
        "for (let i = 0; i < 1500; i++) { const a = []; for (let j = 0; j < 1000; j++) a[j * 100 + 5000] = j; }",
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
    assert_collected(
        "const b = 1n << 800000n; for (let i = 0; i < 2000; i++) { ({ v: b + 1n }); }",
    );
}

/// The texts that `text` makes of the numbers below `count`, one after the other.
fn numbered(count: u32, text: impl Fn(u32) -> String) -> String {
    (0..count).map(text).collect()
}

/// 1,000 bindings that a closure keeps, declared where `open` and `close` put them.
fn bindings(kind: &str, open: &str, close: &str) -> String {
    let declarations = numbered(1000, |i| format!("{kind} a{i}; "));
    let reads = numbered(1000, |i| format!("a{i}, "));
    format!(
        "function f() {{ {open} {declarations} return () => [{reads}]; {close} }} \
         for (let i = 0; i < 10000; i++) {{ f(); }}"
    )
}

#[test]
fn bindings_of_function_environments_are_reported() {
    // `var`, because a `let` in a function body gets a lexical environment of its own.
    assert_collected(&bindings("var", "", ""));
}

#[test]
fn bindings_of_block_environments_are_reported() {
    assert_collected(&bindings("let", "{", "}"));
}

/// The memory of environments that nothing keeps is used again, and is not reported each time.
#[test]
fn bindings_in_memory_that_is_used_again_are_not_reported() {
    let names = |letter: char| numbered(30, |i| format!("{letter}{i}, "));
    let (a, b) = (names('a'), names('b'));
    // The closures are never made, but the variables need environments for them. An object now and then
    // lets the collector look at its count.
    let collections = collections_during(&format!(
        "function f(i) {{ var {a} x = i; {{ let {b} y = i; if (i < 0) return () => [{a} x, {b} y]; }} }} \
         for (let i = 0; i < 100000; i++) {{ f(i); if (i % 1000 === 0) ({{}}); }}"
    ));
    assert!(collections <= 1, "{collections} collections");
}

#[test]
fn private_elements_are_reported() {
    let fields = numbered(200, |i| format!("#a{i}; "));
    assert_collected(&format!(
        "class C {{ {fields} }} for (let i = 0; i < 5000; i++) {{ new C(); }}"
    ));
}
