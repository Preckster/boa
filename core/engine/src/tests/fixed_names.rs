//! A variable of an environment that no `with` and no `eval` can hide is read where the compiler put it
//! (`Opcode::GetFixedName`). Every other one is looked up as before.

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

/// The byte code of the script's functions, as text.
fn code(source: &str) -> String {
    let context = &mut Context::default();
    context.set_late_functions(false);
    let script = Script::parse(Source::from_bytes(source), None, context).expect("it is right");
    let mut found = Vec::new();
    let mut open = vec![script.codeblock(context).expect("it compiles")];
    while let Some(block) = open.pop() {
        found.push(block.to_string());
        for constant in &block.constants {
            if let crate::vm::Constant::Function(function) = constant {
                open.push(function.clone());
            }
        }
    }
    found.join("\n")
}

#[test]
fn variables_of_outer_functions_are_read_where_they_are() {
    all_true(&[
        "(function () { var x = 1; return (function () { return x === 1 })() })()",
        "(function () { var a = 1; return (function () { var b = 2; return (function () { return a === 1 && b === 2 })() })() })()",
        "(function () { var a = 1; return (function () { var b = 2; return (function () { var c = 3;
            return (function () { var d = 4; return (function () { return '' + a + b + c + d === '1234' })() })() })() })() })()",
        // One environment for each round, read after the block is left.
        "var f = []; for (let i = 0; i < 3; i++) { f.push(() => i) } f[0]() === 0 && f[2]() === 2",
        // Its own environment, before and after a closure is made of it.
        "(function () { let x = 1; const before = x; const f = () => x; x = 2; return before === 1 && x === 2 && f() === 2 })()",
        "function* g(x) { const f = () => x; yield x; x++; yield x; yield f() }
            const it = g(5); it.next().value === 5 && it.next().value === 6 && it.next().value === 6",
    ]);
}

#[test]
fn a_variable_that_is_not_set_yet_still_throws() {
    all_true(&[
        "(function () { const read = () => { try { return x } catch (e) { return e.constructor.name + ': ' + e.message } };
            const early = read(); let x = 1; return early === 'ReferenceError: x is not defined' && read() === 1 })()",
        "(function () { try { (() => x)(); return false } catch (e) { return e instanceof ReferenceError } const x = 1 })()",
    ]);
}

#[test]
fn eval_and_with_still_hide_a_variable() {
    all_true(&[
        "var o = { x: 2 }; (function () { var x = 1; with (o) { return (() => x)() === 2 } })()",
        "(function () { var x = 1; var o = {}; var f; with (o) { f = () => x } const a = f(); o.x = 2; return a === 1 && f() === 2 })()",
        "(function () { var x = 1; return (function () { const f = () => x; const a = f(); eval('var x = 2');
            return a === 1 && f() === 2 })() })()",
        "(function () { var x = 1; return (function () { eval('var x = 2'); return (() => x)() === 2 })() })()",
        // Code that an `eval` compiles inside a `with`.
        "var o = { x: 2 }; (function () { var x = 1; var r; with (o) { r = eval('(() => x)') } return r() === 2 })()",
        "var o = { x: 2 }; (function () { var x = 1; with (o) { return new (class { y = x })().y === 2 } })()",
    ]);
}

/// A function takes the code of one with the same text, and its variables are elsewhere.
#[test]
fn a_copy_of_a_function_reads_its_own_variables() {
    all_true(&[
        // Another environment of the same depth, another place in it.
        "var f = (function () { var x = 1; return function () { return x } })();
            var g = (function () { var a = 0, x = 2; return function () { return x + 0 * (() => a)() } })();
            f() === 1 && g() === 2 && f() === 1",
        // Another depth, and a function inside the copied one.
        "var f = (function () { var x = 1; return function () { return (() => x)() } })();
            var g = (function () { var a = 0; return (function () { var x = 2;
                return function () { return (() => x)() + 0 * (() => a)() } })() })();
            f() === 1 && g() === 2",
    ]);
}

#[test]
fn only_what_nothing_can_hide_has_the_short_read() {
    let fixed = code("(function () { var x = 1; return function () { return x } })()()");
    assert!(fixed.contains("GetFixedName "), "{fixed}");
    for source in [
        "var o = {}; with (o) { (function () { var x = 1; return function () { return x } })()() }",
        "(function () { var x = 1; eval(''); return function () { return x } })()()",
        "(function () { var x = 1; return function () { eval(''); return x } })()()",
    ] {
        let hidden = code(source);
        assert!(!hidden.contains("GetFixedName "), "{source}\n{hidden}");
    }
}
