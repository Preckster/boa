//! No script makes a string that is longer than `JsString::MAX_LEN`: every way
//! to one throws a `RangeError`.
//!
//! The tests make strings of up to 2 GiB. They run one after another, in one
//! test function, so that only one of them holds memory at a time.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, JsString, Source};

/// `h` is half of the longest string: `h + h` is the longest there is.
const SETUP: &str = "const h = 'x'.repeat(2 ** 29 - 1);";

/// Runs `script` after `SETUP` and returns what it gives, as text.
fn run(script: &str) -> String {
    let mut context = Context::default();
    context
        .eval(Source::from_bytes(SETUP))
        .expect("the setup runs");
    match context.eval(Source::from_bytes(script.as_bytes())) {
        Ok(value) => value.display().to_string(),
        Err(error) => error.to_string(),
    }
}

/// Runs `expression` and returns `"RangeError"` if it throws one that says
/// that the string is too long, and else what happened.
fn thrown(expression: &str) -> String {
    // Only the length of a string that was made is shown, not the text.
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
    "'x'.repeat(2 ** 30 - 1)",
    "'xy'.repeat(2 ** 29)",
    "'é✓'.repeat(2 ** 29)",
    "'x'.padStart(2 ** 30 - 1)",
    "'x'.padEnd(2 ** 30 - 1, 'ab')",
    "'x'.padEnd(2 ** 53, 'ab')",
    "String.raw({ raw: [h, h, 'x'] })",
    "String.raw({ raw: ['', '', ''] }, h + h, 'x')",
    "(h + h).bold()",
    "'a'.anchor(h + h)",
    "'aa'.replace('a', h + h)",
    "h.replace('', \"$'$'$'\")",
    "'aaa'.replaceAll('a', h)",
    "(h + h).replaceAll('y', 'z') + 'x'",
    "'ß'.repeat(2 ** 29).toUpperCase()",
    "'ß'.repeat(2 ** 29).toLocaleUpperCase('de')",
    "'\\uFDFA'.repeat(2 ** 26).normalize('NFKC')",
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
    "RegExp.escape(' '.repeat(2 ** 29))",
    // JSON.
    "JSON.stringify(h + h)",
    "JSON.stringify([h, h])",
    "JSON.stringify([h, h], null, 1)",
    "JSON.stringify({ a: h, b: h })",
    "JSON.stringify({ a: h, b: h }, null, 1)",
    "JSON.stringify('\\u0001'.repeat(2 ** 28))",
    // URIs and `escape`.
    "encodeURIComponent('\\uFFFF'.repeat(2 ** 27))",
    "encodeURI('\\uFFFF'.repeat(2 ** 27))",
    "escape('\\uFFFF'.repeat(2 ** 28))",
    // Names and descriptions.
    "Error.prototype.toString.call({ name: h + h, message: 'x' })",
    "Object.prototype.toString.call({ [Symbol.toStringTag]: h + h })",
    "(Object.defineProperty(Math.max, 'name', { value: h + h }), Math.max.toString())",
    "(function f() {}, Object.defineProperty(function () {}, 'name', { value: h + h }).bind())",
    "({ [Symbol(h + h)]() {} })",
    "new Function(h + h)",
    // `BigInt`.
    "(1n << 1073741824n).toString(2)",
];

/// What fits, up to the longest string.
const FITS: &[&str] = &[
    "(h + h).length",
    "`${h}${h}`.length",
    "h.concat(h).length",
    "'x'.repeat(2 ** 30 - 2).length",
    "'x'.padStart(2 ** 30 - 2).length",
    "'x'.padEnd(2 ** 30 - 2, 'ab').length",
    "[h, h].join('').length",
    "h.replace('', h).length",
    "String.raw({ raw: [h, h] }).length",
    "JSON.stringify(h.concat(h.slice(2))).length",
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

#[test]
fn intl_list_format_is_no_way_round() {
    if run("typeof Intl.ListFormat") != "\"function\"" {
        return;
    }
    assert_eq!(
        thrown("new Intl.ListFormat('en').format([h, h, 'x'])"),
        "\"RangeError\""
    );
}

#[test]
fn a_string_up_to_the_limit_works() {
    for expression in FITS {
        assert_eq!(
            run(expression),
            JsString::MAX_LEN.to_string(),
            "{expression}"
        );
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
