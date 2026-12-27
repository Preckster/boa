//! The optimiser computes constants through parentheses, and what it takes away changes no meaning.
//! V8 gives the same answers.

use crate::{Context, Script, Source};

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

/// The byte code of a script, as text.
fn code(source: &str) -> String {
    let context = &mut Context::default();
    let script = Script::parse(Source::from_bytes(source), None, context).expect("it is right");
    script.codeblock(context).expect("it compiles").to_string()
}

#[test]
fn a_constant_in_parentheses_is_computed_once() {
    // The same names and places, so the same code but for the numbers' own places in the text.
    for (written, operations) in [
        ("var x = 1; x ^ (7 ^ (5 | 0));", 1),
        ("var x = 1; x ^ ((0 | 12) + (3 ^ 3) ^ 9);", 1),
        ("var x = 1; 10 ^ (9 ^ (4 | 0) + (2 ^ 2) ^ 4) ^ x;", 1),
        ("var x = 1; x ^ (~-33 ^ 5);", 1),
        ("var x = 1; x ^ (x ^ 5);", 2),
    ] {
        let code = code(written);
        let found = ["BitXor", "BitOr", "BitNot", "Add ", "Neg"]
            .iter()
            .map(|name| code.matches(name).count())
            .sum::<usize>();
        assert_eq!(found, operations, "{written}\n{code}");
    }
}

#[test]
fn a_constant_before_a_comma_is_not_loaded() {
    // `StoreInt8` and its like. The empty object is one of them too.
    let loads = |source| code(source).matches("Store").count();
    assert_eq!(loads("var o = {}; (o);"), 1);
    assert_eq!(loads("var o = {}; (5 ^ (3 | 0), o);"), 1);
    assert_eq!(loads("var o = {}; (o, 6);"), 2);
}

#[test]
fn values() {
    all_true(&[
        "(10208 ^ (9941 ^ (41701 | 0) + (22598 ^ 22598) ^ 44598)) === 3558",
        "(function (x) { return x ^ (7 ^ (5 | 0)); })(1) === 3",
        "Object.is(-(0), -0) && Object.is((-0), -0) && Object.is(((0)) * (-1), -0)",
        "(1) + ('2') === '12' && ('a') + ('b') === 'ab' && (1n) + (2n) === 3n",
        "(function () { try { return (1n) + (1); } catch (e) { return e instanceof TypeError; } })()",
        "typeof (1) === 'number' && typeof (void (0)) === 'undefined' && (null) === null",
        "(function (x) { switch (x) { case 7 ^ (1 | 0): return true; case (6): return false; } })(6)",
        "(function (x) { switch (x) { case (x = 9, 5): case (6): return x === 9; } })(6)",
        "(function () { if ((0)) { var x = 1; } return x === undefined; })()",
        "(function () { while ((0)) { return false; } return true; })()",
        "(function () { return ((1) ? 'a' : 'b') === 'a'; })()",
        "(function f() { return 7 ^ (5 | 0); }).toString() === 'function f() { return 7 ^ (5 | 0); }'",
    ]);
}

#[test]
fn what_is_left_is_a_value_and_no_reference() {
    all_true(&[
        "var o = { f() { 'use strict'; return this; } }; (true && o.f)() === undefined",
        "var o = { f() { 'use strict'; return this; } }; ((1) && o.f)() === undefined",
        "var o = { f() { 'use strict'; return this; } }; (0 || o['f'])() === undefined",
        "var o = { f() { 'use strict'; return this; } }; (null ?? o.f)() === undefined",
        "var o = { f() { 'use strict'; return this; } }; ((5 ^ (3 | 0)), o.f)() === undefined",
        "var o = { f() { 'use strict'; return this; } }; (o.f)() === o",
        "var x = 1; (function () { var x = 2; return (true && eval)('x'); })() === 1",
        "var x = 1; (function () { var x = 2; return ((0), eval)('x'); })() === 1",
        "var x = 1; (function () { var x = 2; return (eval)('x'); })() === 2",
        "(function () { try { typeof (true && nowhere); } catch (e) { return e instanceof ReferenceError; } })()",
        "var o = { p: 1 }; delete (true && o.p) && o.p === 1",
        "var f = (true && function () {}); f.name === ''",
        "(true && 5) === 5 && (false || 'a') === 'a' && (0 && nowhere) === 0 && (1 || nowhere) === 1",
        "(null ?? 3) === 3 && (0 ?? nowhere) === 0",
    ]);
}

#[test]
fn delete_of_what_a_constant_leaves_keeps_the_variable() {
    // `delete` of a value is `true` and takes nothing away.
    all_true(&[
        "globalThis.g = 1; delete (true && g) && g === 1",
        "globalThis.g = 1; delete (false || g) && g === 1",
        "globalThis.g = 1; delete (null ?? g) && g === 1",
        "globalThis.g = 1; delete (1 ? g : 0) && g === 1",
        "globalThis.g = 1; delete (0, g) && g === 1",
        "globalThis.g = 1; delete ((true && g)) && g === 1",
        "globalThis.g = 1; delete (true && (g)) && g === 1",
        "globalThis.g = 1; delete (1, true && g) && g === 1",
        "Object.defineProperty(globalThis, 'n', { value: 42 }); delete n === false && delete (true && n) === true",
        "(function () { 'use strict'; var x = 1; return delete (true && x) && x === 1; })()",
        // Parentheses alone keep the name.
        "globalThis.g = 1; delete ((g)) && typeof g === 'undefined'",
    ]);
}

#[test]
fn typeof_and_a_call_of_what_a_constant_leaves() {
    all_true(&[
        "(function () { try { typeof (false || nowhere); } catch (e) { return e instanceof ReferenceError; } })()",
        "(function () { try { typeof (null ?? nowhere); } catch (e) { return e instanceof ReferenceError; } })()",
        "(function () { try { typeof (1 ? nowhere : 0); } catch (e) { return e instanceof ReferenceError; } })()",
        "(function () { try { typeof (0, nowhere); } catch (e) { return e instanceof ReferenceError; } })()",
        "typeof (nowhere) === 'undefined' && typeof ((nowhere)) === 'undefined'",
        "var o = { f() { 'use strict'; return this; } }; (1 ? o.f : 0)() === undefined",
        "var o = { f() { 'use strict'; return this; } }; (0, o.f)() === undefined",
        "var o = { f() { 'use strict'; return this; } }; ((o.f))() === o",
    ]);
}
