//! Names that a pattern reads from a string, and the `this` of a call inside `with` (the topic
//! `language-faults`). Every expected answer is what the standard says. V8 gives the same, but for how often
//! it asks a proxy for `has` in `the_name_is_looked_up_once`.

use crate::{Context, Source};

/// Runs the scripts, each in a context of its own, and names every one that is wrong.
fn all_true(sources: &[&str]) {
    let mut wrong = Vec::new();
    for source in sources {
        match Context::default().eval(Source::from_bytes(source)) {
            Ok(value) if value.as_boolean() == Some(true) => {}
            other => wrong.push(format!("{source}\n    {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_pattern_reads_the_characters_of_a_string() {
    all_true(&[
        r#"var { "1": v } = "one"; v === "n""#,
        r#"let { "0": a, "2": b } = "one"; a + b === "oe""#,
        r#"var v; ({ "1": v } = "one"); v === "n""#,
        r#"(({ "1": v }) => v)("one") === "n""#,
        r#"(function () { const { "1": v } = "one"; return v })() === "n""#,
        r#"var r = ""; for (const { "1": v } of ["one", "two"]) r += v; r === "nw""#,
        r#"var r; try { throw "one" } catch ({ "1": v }) { r = v } r === "n""#,
        r#"var { a: { "1": v } } = { a: "one" }; v === "n""#,
        r#"var { "1": { "0": v } } = "one"; v === "n""#,
        r#"var { "1": v = 5, "3": w = 6 } = "one"; v === "n" && w === 6"#,
        r#"var { 1: v } = "one"; v === "n""#,
        r#"var { length: l, "length": m } = "one"; l === 3 && m === 3"#,
        // The same place reads from another kind of value each time.
        r#"var r = []; for (var { "1": v } of ["one", [1, 2], { 1: 3 }, "two", 5]) r.push(v); r.join() === "n,2,3,w,""#,
    ]);
}

#[test]
fn a_pattern_writes_a_character_into_a_property() {
    all_true(&[
        r#"var o = {}; ({ "1": o.x } = "one"); o.x === "n""#,
        r#"var o = {}; ({ "1": o["x"], "3": o.y = 7 } = "one"); o.x === "n" && o.y === 7"#,
        r#"var o = {}; ({ "1": o.x, ...o.rest } = "one"); o.x === "n" && JSON.stringify(o.rest) === '{"0":"o","2":"e"}'"#,
    ]);
}

#[test]
fn a_rest_leaves_out_the_characters_before_it() {
    all_true(&[
        r#"var { "1": v, ...rest } = "one"; v === "n" && JSON.stringify(rest) === '{"0":"o","2":"e"}'"#,
        r#"var { "1": v, ...rest } = [1, 2, 3]; v === 2 && JSON.stringify(rest) === '{"0":1,"2":3}'"#,
    ]);
}

#[test]
fn a_number_as_a_name_is_looked_up_as_ever() {
    all_true(&[
        r#"var { "0": v } = [5]; v === 5"#,
        r#"var { "0": v } = new Uint8Array([5]); v === 5"#,
        r#"var { "01": v, "1.5": w, "-1": x, "NaN": y } = { "01": 1, "1.5": 2, "-1": 3, NaN: 4 }; [v, w, x, y].join() === "1,2,3,4""#,
        // What the string does not have comes from its prototypes, and a getter gets the string itself.
        r#"String.prototype[7] = "p"; var { "7": v } = "one"; v === "p""#,
        r#"Object.defineProperty(String.prototype, "7", { get() { "use strict"; return this } }); var { "7": v } = "one"; v === "one""#,
        r#"Number.prototype[1] = "p"; var { "1": v } = 5; v === "p""#,
        // A typed array answers these itself.
        r#"Object.prototype["-0"] = 1; Object.prototype["1.5"] = 1; var { "-0": v, "1.5": w } = new Uint8Array(1); v === undefined && w === undefined"#,
        r#"var r; try { var { "1": v } = null } catch (e) { r = e instanceof TypeError } r"#,
    ]);
}

#[test]
fn a_tag_inside_with_gets_the_object() {
    all_true(&[
        "var o = { f() { return this } }, r; with (o) { r = f`` } r === o",
        "var o = { f() { return this } }, r; with (o) { r = (f)`a${1}b` } r === o",
        "var o = { f(s, x) { return this.k + s[0] + x } , k: 'k' }, r; with (o) { r = f`a${1}` } r === 'ka1'",
        "var o = { f() { return this } }, r; with (o) { r = (() => f``)() } r === o",
        "var o = { f() { return this } }, r; with (o) { r = eval('f``') } r === o",
    ]);
}

#[test]
fn an_optional_call_inside_with_gets_the_object() {
    all_true(&[
        "var o = { f() { return this } }, r; with (o) { r = f?.() } r === o",
        "var o = { f() { return this } }, r; with (o) { r = (f)?.(...[1, 2]) } r === o",
        "var o = { f() { return this }, k: 5 }, r; with (o) { r = f?.().k } r === 5",
        "var o = { f() { return this } }, r; with (o) { r = (() => f?.())() } r === o",
        "var o = { f() { return this } }, r; with (o) { r = eval('f?.()') } r === o",
        "var o = { f() { r = this } }, r, d; with (o) { d = delete f?.() } r === o && d === true",
        // Only the first call is one of the name.
        "var o = { f() { return function () { 'use strict'; return this } } }, r = 1; with (o) { r = f?.()() } r === undefined",
        "var o = { f: null }, r = 1; with (o) { r = f?.(missing) } r === undefined",
        "var o = { f: { g() { return this } } }, r; with (o) { r = f?.g() } r === o.f",
    ]);
}

#[test]
fn the_object_that_has_the_name_is_the_one() {
    all_true(&[
        // A name that the object does not have is called without a `this`.
        "function f() { 'use strict'; return this } var r = [1, 1]; with ({}) { r = [f``, f?.()] } r[0] === undefined && r[1] === undefined",
        "var r = [1, 1]; (function () { let f = function () { 'use strict'; return this }; with ({}) { r = [f``, f?.()] } })(); r[0] === undefined && r[1] === undefined",
        "var o = { f() { return this } }, r; with (o) with ({ g: 1 }) { r = [f``, f?.()] } r[0] === o && r[1] === o",
        "var o = { f() {} }, p = { f() { return this } }, r; with (o) with (p) { r = [f``, f?.()] } r[0] === p && r[1] === p",
        "var o = { f() { 'use strict'; return this }, [Symbol.unscopables]: { f: true } }, f = o.f, r = [1, 1]; with (o) { r = [f``, f?.()] } r[0] === undefined && r[1] === undefined",
        // Outside `with` nothing changes.
        "function f() { 'use strict'; return this } with ({ f }) {} f`` === undefined && f?.() === undefined",
    ]);
}

#[test]
fn the_name_is_looked_up_once() {
    all_true(&[
        // `has` is asked for the lookup and again for the value, as at `f()`.
        "var n = 0, o = new Proxy({ f() { return this } }, { has(t, p) { if (p === 'f') n++; return p in t } }), r; with (o) { r = f`` } r === o && n === 2",
        "var n = 0, o = new Proxy({ f() { return this } }, { has(t, p) { if (p === 'f') n++; return p in t } }), r; with (o) { r = f?.() } r === o && n === 2",
        "var n = 0, o = { get f() { n++; return function () { return this } } }, r; with (o) { r = [f``, f?.()] } r[0] === o && r[1] === o && n === 2",
    ]);
}

#[test]
fn a_name_that_throws_leaves_the_next_call_right() {
    all_true(&[
        "var o = { f() { return this } }, r = []; with (o) { try { g`` } catch (e) { r.push(e instanceof ReferenceError) } try { g?.() } catch (e) { r.push(e instanceof ReferenceError) } r.push(f() === o, f`` === o, f?.() === o) } r.join() === 'true,true,true,true,true'",
        "var o = { get g() { throw 1 }, f() { return this } }, r = []; with (o) { try { g?.() } catch (e) { r.push(e) } r.push(f?.() === o) } r.join() === '1,true'",
    ]);
}
