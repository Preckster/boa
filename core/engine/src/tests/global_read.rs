//! A global name that the loop of the machine reads from the inline cache.

use crate::{Context, Source};

/// Runs the scripts of each list one after the other, in a context for each list, and names every list whose
/// last script does not give `true`.
fn all_true(lists: &[&[&str]]) {
    let mut wrong = Vec::new();
    for list in lists {
        let mut context = Context::default();
        let mut last = None;
        for source in *list {
            last = Some(context.eval(Source::from_bytes(source)));
        }
        match last {
            Some(Ok(value)) if value.as_boolean() == Some(true) => {}
            other => wrong.push(format!("{list:?}\n    {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn global_names_from_a_warm_place() {
    all_true(&[
        &[
            "var a = 1; function f() { return a; } f(); f(); var b = f(); a = 2; b === 1 && f() === 2",
        ],
        // A property of the prototype of the global object.
        &[
            "Object.prototype.up = 1; function f() { return up; } f(); f() === 1 && (Object.prototype.up = 2, f() === 2)",
        ],
        &[
            "this.gone = 1; function f() { return gone; } f(); f(); delete this.gone; try { f(); false; } catch (e) { e instanceof ReferenceError; }",
        ],
        // A getter runs each time.
        &[
            "var n = 0; Object.defineProperty(this, 'g', { get() { return ++n; }, configurable: true }); function f() { return g; } f() === 1 && f() === 2 && f() === 3",
        ],
        // A `let` of a later script hides the property, and other names declared so do not.
        &[
            "this.x = 1; function f() { return x; } f(); f()",
            "let x = 2",
            "f() === 2 && f() === 2",
        ],
        &[
            "this.x = 1; function f() { return x; } f(); f()",
            "let y = 2",
            "f() === 1 && f() === 1",
        ],
        &[
            "function f() { return Math; } let y = 0; f(); f()",
            "const Math = 3",
            "f() === 3",
        ],
        // A `with`, and an `eval` that declares the name.
        &[
            "var v = 1; var o = {}; var r = []; with (o) { for (var i = 0; i < 4; i++) { r.push(v); o.v = 2; } } r.join() === '1,2,2,2'",
        ],
        &[
            "var v = 1; var o = {}; var f; with (o) { f = function () { return v; }; } f(); f(); o.v = 2; f() === 2",
        ],
        &[
            "var v = 1; (function () { var r = []; for (var i = 0; i < 3; i++) { r.push(v); if (i === 1) eval('var v = 2'); } return r.join() === '1,1,2'; })()",
        ],
        &[
            "var v = 1; function outer(s) { function f() { return v; } var a = f(); f(); eval(s); return a === 1 && f() === 2; } outer('var v = 2')",
        ],
        // The same where the function has a scope of its own, which neither the `with` nor the `eval` has marked
        // as the innermost one: `x` is kept for the arrow.
        &[
            "var v = 1; var o = {}; var f; with (o) { f = function () { var x = 0; (() => x); return v; }; } f(); f(); o.v = 2; f() === 2",
        ],
        &[
            "var v = 1; function outer(s) { function f() { var x = 0; (() => x); return v; } var a = f(); f(); eval(s); return a === 1 && f() === 2; } outer('var v = 2')",
        ],
        // The scope of a generator is made before the `eval` runs, so the `eval` marks only the ones further out.
        &[
            "var v = 1; function outer(s) { function* f() { var x = 0; (() => x); for (;;) yield v; } var g = f(); var a = g.next().value; g.next(); eval(s); return a === 1 && g.next().value === 2; } outer('var v = 2')",
        ],
        // A function that an `eval` made, whose own code has no `eval` above it, and a later `eval`.
        &[
            "var v = 1; function outer() { var g = eval('(function () { return v; })'); var a = g(); g(); eval('var v = 2'); return a === 1 && g() === 2; } outer()",
        ],
    ]);
}

/// A function reads at the global object of its own realm.
#[test]
fn the_realm_of_the_reader() {
    let mut context = Context::default();
    let script = "var mine = 1; function f() { return mine; } f(); f()";
    context.eval(Source::from_bytes(script)).unwrap();
    let function = context.eval(Source::from_bytes("f")).unwrap();

    let other = context.create_realm().unwrap();
    let old = context.enter_realm(other);
    context
        .global_object()
        .set(crate::js_string!("f"), function, true, &mut context)
        .unwrap();
    let seen = context
        .eval(Source::from_bytes("var mine = 2; f()"))
        .unwrap();
    context.enter_realm(old);
    assert_eq!(seen.as_i32(), Some(1));
}
