use boa_macros::js_str;
use indoc::indoc;

use crate::{JsNativeErrorKind, JsValue, TestAction, js_string, run_test_actions};

#[test]
fn json_sanity() {
    run_test_actions([
        TestAction::assert_eq(r#"JSON.parse('{"aaa":"bbb"}').aaa"#, js_str!("bbb")),
        TestAction::assert_eq(
            r#"JSON.stringify({aaa: 'bbb'})"#,
            js_string!(r#"{"aaa":"bbb"}"#),
        ),
    ]);
}

#[test]
fn json_stringify_remove_undefined_values_from_objects() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({ aaa: undefined, bbb: 'ccc' })"#,
        js_string!(r#"{"bbb":"ccc"}"#),
    )]);
}

#[test]
fn json_stringify_remove_function_values_from_objects() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({ aaa: () => {}, bbb: 'ccc' })"#,
        js_string!(r#"{"bbb":"ccc"}"#),
    )]);
}

#[test]
fn json_stringify_remove_symbols_from_objects() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({ aaa: Symbol(), bbb: 'ccc' })"#,
        js_string!(r#"{"bbb":"ccc"}"#),
    )]);
}

#[test]
fn json_stringify_replacer_array_strings() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({aaa: 'bbb', bbb: 'ccc', ccc: 'ddd'}, ['aaa', 'bbb'])"#,
        js_string!(r#"{"aaa":"bbb","bbb":"ccc"}"#),
    )]);
}

#[test]
fn json_stringify_replacer_array_numbers() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({ 0: 'aaa', 1: 'bbb', 2: 'ccc'}, [1, 2])"#,
        js_string!(r#"{"1":"bbb","2":"ccc"}"#),
    )]);
}

#[test]
fn json_stringify_replacer_function() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            JSON.stringify({ aaa: 1, bbb: 2}, (key, value) => {
                if (key === 'aaa') {
                    return undefined;
                }

                return value;
            })
        "#},
        js_string!(r#"{"bbb":2}"#),
    )]);
}

#[test]
fn json_stringify_arrays() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify(['a', 'b'])",
        js_string!(r#"["a","b"]"#),
    )]);
}

#[test]
fn json_stringify_object_array() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify([{a: 'b'}, {b: 'c'}])",
        js_string!(r#"[{"a":"b"},{"b":"c"}]"#),
    )]);
}

#[test]
fn json_stringify_array_converts_undefined_to_null() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify([undefined])",
        js_str!("[null]"),
    )]);
}

#[test]
fn json_stringify_array_converts_function_to_null() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify([() => {}])",
        js_str!("[null]"),
    )]);
}

#[test]
fn json_stringify_array_converts_symbol_to_null() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify([Symbol()])",
        js_str!("[null]"),
    )]);
}
#[test]
fn json_stringify_function_replacer_propagate_error() {
    run_test_actions([TestAction::assert_opaque_error(
        "JSON.stringify({x: 1}, (key, value) => { throw 1 })",
        1,
    )]);
}

#[test]
fn json_stringify_function() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify(() => {})",
        JsValue::undefined(),
    )]);
}

#[test]
fn json_stringify_undefined() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify(undefined)",
        JsValue::undefined(),
    )]);
}

#[test]
fn json_stringify_symbol() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify(Symbol())",
        JsValue::undefined(),
    )]);
}

#[test]
fn json_stringify_no_args() {
    run_test_actions([TestAction::assert_eq(
        "JSON.stringify()",
        JsValue::undefined(),
    )]);
}

#[test]
fn json_stringify_fractional_numbers() {
    run_test_actions([TestAction::assert_eq("JSON.stringify(1.2)", js_str!("1.2"))]);
}

#[test]
fn json_stringify_pretty_print() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({a: "b", b: "c"}, undefined, 4)"#,
        js_string!(indoc! {r#"
            {
                "a": "b",
                "b": "c"
            }"#
        }),
    )]);
}

#[test]
fn json_stringify_pretty_print_four_spaces() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({a: "b", b: "c"}, undefined, 4.3)"#,
        js_string!(indoc! {r#"
            {
                "a": "b",
                "b": "c"
            }"#
        }),
    )]);
}

#[test]
fn json_stringify_pretty_print_twenty_spaces() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({a: "b", b: "c"}, undefined, 20)"#,
        js_string!(indoc! {r#"
            {
                      "a": "b",
                      "b": "c"
            }"#
        }),
    )]);
}

#[test]
fn json_stringify_pretty_print_with_number_object() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({a: "b", b: "c"}, undefined, new Number(10))"#,
        js_string!(indoc! {r#"
            {
                      "a": "b",
                      "b": "c"
            }"#
        }),
    )]);
}

#[test]
fn json_stringify_pretty_print_bad_space_argument() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({a: "b", b: "c"}, undefined, [])"#,
        js_string!(r#"{"a":"b","b":"c"}"#),
    )]);
}

#[test]
fn json_stringify_pretty_print_with_too_long_string() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({a: "b", b: "c"}, undefined, "abcdefghijklmn")"#,
        js_string!(indoc! {r#"
            {
            abcdefghij"a": "b",
            abcdefghij"b": "c"
            }"#
        }),
    )]);
}

#[test]
fn json_stringify_pretty_print_with_string_object() {
    run_test_actions([TestAction::assert_eq(
        r#"JSON.stringify({a: "b", b: "c"}, undefined, new String("abcd"))"#,
        js_string!(indoc! {r#"
            {
            abcd"a": "b",
            abcd"b": "c"
            }"#
        }),
    )]);
}

#[test]
fn json_parse_array_with_reviver() {
    run_test_actions([
        TestAction::run_harness(),
        TestAction::run(indoc! {r#"
                function reviver(k, v){
                    if (typeof v == 'number') {
                        return v * 2;
                    } else {
                        return v;
                    }
                }
            "#}),
        TestAction::assert("arrayEquals(JSON.parse('[1,2,3,4]', reviver), [2,4,6,8])"),
    ]);
}

#[test]
fn json_parse_object_with_reviver() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                var jsonString = JSON.stringify({
                    firstname: "boa",
                    lastname: "snake"
                });

                function dataReviver(key, value) {
                    if (key == 'lastname') {
                        return 'interpreter';
                    } else {
                        return value;
                    }
                }

                var jsonObj = JSON.parse(jsonString, dataReviver);
            "#}),
        TestAction::assert_eq("jsonObj.firstname", js_str!("boa")),
        TestAction::assert_eq("jsonObj.lastname", js_str!("interpreter")),
    ]);
}

#[test]
fn json_parse_sets_prototypes() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                const jsonString = "{\"ob\":{\"ject\":1},\"arr\": [0,1]}";
                const jsonObj = JSON.parse(jsonString);
            "#}),
        TestAction::assert("Object.getPrototypeOf(jsonObj.ob) === Object.prototype"),
        TestAction::assert("Object.getPrototypeOf(jsonObj.arr) === Array.prototype"),
    ]);
}

#[test]
fn json_fields_should_be_enumerable() {
    run_test_actions([
        TestAction::assert(indoc! {r#"
                var a = JSON.parse('{"x":0}');
                a.propertyIsEnumerable('x')
            "#}),
        TestAction::assert(indoc! {r#"
                var b = JSON.parse('[0, 1]');
                b.propertyIsEnumerable('0');
            "#}),
    ]);
}

#[test]
fn json_parse_with_no_args_throws_syntax_error() {
    run_test_actions([TestAction::assert_native_error(
        "JSON.parse();",
        JsNativeErrorKind::Syntax,
        "expected value at line 1 column 1",
    )]);
}

/// `JSON.parse` has one way with a reviver and another without. They must give the same.
#[test]
fn json_parse_gives_the_same_with_and_without_a_reviver() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            // Every property with its place and attributes, and -0 apart from 0.
            function show(value) {
                if (Object.is(value, -0)) return '-0';
                if (typeof value !== 'object' || value === null) return typeof value + ' ' + String(value);
                const kind = Array.isArray(value) ? 'array' : 'object';
                const same = Object.getPrototypeOf(value) === (kind === 'array' ? Array : Object).prototype;
                return kind + same + '{' + Reflect.ownKeys(value).map(key => {
                    const p = Object.getOwnPropertyDescriptor(value, key);
                    return key + p.writable + p.enumerable + p.configurable + ':' + show(p.value);
                }).join() + '}';
            }
            const texts = [
                '0', '-0', '-0.0', '7', '-7', '123456789', '-123456789', '1234567890', '2147483648',
                '-2147483648', '9007199254740993', '0.1', '1e3', '1E+3', '12.5e-3', '-1.5', '1e300',
                'true', 'false', 'null', ' \t\n\r[ 1 , 2 ] \t\n\r', '[]', '{}', '[ ]', '{ }', '[[],{},[[]]]',
                '[1.5,2,"x",null]', '""', '"a b"', '"caf\u00e9"', '"\u4e2d\u6587"', '["\u4e2d","plain"]',
                '"\\"\\\\\\/\\b\\f\\n\\r\\t"', '"\\u0041\\u00e9\\u4E2d\\ud83d\\ude00"', '"\u007f"',
                '{"a":1,"b":{"c":[true,false]},"d":""}', '{"b":1,"a":2}',
                '[{"a":1,"b":2},{"a":3,"b":4},{"b":5,"a":6},{"a":7}]',
                '{"a":1,"b":2,"a":3}', '{"a":1,"\\u0061":2}', '{"\\u0061":1,"a":2,"b":3}',
                '{"2":"two","a":0,"1":"one"}', '{"1":1,"1":2}', '{"01":1,"-1":2,"4294967295":3}', '{"":1}',
                '{"length":1,"constructor":2}', '{"\u4e2d":1,"a":2}',
                '{' + Array.from({ length: 100 }, (_, i) => `"k${i}":${i}`).join() + '}',
            ];
        "#}),
        TestAction::assert(indoc! {r#"
            texts.every(text => {
                const direct = show(JSON.parse(text));
                const revived = show(JSON.parse(text, (key, value) => value));
                if (direct !== revived) throw new Error(text + ' ' + direct + ' ' + revived);
                return true;
            })
        "#}),
    ]);
}

#[test]
fn json_parse_own_proto() {
    run_test_actions([
        TestAction::run(r#"const parsed = JSON.parse('{"__proto__":[],"a":1}')"#),
        TestAction::assert("Object.getPrototypeOf(parsed) === Object.prototype"),
        TestAction::assert("Object.keys(parsed).join() === '__proto__,a'"),
        TestAction::assert(
            r#"Object.keys(JSON.parse('{"__proto__":1,"__proto__":2}')).length === 1"#,
        ),
    ]);
}

#[test]
fn json_parse_values_of_the_direct_parser() {
    run_test_actions([
        TestAction::assert_eq("JSON.parse('1e999')", f64::INFINITY),
        TestAction::assert("Object.is(JSON.parse('-0'), -0)"),
        TestAction::assert("JSON.parse('-1234567890') === -1234567890"),
        // A lone surrogate is allowed, in the text and as an escape sequence.
        TestAction::assert(r"JSON.parse('\ud800'.padStart(2, '\x22') + '\x22') === '\ud800'"),
        TestAction::assert(r#"JSON.parse('"\\ud800"') === '\ud800'"#),
        // The same names in the same order give objects of one shape, that change one by one.
        TestAction::run(r#"const pair = JSON.parse('[{"a":1,"b":2},{"a":3,"b":4}]')"#),
        TestAction::run("pair[0].c = 5; delete pair[0].a; pair[0].b = 6"),
        TestAction::assert(r#"JSON.stringify(pair) === '[{"b":6,"c":5},{"a":3,"b":4}]'"#),
    ]);
}

#[test]
fn json_parse_refuses_what_is_not_json() {
    run_test_actions([TestAction::assert(indoc! {r#"
        [
            '', ' ', '01', '-', '-01', '+1', '.5', '1.', '1e', '1e+', '0x1', '1 2', '1,', 'nul', 'nulll', 'True',
            'undefined', 'NaN', 'Infinity', '-Infinity', '"', '"a', '"a\\"', '"\\x41"', '"\\u12"', '"\\u12g4"',
            '"\n"', '"a\\n\n"', '"\u0000"', "'a'", '[', ']', '[1', '[1,', '[1,]', '[,1]', '[1 2]', '[1}', '{', '}',
            '{"a"', '{"a":', '{"a":1', '{"a":1,', '{"a":1,}', '{"a" 1}', '{a:1}', '{a":1}', '{1:1}', '{"a":1]', '{,}',
            '{"a":1 "b":2}', '\u00a01', '\ufeff1', '1\u2028', '[1]]', '{}{}', '/**/1', '(1)', '\u0661', '\u0130',
        ].every(text => {
            try { JSON.parse(text); } catch (e) { if (e instanceof SyntaxError) return true; throw e; }
            throw new Error('accepted: ' + text);
        })
    "#})]);
}

#[test]
fn json_parse_deep_nesting() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            let deep = JSON.parse('[{"a":'.repeat(50000) + '1' + '}]'.repeat(50000));
            let depth = 0;
            while (typeof deep === 'object') { deep = deep[0].a; depth++; }
        "#}),
        TestAction::assert_eq("depth", 50_000),
    ]);
}

#[test]
fn json_stringify_cyclic_object_throws_type_error() {
    run_test_actions([TestAction::assert_native_error(
        "var a = {}; a.a = a; JSON.stringify(a);",
        JsNativeErrorKind::Type,
        "cyclic object value",
    )]);
}

#[test]
fn json_stringify_cyclic_array_throws_type_error() {
    run_test_actions([TestAction::assert_native_error(
        "var a = []; a[0] = a; JSON.stringify(a);",
        JsNativeErrorKind::Type,
        "cyclic object value",
    )]);
}

#[test]
fn json_stringify_cyclic_nested_object_throws_type_error() {
    run_test_actions([TestAction::assert_native_error(
        "var a = {}; var b = { a }; a.b = b; JSON.stringify(a);",
        JsNativeErrorKind::Type,
        "cyclic object value",
    )]);
}
