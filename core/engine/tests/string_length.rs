//! The real limit, `JsString::MAX_LEN`, for a handful of the ways to a string.
//! All of them, with a low limit, are in `src/tests/string_length.rs`.
//!
//! These make strings of up to 1 `GiB`, in one test function, so that only one
//! of them holds memory at a time.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, JsString, Source};

#[test]
fn the_limit_is_where_it_says() {
    let mut context = Context::default();
    let mut run = |script: &str| {
        context
            .eval(Source::from_bytes(script.as_bytes()))
            .map_or_else(|e| e.to_string(), |v| v.display().to_string())
    };
    run("var h = 'x'.repeat(2 ** 29 - 1);");
    for expression in [
        "(h + h).length",
        "'x'.repeat(2 ** 30 - 2).length",
        "'x'.padEnd(2 ** 30 - 2, 'ab').length",
        "[h, h].join('').length",
        "JSON.stringify(h.concat(h.slice(2))).length",
    ] {
        assert_eq!(
            run(expression),
            JsString::MAX_LEN.to_string(),
            "{expression}"
        );
    }
    for expression in [
        "h + h + 'x'",
        "'x'.repeat(2 ** 30 - 1)",
        "'x'.padEnd(2 ** 30 - 1, 'ab')",
        "[h, h, 'x'].join('')",
        "JSON.stringify(h + h)",
    ] {
        assert_eq!(
            run(&format!(
                "try {{ {expression}; 'no error' }} catch (e) {{ `${{e.name}}: ${{e.message}}` }}"
            )),
            "\"RangeError: Invalid string length\"",
            "{expression}"
        );
    }
}
