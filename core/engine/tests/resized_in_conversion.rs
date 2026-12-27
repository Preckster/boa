//! A conversion of an argument can run script that resizes or detaches the buffer. The built-ins of `Atomics`, of the
//! typed arrays, of `DataView` and of `ArrayBuffer` look at the buffer again afterwards.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Source, js_string};

/// `buffer` has 16 bytes, 0 to 15, and may have 32. `tracking` follows its length, `fixed` has four elements.
/// `to(length, value)` gives an object whose conversion resizes `buffer` and gives `value`; `gone(value)` detaches it.
const PRELUDE: &str = "
    const buffer = new ArrayBuffer(16, { maxByteLength: 32 });
    const bytes = new Uint8Array(buffer);
    for (let i = 0; i < 16; i++) bytes[i] = i;
    const tracking = new Int32Array(buffer);
    const fixed = new Int32Array(buffer, 0, 4);
    const view = new DataView(buffer);
    let conversions = 0;
    const to = (length, value) => ({ valueOf() { conversions++; buffer.resize(length); return value; } });
    const gone = value => ({ valueOf() { conversions++; buffer.transfer(); return value; } });
    const outcome = f => { try { return String(f()); } catch (e) { return e.name; } };
";

/// Each script runs in a context of its own, after the prelude; its outcome is the text of its value or the name of
/// the error that it throws. An error that a script cannot catch fails the test.
#[track_caller]
fn outcomes(cases: &[(&str, &str)]) {
    for (script, expected) in cases {
        let context = &mut Context::default();
        context.eval(Source::from_bytes(PRELUDE)).expect("runs");
        let source = format!("outcome(() => {script})");
        let result = context
            .eval(Source::from_bytes(&source))
            .unwrap_or_else(|error| panic!("{script}: {error}"));
        let result = result.as_string().expect("a string");
        assert_eq!(result, js_string!(*expected), "{script}");
    }
}

const OPERATIONS: [&str; 7] = ["add", "and", "exchange", "or", "store", "sub", "xor"];

#[test]
fn atomics_out_of_bounds_is_a_type_error() {
    for name in OPERATIONS {
        outcomes(&[
            (&format!("Atomics.{name}(fixed, to(8, 0), 1)"), "TypeError"),
            (&format!("Atomics.{name}(fixed, 0, to(8, 1))"), "TypeError"),
            (
                &format!("Atomics.{name}(tracking, gone(0), 1)"),
                "TypeError",
            ),
            (
                &format!("Atomics.{name}(tracking, 0, gone(1))"),
                "TypeError",
            ),
        ]);
    }
    outcomes(&[
        ("Atomics.load(fixed, to(8, 0))", "TypeError"),
        ("Atomics.load(tracking, gone(0))", "TypeError"),
        (
            "Atomics.compareExchange(fixed, to(8, 0), 1, 1)",
            "TypeError",
        ),
        (
            "Atomics.compareExchange(fixed, 0, to(8, 1), 1)",
            "TypeError",
        ),
        (
            "Atomics.compareExchange(fixed, 0, 1, to(8, 1))",
            "TypeError",
        ),
        (
            "Atomics.compareExchange(tracking, 0, 1, gone(1))",
            "TypeError",
        ),
    ]);
}

#[test]
fn atomics_past_the_end_is_a_range_error() {
    // With 13 bytes left, the first byte of the last element is there and the others are not.
    for length in [0, 4, 12, 13, 15] {
        for name in OPERATIONS {
            outcomes(&[
                (
                    &format!("Atomics.{name}(tracking, to({length}, 3), 1)"),
                    "RangeError",
                ),
                (
                    &format!("Atomics.{name}(tracking, 3, to({length}, 1))"),
                    "RangeError",
                ),
            ]);
        }
        outcomes(&[
            (
                &format!("Atomics.load(tracking, to({length}, 3))"),
                "RangeError",
            ),
            (
                &format!("Atomics.compareExchange(tracking, to({length}, 3), 1, 1)"),
                "RangeError",
            ),
            (
                &format!("Atomics.compareExchange(tracking, 3, to({length}, 1), 1)"),
                "RangeError",
            ),
            (
                &format!("Atomics.compareExchange(tracking, 3, 1, to({length}, 1))"),
                "RangeError",
            ),
        ]);
    }
}

#[test]
fn atomics_go_on_where_the_element_is_still_there() {
    outcomes(&[
        (
            "[Atomics.store(tracking, 0, to(4, 7)), tracking.join()]",
            "7,7",
        ),
        (
            "[Atomics.add(tracking, 1, to(8, 1)), tracking[1]]",
            "117835012,117835013",
        ),
        ("Atomics.load(tracking, to(8, 1))", "117835012"),
        (
            "[Atomics.compareExchange(tracking, 1, 117835012, to(8, 5)), tracking[1]]",
            "117835012,5",
        ),
        (
            "[Atomics.exchange(tracking, 3, to(32, 9)), tracking[3], tracking.length]",
            "252579084,9,8",
        ),
        // The index was looked at before the buffer grew.
        ("Atomics.load(tracking, to(32, 4))", "RangeError"),
    ]);
}

#[test]
fn atomics_of_big_integers() {
    outcomes(&[
        (
            "Atomics.store(new BigInt64Array(buffer), 1, to(8, 1n))",
            "RangeError",
        ),
        (
            "Atomics.add(new BigUint64Array(buffer, 8, 1), 0, to(8, 1n))",
            "TypeError",
        ),
        (
            "Atomics.compareExchange(new BigInt64Array(buffer), 1, 1n, to(15, 1n))",
            "RangeError",
        ),
    ]);
}

#[test]
fn atomics_that_wait() {
    // What is not shared has nobody who waits, whatever its length is.
    outcomes(&[
        (
            "[Atomics.notify(tracking, 3, to(4, 1)), conversions]",
            "0,1",
        ),
        ("[Atomics.notify(fixed, to(0, 3), 1), conversions]", "0,1"),
        ("[Atomics.notify(tracking, 3, gone(1)), conversions]", "0,1"),
    ]);
    // A shared buffer only grows.
    let shared = |call: &str| {
        format!(
            "{{
                const shared = new SharedArrayBuffer(8, {{ maxByteLength: 16 }});
                const array = new Int32Array(shared);
                const grown = value => ({{ valueOf() {{ shared.grow(16); return value; }} }});
                return [{call}, array.length];
            }}"
        )
    };
    outcomes(&[
        (&shared("Atomics.notify(array, 1, grown(1))"), "0,4"),
        (
            &shared("Atomics.waitAsync(array, 1, grown(1), 0).value"),
            "not-equal,4",
        ),
        (
            &shared("Atomics.waitAsync(array, 1, 0, grown(0)).value"),
            "timed-out,4",
        ),
        (&shared("Atomics.store(array, 1, grown(3))"), "3,4"),
        (&shared("Atomics.load(array, grown(2))"), "RangeError"),
    ]);
}

#[test]
fn fill() {
    outcomes(&[
        ("bytes.fill(to(4, 9))", "9,9,9,9"),
        ("bytes.fill(9, to(4, 2))", "0,1,9,9"),
        ("bytes.fill(9, 2, to(4, 16))", "0,1,9,9"),
        ("bytes.fill(9, 8, to(4, 16))", "0,1,2,3"),
        (
            "[bytes.fill(9, 0, to(32, 16)).length, bytes[15], bytes[16]]",
            "32,9,0",
        ),
        ("fixed.fill(to(8, 9))", "TypeError"),
        ("bytes.fill(9, gone(0))", "TypeError"),
    ]);
}

#[test]
fn set() {
    outcomes(&[
        ("[bytes.set([7, 8], to(4, 1)), bytes]", ",0,7,8,3"),
        ("bytes.set([7, 8], to(4, 3))", "RangeError"),
        ("[bytes.set([7, to(1, 8), 9]), bytes]", ",7"),
        ("[bytes.set([to(4, 7), 8, 9], 2), bytes]", ",0,1,7,8"),
        ("fixed.set([7], to(8, 0))", "TypeError"),
        ("[fixed.set([to(8, 7), 8]), bytes]", ",0,1,2,3,4,5,6,7"),
        ("bytes.set(new Uint8Array([7, 8]), to(4, 3))", "RangeError"),
        (
            "[bytes.set(new Uint8Array([7, 8]), to(4, 2)), bytes]",
            ",0,1,7,8",
        ),
        ("fixed.set(new Int32Array(1), to(8, 0))", "TypeError"),
        ("new Uint8Array(32).set(fixed, to(8, 0))", "TypeError"),
        ("bytes.set([7], gone(0))", "TypeError"),
        ("[bytes.set([gone(7), 8]), bytes.length]", ",0"),
    ]);
}

#[test]
fn with() {
    outcomes(&[
        ("bytes.with(0, to(4, 9))", "9,1,2,3,0,0,0,0,0,0,0,0,0,0,0,0"),
        ("bytes.with(to(4, 1), 9)", "0,9,2,3,0,0,0,0,0,0,0,0,0,0,0,0"),
        ("bytes.with(-1, to(4, 9))", "RangeError"),
        ("bytes.with(8, to(4, 9))", "RangeError"),
        ("fixed.with(0, to(8, 9))", "RangeError"),
        ("bytes.with(0, gone(9))", "RangeError"),
        // What is gone reads as `undefined`, and that is no BigInt.
        ("new BigInt64Array(buffer).with(0, to(8, 9n))", "TypeError"),
    ]);
}

#[test]
fn copy_within() {
    outcomes(&[
        ("bytes.copyWithin(to(8, 0), 2)", "2,3,4,5,6,7,6,7"),
        ("bytes.copyWithin(0, to(8, 2))", "2,3,4,5,6,7,6,7"),
        ("bytes.copyWithin(0, 2, to(8, 16))", "2,3,4,5,6,7,6,7"),
        ("bytes.copyWithin(1, 0, to(4, 16))", "0,0,1,2"),
        ("bytes.copyWithin(8, 0, to(4, 16))", "0,1,2,3"),
        ("bytes.copyWithin(0, 8, to(4, 16))", "0,1,2,3"),
        ("fixed.copyWithin(0, 1, to(8, 4))", "TypeError"),
        ("bytes.copyWithin(0, 1, gone(4))", "TypeError"),
    ]);
}

#[test]
fn subarray() {
    outcomes(&[
        ("bytes.subarray(to(4, 1))", "1,2,3"),
        ("bytes.subarray(to(4, 8))", "RangeError"),
        ("bytes.subarray(0, to(4, 3))", "0,1,2"),
        ("bytes.subarray(0, to(4, 8))", "RangeError"),
        ("fixed.subarray(0, to(8, 4))", "RangeError"),
        ("bytes.subarray(0, gone(4))", "TypeError"),
    ]);
}

#[test]
fn slice() {
    outcomes(&[
        ("bytes.slice(to(4, 1))", "1,2,3,0,0,0,0,0,0,0,0,0,0,0,0"),
        ("bytes.slice(1, to(4, 6))", "1,2,3,0,0"),
        ("bytes.slice(8, to(4, 10))", "0,0"),
        ("fixed.slice(0, to(8, 4))", "TypeError"),
        ("bytes.slice(0, gone(4))", "TypeError"),
    ]);
    // The constructor that the array names runs script too.
    for made in ["Uint8Array", "Uint16Array"] {
        let script = format!(
            "{{
                const made = function (length) {{ buffer.resize(4); return new {made}(length); }};
                bytes.constructor = {{ [Symbol.species]: made }};
                return bytes.slice(1, 6);
            }}"
        );
        outcomes(&[(&script, "1,2,3,0,0")]);
    }
}

#[test]
fn filter() {
    // Here it is the callback that changes the buffer.
    outcomes(&[
        (
            "bytes.filter((_, i) => { if (i === 1) buffer.resize(4); return i > 1 && i < 6; })",
            "2,3,0,0",
        ),
        (
            "new BigInt64Array(buffer).filter(() => { buffer.resize(8); return true; })",
            "TypeError",
        ),
    ]);
}

#[test]
fn slice_of_a_buffer() {
    outcomes(&[
        (
            "new Uint8Array(buffer.slice(to(4, 1)))",
            "1,2,3,0,0,0,0,0,0,0,0,0,0,0,0",
        ),
        ("new Uint8Array(buffer.slice(to(4, 10)))", "0,0,0,0,0,0"),
        ("new Uint8Array(buffer.slice(1, to(4, 6)))", "1,2,3,0,0"),
        ("new Uint8Array(buffer.slice(4, to(4, 6)))", "0,0"),
        ("new Uint8Array(buffer.slice(8, to(4, 10)))", "0,0"),
        ("new Uint8Array(buffer.slice(1, to(0, 3)))", "0,0"),
        // The length is the one from before the buffer grew.
        ("new Uint8Array(buffer.slice(to(32, 13)))", "13,14,15"),
        ("buffer.slice(gone(1))", "TypeError"),
        ("buffer.slice(1, gone(6))", "TypeError"),
    ]);
    // The constructor that the buffer names runs script too. What is not copied stays as it made it.
    for (change, start, end, expected) in [
        ("buffer.resize(4)", 1, 6, "1,2,3,9,9,9"),
        ("buffer.resize(4)", 4, 6, "9,9,9"),
        ("buffer.resize(4)", 8, 10, "9,9,9"),
        ("buffer.resize(32)", 13, 16, "13,14,15,9"),
        ("buffer.transfer()", 1, 6, "TypeError"),
    ] {
        let script = format!(
            "{{
                const made = function (length) {{
                    {change};
                    return new Uint8Array(length + 1).fill(9).buffer;
                }};
                buffer.constructor = {{ [Symbol.species]: made }};
                return new Uint8Array(buffer.slice({start}, {end}));
            }}"
        );
        outcomes(&[(&script, expected)]);
    }
}

#[test]
fn data_view() {
    let kinds = [
        ("Int8", 1, "1"),
        ("Uint8", 1, "1"),
        ("Int16", 2, "1"),
        ("Uint16", 2, "1"),
        ("Int32", 4, "1"),
        ("Uint32", 4, "1"),
        ("Float32", 4, "1"),
        ("Float64", 8, "1"),
        ("BigInt64", 8, "1n"),
        ("BigUint64", 8, "1n"),
    ];
    for (kind, size, one) in kinds {
        let last = 16 - size;
        let fixed = "new DataView(buffer, 0, 16)";
        outcomes(&[
            (
                &format!("view.set{kind}(to(15, {last}), {one})"),
                "RangeError",
            ),
            (
                &format!("view.set{kind}({last}, to(15, {one}))"),
                "RangeError",
            ),
            (&format!("view.set{kind}(0, to(8, {one}))"), "undefined"),
            (
                &format!("[view.set{kind}(16, to(32, {one})), view.get{kind}(16)]"),
                ",1",
            ),
            (&format!("{fixed}.set{kind}(to(15, 0), {one})"), "TypeError"),
            (&format!("{fixed}.set{kind}(0, to(15, {one}))"), "TypeError"),
            (&format!("view.set{kind}(0, gone({one}))"), "TypeError"),
            (&format!("view.get{kind}(to(15, {last}))"), "RangeError"),
            (&format!("{fixed}.get{kind}(to(15, 0))"), "TypeError"),
            (&format!("view.get{kind}(gone(0))"), "TypeError"),
        ]);
    }
}
