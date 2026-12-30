//! The short ways of `get RegExp.prototype.flags`, `instanceof` and `Array.from` (topic `cheap-builtins`): where a
//! script could see the steps, they are all still taken.

use crate::{JsNativeErrorKind, TestAction, js_string, run_test_actions};

#[test]
fn flags_of_an_unchanged_expression() {
    run_test_actions([
        TestAction::assert_eq("/a/.flags", js_string!("")),
        TestAction::assert_eq("/a/dgimsuy.flags", js_string!("dgimsuy")),
        TestAction::assert_eq("/a/ysmigd.flags", js_string!("dgimsy")),
        TestAction::assert_eq("/a/v.flags", js_string!("v")),
        TestAction::assert_eq("const r = /a/g; r.lastIndex = 7; r.flags", js_string!("g")),
    ]);
}

#[test]
fn flags_asks_what_was_changed() {
    run_test_actions([
        TestAction::run(
            "const r = /a/g; r.sticky = 0; Object.defineProperty(r, 'global', { value: false, configurable: true });",
        ),
        TestAction::assert_eq("r.flags", js_string!("")),
        TestAction::run("const own = /a/; Object.defineProperty(own, 'unicode', { value: 1 });"),
        TestAction::assert_eq("own.flags", js_string!("u")),
        TestAction::run("class R extends RegExp { get global() { return true; } }"),
        TestAction::assert_eq("new R('a').flags", js_string!("g")),
        TestAction::run(
            "const other = /a/; Object.setPrototypeOf(other, { __proto__: RegExp.prototype, dotAll: true });",
        ),
        TestAction::assert_eq("other.flags", js_string!("s")),
    ]);
}

#[test]
fn flags_calls_a_replaced_getter_of_the_prototype() {
    for (name, letter) in [
        ("hasIndices", "d"),
        ("global", "g"),
        ("ignoreCase", "i"),
        ("multiline", "m"),
        ("dotAll", "s"),
        ("unicode", "u"),
        ("unicodeSets", "v"),
        ("sticky", "y"),
    ] {
        run_test_actions([
            TestAction::run(format!(
                "let calls = 0; Object.defineProperty(RegExp.prototype, '{name}', {{ get() {{ calls++; return true; }} }});"
            )),
            TestAction::assert_eq("/a/.flags", js_string!(letter)),
            TestAction::assert_eq("calls", 1),
        ]);
    }
}

#[test]
fn flags_reads_a_value_put_in_place_of_a_getter() {
    run_test_actions([
        TestAction::run("Object.defineProperty(RegExp.prototype, 'multiline', { value: 'yes' });"),
        TestAction::assert_eq("/a/.flags", js_string!("m")),
    ]);
}

#[test]
fn instanceof_along_the_prototypes() {
    run_test_actions([
        TestAction::run("class A {} class B extends A {} class C extends B {} function F() {}"),
        TestAction::assert("new C() instanceof A"),
        TestAction::assert("!(new A() instanceof C)"),
        TestAction::assert("[] instanceof Array && [] instanceof Object"),
        TestAction::assert("!(1 instanceof F) && !({} instanceof F)"),
        TestAction::assert("new (F.bind())() instanceof F.bind()"),
    ]);
}

#[test]
fn instanceof_asks_what_was_put_in_the_way() {
    run_test_actions([
        TestAction::run("class A { static [Symbol.hasInstance](v) { return v === 1; } } class B extends A {}"),
        TestAction::assert("1 instanceof B"),
        TestAction::run("let got = 0; class G { static get [Symbol.hasInstance]() { got++; return () => true; } }"),
        TestAction::assert("2 instanceof G"),
        TestAction::assert_eq("got", 1),
        TestAction::run(
            "function P() {} const seen = [];
             Object.setPrototypeOf(P, new Proxy(Function.prototype, { get(t, k) { seen.push(k); return t[k]; } }));",
        ),
        TestAction::assert("new P() instanceof P"),
        TestAction::assert("seen.length === 1 && seen[0] === Symbol.hasInstance"),
        TestAction::run("function N() {} Object.setPrototypeOf(N, null);"),
        TestAction::assert("new N() instanceof N"),
        TestAction::run("function H() {} Object.setPrototypeOf(H, { [Symbol.hasInstance]: () => true });"),
        TestAction::assert("3 instanceof H"),
    ]);
}

#[test]
fn instanceof_a_prototype_that_is_no_object() {
    run_test_actions([
        TestAction::run("function F() {} F.prototype = 1;"),
        TestAction::assert_native_error(
            "({}) instanceof F",
            JsNativeErrorKind::Type,
            "function has non-object prototype in instanceof check",
        ),
    ]);
}

#[test]
fn array_from_copies_an_array() {
    run_test_actions([
        TestAction::run("const ints = [1, 2, 3], floats = [1.5, 2], mixed = [1, 'a', {}];"),
        TestAction::run("const copy = Array.from(ints); copy[0] = 9; copy.push(4);"),
        TestAction::assert_eq(
            "ints.join() + ';' + copy.join()",
            js_string!("1,2,3;9,2,3,4"),
        ),
        TestAction::assert_eq("Array.from(floats).join()", js_string!("1.5,2")),
        TestAction::assert("Array.from(mixed)[2] === mixed[2]"),
        TestAction::assert_eq("Array.from([]).length", 0),
        TestAction::assert("Array.from.call(undefined, ints).length === 3"),
    ]);
}

#[test]
fn array_from_fills_holes_as_the_iterator_does() {
    run_test_actions([
        TestAction::run("const end = [1]; end.length = 3;"),
        TestAction::assert_eq("Array.from(end).length", 3),
        TestAction::assert("2 in Array.from(end)"),
        TestAction::run(
            "Array.prototype[1] = 'p'; const middle = [0, , 2]; const short = [0]; short.length = 2;",
        ),
        TestAction::assert_eq("Array.from(middle).join()", js_string!("0,p,2")),
        TestAction::assert_eq("Array.from(short).join()", js_string!("0,p")),
    ]);
}

#[test]
fn array_from_takes_the_steps_that_were_changed() {
    run_test_actions([
        TestAction::run("const own = [1, 2]; own[Symbol.iterator] = function* () { yield 'own'; };"),
        TestAction::assert_eq("Array.from(own).join()", js_string!("own")),
        TestAction::run("function C() {} const made = Array.from.call(C, [1, 2]);"),
        TestAction::assert("made instanceof C && made.length === 2 && made[1] === 2"),
        TestAction::assert_eq("Array.from([1, 2], v => v * 2).join()", js_string!("2,4")),
        TestAction::run(
            "let steps = 0; const proto = Object.getPrototypeOf([][Symbol.iterator]()), next = proto.next;
             proto.next = function () { steps++; return next.call(this); };",
        ),
        TestAction::assert_eq("Array.from([1, 2]).join()", js_string!("1,2")),
        TestAction::assert_eq("steps", 3),
        TestAction::run("Array.prototype[Symbol.iterator] = function* () { yield 'replaced'; };"),
        TestAction::assert_eq("Array.from([1, 2]).join()", js_string!("replaced")),
    ]);
}

#[test]
fn a_known_name_is_read_from_its_remembered_place() {
    run_test_actions([
        TestAction::run(
            "const of = { [Symbol.iterator]() { let i = 0; return { next() { return { done: i > 3, value: i++ }; } }; } };",
        ),
        TestAction::assert_eq("Array.from(of).join()", js_string!("0,1,2,3")),
        #[allow(clippy::redundant_closure_for_method_calls)]
        TestAction::inspect_context(|context| assert!(context.vm.keyed_cache.hits.get() > 0)),
    ]);
}

#[test]
fn a_known_name_calls_its_getter_and_sees_later_changes() {
    run_test_actions([
        TestAction::run(
            "let got = 0;
             const of = { [Symbol.iterator]() { let i = 0; return { get next() { got++; return () => ({ done: i > 0, value: i++ }); } }; } };",
        ),
        TestAction::assert_eq("Array.from(of).join()", js_string!("0")),
        TestAction::assert_eq("got", 1),
        TestAction::run("const r = /a/; r.test('a'); RegExp.prototype.exec = () => null;"),
        TestAction::assert("!r.test('a')"),
    ]);
}
