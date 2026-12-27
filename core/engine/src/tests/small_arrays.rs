//! An array literal of one to four elements is made by one opcode. It is the array that pushing the elements one after
//! the other gives, and the elements are evaluated in the same order. V8 gives the same answers.

use crate::{Context, JsValue, Script, Source, object::IndexedProperties};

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

/// How the elements of the array are stored, how many there are and for how many there is room.
fn storage(source: &str) -> (&'static str, usize, usize) {
    let value = Context::default()
        .eval(Source::from_bytes(source))
        .expect("it runs");
    let object = value.as_object().expect("an array");
    let object = object.borrow();
    match &object.properties().indexed_properties {
        IndexedProperties::DenseI32(elements) => ("integers", elements.len(), elements.capacity()),
        IndexedProperties::DenseF64(elements) => ("numbers", elements.len(), elements.capacity()),
        IndexedProperties::DenseElement(elements) => {
            ("values", elements.len(), elements.capacity())
        }
        _ => ("sparse", 0, 0),
    }
}

/// The byte code of a script, as text.
fn code(source: &str) -> String {
    let context = &mut Context::default();
    let script = Script::parse(Source::from_bytes(source), None, context).expect("it is right");
    script.codeblock(context).expect("it compiles").to_string()
}

#[test]
fn the_elements_have_room_for_just_them() {
    assert_eq!(storage("[7]"), ("integers", 1, 1));
    assert_eq!(storage("[1, 2]"), ("integers", 2, 2));
    assert_eq!(storage("[1, 2, 3, 4]"), ("integers", 4, 4));
    assert_eq!(storage("[1, 2.5]"), ("numbers", 2, 2));
    assert_eq!(storage("[2.5, 1, NaN]"), ("numbers", 3, 3));
    assert_eq!(storage("[1, 'a']"), ("values", 2, 2));
    assert_eq!(storage("[1.5, undefined, 2]"), ("values", 3, 3));
    assert_eq!(storage("[null]"), ("values", 1, 1));
}

#[test]
fn which_literals_take_one_opcode() {
    for source in ["[1]", "[1, 2]", "[1, [2], 3, 4]", "[1, 2,]"] {
        let code = code(source);
        assert!(code.contains("StoreSmallArray"), "{source}\n{code}");
        assert!(!code.contains("PushValueToArray"), "{source}\n{code}");
    }
    for source in ["[]", "[1, 2, 3, 4, 5]", "[1, , 2]", "[,]", "[...'ab', 1]"] {
        let code = code(source);
        assert!(!code.contains("StoreSmallArray"), "{source}\n{code}");
    }
}

#[test]
fn the_same_array_as_before() {
    all_true(&[
        "[1, 2].length === 2 && [1, 2][1] === 2 && !(2 in [1, 2])",
        "const a = [1, 'b', null, undefined]; a.length === 4 && 3 in a && JSON.stringify(a) === '[1,\"b\",null,null]'",
        "Object.is([-0][0], -0) && Object.is([-0, 1][0], -0) && Object.is([1, NaN][1], NaN) && Object.is([1, -0][1], -0)",
        "const a = [1]; a.push(2); a.push('c'); a[3] = 4; a.length === 4 && a.join() === '1,2,c,4'",
        "const a = [1, 2]; a.length = 1; a[4] = 5; a.length === 5 && !(1 in a) && a[0] === 1",
        "const a = [1, 2, 3, 4]; a.shift() === 1 && a.unshift(9, 8) === 5 && a.join() === '9,8,2,3,4'",
        "const d = Object.getOwnPropertyDescriptor(['x', 'y'], 1); d.value === 'y' && d.writable && d.enumerable && d.configurable",
        "const d = Object.getOwnPropertyDescriptor(['x', 'y'], 'length'); d.value === 2 && d.writable && !d.enumerable && !d.configurable",
        "Array.isArray([1]) && Object.getPrototypeOf([1]) === Array.prototype && [1] !== [1]",
        "function f() { return [1, 2]; } const a = f(), b = f(); a[0] = 5; b[0] === 1",
        "[[1, 2], [3, [4]]].flat(3).join() === '1,2,3,4'",
        // Nobody sees the literal being filled, and a setter of the prototype is not asked.
        "let asked = 0; Object.defineProperty(Array.prototype, 0, { set() { asked++; }, configurable: true }); const a = [7, 8]; asked === 0 && a[0] === 7",
    ]);
}

#[test]
fn elements_are_evaluated_in_their_order() {
    all_true(&[
        "(function () { let x = 1; const a = [x, x = 5, x]; return a.join() === '1,5,5'; })()",
        "(function () { let x = 1; const a = [x, x++, ++x, x]; return a.join() === '1,1,3,3'; })()",
        "(function () { let x = 1; const a = [x, [x = 2], x]; return a.join() === '1,2,2'; })()",
        "(function () { let x = 1; const a = [x, (() => x = 9)(), x]; return a.join() === '1,9,9'; })()",
        "(function (x) { x = [x, x]; return x.length === 2 && x[0] === 3 && x[1] === 3; })(3)",
        "(function (x) { x = [x, [x]]; x = [x[1], x]; return x[0][0] === 3 && x[1][0] === 3; })(3)",
        "const log = []; const f = n => (log.push(n), n); [f(1), f(2), f(3), f(4)]; log.join() === '1,2,3,4'",
        // An error in an element leaves the variable alone.
        "(function () { let x = 1; try { x = [2, (() => { throw 0; })()]; } catch {} return x === 1; })()",
        "(function () { try { [1, y]; let y; } catch (e) { return e instanceof ReferenceError; } })()",
        "(function () { try { [y, 1]; let y; } catch (e) { return e instanceof ReferenceError; } })()",
        // The elements before a `yield` wait in the generator.
        "function* g(x) { return [x, yield 1, x = 7, yield 2]; } const i = g(5); i.next(); i.next('a'); const a = i.next('b').value; a.join() === '5,a,7,b'",
        "const o = { m() { return [this.v, super.toString === Object.prototype.toString]; }, v: 4 }; o.m().join() === '4,true'",
    ]);
}

#[test]
fn a_collection_at_every_allocation_keeps_the_elements() {
    boa_gc::control::set_young(0);
    let context = &mut Context::default();
    let result = context.eval(Source::from_bytes(
        "let kept = []; for (let i = 0; i < 40; i++) { const o = { i }; const a = [o, [i, { i }], 'x' + i]; if (i % 3) kept.push(a); }
         kept.length === 26 && kept.every(a => a[0].i === a[1][0] && a[1][1].i === a[0].i && a[2] === 'x' + a[0].i)",
    ));
    boa_gc::control::set_young(8 << 20);
    assert_eq!(result.expect("it runs"), JsValue::from(true));
}
