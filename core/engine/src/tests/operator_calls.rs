//! Calls of functions that only apply one operator need no frame (topic `operator-calls`, see
//! `PRECK.md`). No script can see whether a call took this way, so the tests count the calls that
//! did, beside what the script gets.

use super::own_write::all_true;
use crate::{Context, Source, vm::TAKEN_OPERATOR_CALLS};

/// How many calls of `script` needed no frame. The script has to give `true`.
fn taken_in(context: &mut Context, script: &str) -> usize {
    let before = TAKEN_OPERATOR_CALLS.get();
    let value = context.eval(Source::from_bytes(script)).expect(script);
    assert_eq!(value.as_boolean(), Some(true), "{script}");
    TAKEN_OPERATOR_CALLS.get() - before
}

fn taken(script: &str) -> usize {
    taken_in(&mut Context::default(), script)
}

#[test]
fn every_operator_gives_what_it_gives_in_line() {
    for operator in [
        "+", "-", "*", "/", "%", "**", "&", "|", "^", "<<", ">>", ">>>", "==", "!=", "===", "!==",
        "<", "<=", ">", ">=",
    ] {
        let script = format!(
            "const f = (a, b) => a {operator} b;
             const values = [0, -0, 1, -1, 2, 3, 31, 33, 0.5, -2.5, 2147483647, -2147483648, 4294967296, 1e300, NaN, Infinity, -Infinity];
             values.every(x => values.every(y => Object.is(f(x, y), x {operator} y)))"
        );
        // 17 values on each side.
        assert_eq!(taken(&script), 289, "{operator}");
    }
}

#[test]
fn the_forms_of_functions_that_need_no_frame() {
    for (script, calls) in [
        ("function f(a, b) { return a - b } f(5, 3) === 2 && f(3, 5) === -2", 2),
        ("const f = function (a, b) { return (b - a); }; f(5, 3) === -2", 1),
        ("const o = { f(a, b) { return a * b } }; o.f(6, 7) === 42", 1),
        ("class C { static f(a, b) { return a % b } } C.f(7, 4) === 3", 1),
        ("function f(a) { return a * a } f(3) === 9", 1),
        ("function f(a, a) { return a + a } f(1, 2) === 4", 1),
        ("new Function('a', 'b', 'return a ^ b')(6, 3) === 5", 1),
        (
            "function f(s, a, b) { switch (s) { case 847793: return a + b; case 285904: return a >= b; case 1.5: return b - a } }
             f(847793, 2, 3) === 5 && f(285904, 2, 3) === false && f(1.5, 2, 3) === 1",
            3,
        ),
        // The first of two cases with one number; the selector is not the first parameter.
        (
            "function f(a, b, s) { switch (s) { case 0: return a + b; case 0: return a - b } } f(2, 3, -0) === 5",
            1,
        ),
        // Through built-ins, which call it from Rust.
        ("[3, 1, 2].sort((a, b) => a - b).join() === '1,2,3'", 3),
        ("[1, 2, 3, 4].reduce((a, b) => a + b) === 10", 3),
        (
            "function f(a, b) { return a - b }
             f.call(null, 5, 3) === 2 && f.apply(null, [5, 3]) === 2 && Reflect.apply(f, {}, [5, 3]) === 2 && f.bind(null, 5)(3) === 2 && new Proxy(f, {})(5, 3) === 2 && f(...[5, 3]) === 2",
            6,
        ),
    ] {
        let found = taken(script);
        // A sort may compare more or less often.
        if script.contains("sort") {
            assert!(found >= 2, "{script}");
        } else {
            assert_eq!(found, calls, "{script}");
        }
    }
}

#[test]
fn other_functions_get_their_frame() {
    for script in [
        "function f(a, b = 1) { return a + b } f(1) === 2 && f(1, 2) === 3",
        "function f(a, ...b) { return a + b } f(1, 2) === '12'",
        "function f([a], b) { return a + b } f([1], 2) === 3",
        "function f(a) { return a + 1 } f(2) === 3",
        "var c = 1; function f(a) { return a + c } f(2) === 3",
        "function f(a, b) { return a && b } f(1, 2) === 2",
        "function f(a, b) { return a, b } f(1, 2) === 2",
        "function f(a, b) { return a in b } try { f(1, 2); false } catch (e) { e instanceof TypeError }",
        "function f(a, b) { return a instanceof b } try { f(1, 2); false } catch (e) { e instanceof TypeError }",
        "function f(a, b) { ; return a + b } f(1, 2) === 3",
        "function f(a, b) { a + b } f(1, 2) === undefined",
        "function f(s, a) { switch (s) { case 1: return a + a; default: return a - a } } f(1, 2) === 4 && f(2, 2) === 0",
        "var k = 1; function f(s, a) { switch (s) { case k: return a + a } } f(1, 2) === 4",
        "function f(s, a) { switch (s) { case 1: case 2: return a + a } } f(1, 2) === 4",
        "function* f(a, b) { return a + b } f(1, 2).next().value === 3",
        "async function f(a, b) { return a + b } f(1, 2) instanceof Promise",
        "function f(a, b) { return a + b } typeof new f(1, 2) === 'object'",
        "class C { constructor(a, b) { return a + b } } try { C(1, 2); false } catch (e) { e instanceof TypeError }",
    ] {
        assert_eq!(taken(script), 0, "{script}");
    }
}

#[test]
fn values_that_are_not_numbers_go_the_old_way() {
    for script in [
        "const f = (a, b) => a + b; f('1', 2) === '12' && f(1, '2') === '12' && f(1n, 2n) === 3n && f(true, 1) === 2 && f(null, 1) === 1",
        // `valueOf` runs once for each operand, the left one first, at every call.
        "const log = [];
         const v = (name, n) => ({ valueOf() { log.push(name); return n } });
         const f = (a, b) => b - a;
         f(v('a', 1), v('b', 5)) === 4 && f(v('c', 1), 5) === 4 && f(1, v('d', 5)) === 4 && log.join('') === 'bacd'",
        "function f(s, a, b) { switch (s) { case 1: return a + b } }
         f('1', 2, 3) === undefined && f({ valueOf() { throw 1 } }, 2, 3) === undefined && f(2, 2, 3) === undefined && f() === undefined && f(1, '2', 3) === '23'",
    ] {
        assert_eq!(taken(script), 0, "{script}");
    }
}

#[test]
fn arguments_are_read_before_the_call_as_before() {
    // The getters belong to the caller: each runs once, in order, also the one of an argument that
    // the function has no parameter for.
    let script = "const log = [];
         const o = { get x() { log.push('x'); return 5 }, get y() { log.push('y'); return 3 }, get z() { log.push('z'); return 1 } };
         const f = (a, b) => a - b;
         f(o.x, o.y, o.z) === 2 && log.join('') === 'xyz'";
    assert_eq!(taken(script), 1);

    // A getter that gives the function itself, another one each time.
    let script = "let n = 0;
         const o = { get f() { return n++ ? (a, b) => a * b : (a, b) => a + b } };
         o.f(2, 5) === 7 && o.f(2, 5) === 10";
    assert_eq!(taken(script), 2);
}

#[test]
fn too_few_and_too_many_arguments() {
    let script = "function f(a, b) { return a + b }
         Number.isNaN(f(1)) && Number.isNaN(f()) && f(1, 2, 3, 4, 5) === 3";
    assert_eq!(taken(script), 1);
    // What is left of the call is taken off the stack.
    let script = "function f(a, b) { return a + b }
         const all = [f(1, 2, 3), f(4, 5), f(6, 7, 8, 9)]; all.join() === '3,9,13'";
    assert_eq!(taken(script), 3);
}

#[test]
fn a_replaced_function_is_the_one_that_runs() {
    let script = "const o = { f: (a, b) => a + b };
         let g = o.f;
         const all = [];
         for (let i = 0; i < 4; i++) {
             all.push(o.f(6, 2), g(6, 2));
             if (i === 1) { o.f = (a, b) => a - b; g = function (a, b) { return String(a) + b } }
         }
         all.join() === '8,8,8,8,4,62,4,62'";
    assert_eq!(taken(script), 6);
}

#[test]
fn exceptions_and_their_stack() {
    all_true(&[
        "function f(a, b) { return a + b } try { f(1n, 1); false } catch (e) { e instanceof TypeError }",
        "const boom = new Error('boom'); function f(a, b) { return a * b } try { f(2, { valueOf() { throw boom } }); false } catch (e) { e === boom }",
        // The stack of an error from inside the function still names it.
        "function thrower() { return new Error('x').stack }
         function f(a, b) { return a - b }
         function outer(x) { return f(x, 1) }
         const seen = outer({ valueOf() { return thrower().length } });
         typeof seen === 'number'",
    ]);
    // The same text of `stack`, whether or not another call took the short way before.
    let script = "function f(a, b) { return a + b }
         const v = { valueOf() { throw new Error('in valueOf') } };
         const stack = () => { try { f(v, 1) } catch (e) { return String(e.stack) } };
         const all = [];
         // One place calls `stack`, so that only the short way could make a difference.
         for (let i = 0; i < 2; i++) { all.push(stack()); f(1, 2) }
         all[0].includes('valueOf') && all[1] === all[0]";
    assert_eq!(taken(script), 2);
}

#[test]
fn a_call_where_the_stack_is_full_still_throws() {
    let mut context = Context::default();
    context.runtime_limits_mut().set_recursion_limit(8);
    // The first call compiles `f`: before it, nothing is known about the body.
    let script = "function f(a, b) { return a + b }
         f(1, 2);
         function down(n) { try { return down(n + 1) } catch (e) { try { f(1, 2); return false } catch (inner) { return inner instanceof RangeError } } }
         down(0)";
    // Only the first call, not the one where the stack is full.
    assert_eq!(taken_in(&mut context, script), 1);
}

#[test]
#[cfg(feature = "annex-b")]
fn a_function_that_is_compiled_at_its_first_call() {
    let mut context = Context::default();
    context.set_late_functions(true);
    let script = "const all = [];
         for (let i = 0; i < 3; i++) { const f = function (a, b) { return a + b }; all.push(f(i, 1), f(i, 2)) }
         all.join() === '1,2,2,3,3,4'";
    assert_eq!(taken_in(&mut context, script), 6);
}
