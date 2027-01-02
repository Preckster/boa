//! A method that is read on a string, which the loop of the machine answers from the inline cache.

use crate::{Context, Source, js_string};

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
fn methods_of_strings_from_a_warm_place() {
    all_true(&[
        "(function () { var s = 'abc', n = 0; for (var i = 0; i < 9; i++) n += s.charCodeAt(i % 3); return n === 882; })()",
        // The prototype of `String.prototype` has the property.
        "(function () { var r = []; for (var i = 0; i < 4; i++) r.push('a'.hasOwnProperty === Object.prototype.hasOwnProperty); return r.every(v => v); })()",
        // One place, and what it reads changes.
        "(function () { function f(s) { return s.mine; } var a = f('x'); f('x'); String.prototype.mine = 1; f('x'); var b = f('x'); delete String.prototype.mine; return a === undefined && b === 1 && f('x') === undefined; })()",
        "(function () { function f(s) { return s.valueOf; } var v = f(''); f(''); String.prototype.valueOf = 2; return f('') === 2 && v !== 2; })()",
        "(function () { function f(s) { return s.hasOwnProperty; } f(''); f(''); String.prototype.hasOwnProperty = 3; return f('') === 3; })()",
        // A getter runs, with the string as its `this`.
        "(function () { var n = 0; Object.defineProperty(String.prototype, 'g', { get() { 'use strict'; n++; return this; } }); function f(s) { return s.g; } return f('a') === 'a' && f('b') === 'b' && f('c') === 'c' && n === 3; })()",
        // A value that is no string never reads at the prototype of strings, warm as the place is.
        "(function () { function f(v) { return v.toString; } f('a'); f('a'); return f(1) === Number.prototype.toString && f(true) === Boolean.prototype.toString && f(1n) === BigInt.prototype.toString && f(Symbol()) === Symbol.prototype.toString; })()",
        "(function () { function f(v) { return v.charCodeAt; } f('a'); f('a'); if (f(1) !== undefined) return false; try { f(null); } catch (e) { return e instanceof TypeError; } })()",
        // A `String` object and a string at one place.
        "(function () { function f(v) { return v.charCodeAt(0); } var o = new String('b'); return f('a') === 97 && f(o) === 98 && f('a') === 97 && f(o) === 98; })()",
    ]);
}

/// A function reads at the `String.prototype` of its own realm, also with a string from another one.
#[test]
fn the_realm_of_the_reader() {
    let mut context = Context::default();
    let script = "String.prototype.mine = 1; function f(s) { return s.mine; } f('a'); f('a')";
    let first = context.eval(Source::from_bytes(script)).unwrap();
    assert_eq!(first.as_i32(), Some(1));
    let function = context.eval(Source::from_bytes("f")).unwrap();

    let other = context.create_realm().unwrap();
    let old = context.enter_realm(other);
    context
        .global_object()
        .set(js_string!("f"), function, true, &mut context)
        .unwrap();
    let script = "String.prototype.mine = 2; f('a')";
    let seen = context.eval(Source::from_bytes(script)).unwrap();
    context.enter_realm(old);
    assert_eq!(seen.as_i32(), Some(1));
}
