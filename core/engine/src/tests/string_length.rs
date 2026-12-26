//! No script makes a string that is longer than the limit: every way to one
//! throws a `RangeError`. The limit is set low here, for this thread.
//! `tests/string_length.rs` looks at the real one.

use crate::{Context, JsString, Source, string::TEST_MAX_LEN};

const LIMIT: usize = 1022;

/// Runs `script` with the low limit and returns what it gives, as text. `L` is
/// the limit and `h` half of it: `h + h` is the longest string there is.
fn run(script: &str) -> String {
    TEST_MAX_LEN.set(LIMIT);
    let mut context = Context::default();
    context
        .eval(Source::from_bytes(&format!(
            "const L = {LIMIT}; const h = 'x'.repeat(L / 2);"
        )))
        .expect("the setup runs");
    let result = match context.eval(Source::from_bytes(script.as_bytes())) {
        Ok(value) => value.display().to_string(),
        Err(error) => error.to_string(),
    };
    TEST_MAX_LEN.set(JsString::MAX_LEN);
    result
}

/// Runs `expression` and returns `"RangeError"` if it throws one that says
/// that the string is too long, and else what happened.
fn thrown(expression: &str) -> String {
    run(&format!(
        "try {{ const made = {expression}; `no error, length ${{made.length}}` }} \
         catch (e) {{ e instanceof RangeError && e.message === 'Invalid string length' \
         ? 'RangeError' : `${{e}}`.slice(0, 200) }}"
    ))
}

/// Every way to a longer string.
const TOO_LONG: &[&str] = &[
    // `+`, `+=` and templates.
    "h + h + 'x'",
    "(h + h) + 1",
    "1 + (h + h)",
    "(() => { let s = h + h; s += 'x'; return s; })()",
    "`${h}${h}x`",
    // `String`.
    "h.concat(h, 'x')",
    "'x'.repeat(L + 1)",
    "'xy'.repeat(L / 2 + 1)",
    "'é✓'.repeat(L / 2 + 1)",
    "'x'.padStart(L + 1)",
    "'x'.padEnd(L + 1, 'ab')",
    "'x'.padEnd(2 ** 53, 'ab')",
    "String.raw({ raw: [h, h, 'x'] })",
    "String.raw({ raw: ['', '', ''] }, h + h, 'x')",
    "(h + h).bold()",
    "'a'.anchor(h + h)",
    "'aa'.replace('a', h + h)",
    "h.replace('', \"$'$'$'\")",
    "'aaa'.replaceAll('a', h)",
    "(h + h).replaceAll('y', 'z') + 'x'",
    "'ß'.repeat(L / 2 + 1).toUpperCase()",
    "'ß'.repeat(L / 2 + 1).toLocaleUpperCase('de')",
    "'\\uFDFA'.repeat(L / 18 + 1).normalize('NFKC')",
    "String(Symbol(h + h))",
    "Symbol(h + h).toString()",
    // Arrays.
    "[h, h, 'x'].join('')",
    "['', '', '', ''].join(h)",
    "[h, h, 'x'].toString()",
    "[h, h, 'x'].toLocaleString()",
    "new Uint8Array(4).join(h)",
    "(Number.prototype.toLocaleString = () => h, new Uint8Array(3).toLocaleString())",
    // Regular expressions.
    "'aaa'.replace(/a/g, h)",
    "h.replace(/^/, \"$'$'$'\")",
    "RegExp.prototype.toString.call({ source: h + h, flags: '' })",
    "RegExp.prototype[Symbol.split].call({ flags: h + h }, 'a')",
    "RegExp.escape(' '.repeat(L / 4 + 1))",
    // JSON.
    "JSON.stringify(h + h)",
    "JSON.stringify([h, h])",
    "JSON.stringify([h, h], null, 1)",
    "JSON.stringify({ a: h, b: h })",
    "JSON.stringify({ a: h, b: h }, null, 1)",
    "JSON.stringify('\\u0001'.repeat(L / 6 + 1))",
    // URIs and `escape`.
    "encodeURIComponent('\\uFFFF'.repeat(L / 9 + 1))",
    "encodeURI('\\uFFFF'.repeat(L / 9 + 1))",
    "escape('\\uFFFF'.repeat(L / 6 + 1))",
    // Names and descriptions.
    "Error.prototype.toString.call({ name: h + h, message: 'x' })",
    "Object.prototype.toString.call({ [Symbol.toStringTag]: h + h })",
    "(Object.defineProperty(Math.max, 'name', { value: h + h }), Math.max.toString())",
    "(function f() {}, Object.defineProperty(function () {}, 'name', { value: h + h }).bind())",
    "({ [Symbol(h + h)]() {} })",
    "new Function(h + h)",
    // Made from code units, and the text of a pattern.
    "String.fromCharCode(...Array(L + 1).fill(97))",
    "String.fromCodePoint(...Array(L + 1).fill(97))",
    "new RegExp('/'.repeat(L / 2 + 1)).source",
    // `BigInt`.
    "(1n << BigInt(L + 1)).toString(2)",
];

#[test]
fn every_way_to_a_longer_string_throws() {
    let wrong: Vec<String> = TOO_LONG
        .iter()
        .filter_map(|expression| {
            let got = thrown(expression);
            (got != "\"RangeError\"").then(|| format!("{expression}: {got}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Errors whose message has the script's text in it stay what they are, and
/// the message is cut.
#[test]
fn a_message_is_no_way_round() {
    for (script, name) in [
        ("BigInt(h + h)", "SyntaxError"),
        ("BigInt('\\uD800'.repeat(L))", "SyntaxError"),
        (
            "Object.defineProperty(Object.freeze({}), h + h, { value: 1 })",
            "TypeError",
        ),
        (
            "(() => { 'use strict'; Object.freeze({})[h + h] = 1; })()",
            "TypeError",
        ),
        ("Function.prototype.toString.call(h + h)", "TypeError"),
        ("Function.prototype.bind.call(h + h)", "TypeError"),
    ] {
        let got = run(&format!(
            "try {{ {script}; 'no error' }} \
             catch (e) {{ `${{e.name}} ${{e.message.length <= L}}` }}"
        ));
        assert_eq!(got, format!("\"{name} true\""), "{script}");
    }
}

#[test]
fn the_text_of_a_uint8_array() {
    // The limit is 1022: 511 bytes are 1022 digits, 766 bytes are 1022 characters of base64
    // without padding and 1024 with it, and 765 bytes are 1020.
    for (script, length) in [
        ("new Uint8Array(511).toHex()", 1022),
        ("new Uint8Array(765).toBase64()", 1020),
        ("new Uint8Array(766).toBase64({ omitPadding: true })", 1022),
    ] {
        assert_eq!(run(&format!("{script}.length")), length.to_string());
    }
    for script in [
        "new Uint8Array(512).toHex()",
        "new Uint8Array(766).toBase64()",
        "new Uint8Array(767).toBase64({ omitPadding: true })",
    ] {
        assert_eq!(thrown(script), "\"RangeError\"", "{script}");
    }
}

#[test]
fn a_message_is_cut_between_characters() {
    TEST_MAX_LEN.set(3);
    let cut = ["abc", "abcd", "ab\u{1F600}", "a\u{1F600}b", "\u{e9}\u{e9}"].map(crate::string::cut);
    TEST_MAX_LEN.set(JsString::MAX_LEN);
    assert_eq!(cut, ["abc", "abc", "ab", "a\u{1F600}", "\u{e9}\u{e9}"]);
}

#[cfg(feature = "intl_bundled")]
#[test]
fn intl_list_format_is_no_way_round() {
    for expression in [
        "new Intl.ListFormat('en').format([h, h, 'x'])",
        // The elements fit; with what stands between them they do not.
        "new Intl.ListFormat('en').format([h, h])",
        "new Intl.ListFormat('en').formatToParts([h, h, 'x'])",
        "new Intl.ListFormat('en').format(['\\uD800'.repeat(L / 6 + 1)])",
        "new Intl.ListFormat('en').formatToParts(['\\uD800'.repeat(L / 6 + 1)])",
    ] {
        assert_eq!(thrown(expression), "\"RangeError\"", "{expression}");
    }
}

/// What fits, up to the longest string.
#[test]
fn a_string_up_to_the_limit_works() {
    for expression in [
        "(h + h).length",
        "'x'.repeat(L).length",
        "'x'.padStart(L).length",
        "String.fromCharCode(...Array(L).fill(97)).length",
        "String.fromCodePoint(...Array(L).fill(97)).length",
        "new RegExp('/'.repeat(L / 2)).source.length",
    ] {
        assert_eq!(run(expression), LIMIT.to_string(), "{expression}");
    }
}

/// `JSON.stringify` counts what all the objects and arrays that are open hold,
/// so it stops before it reads on.
#[test]
fn json_stops_at_the_sum_of_what_is_open() {
    assert_eq!(
        run("let reached = false; \
             const last = { toJSON() { reached = true; } }; \
             try { JSON.stringify([h, [h, last]]); 'no error' } \
             catch (e) { `${e.name} ${reached}` }"),
        "\"RangeError false\""
    );
}
