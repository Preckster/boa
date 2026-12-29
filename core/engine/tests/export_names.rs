//! The lists of an `export`, and `null`, `true` and `false` as names in modules (issue 2294 of the
//! browser).

#![allow(unused_crate_dependencies)]

use boa_engine::builtins::promise::PromiseState;
use boa_engine::{Context, JsValue, Module, Source, js_string};

/// Names of an export. None of them can be a variable of a module.
const WORDS: &[&str] = &["null", "true", "false", "if", "default", "await", "let"];

fn is_taken(text: &str) -> bool {
    Module::parse(Source::from_bytes(text), None, &mut Context::default()).is_ok()
}

/// Runs `texts`, of which each imports only from the one after it, and gives the global `r`. With
/// `late`, functions are parsed when they are first called.
fn run(texts: &[&str], late: bool) -> Result<JsValue, String> {
    let context = &mut Context::default();
    context.set_late_functions(late);
    let mut modules = Vec::new();
    for text in texts {
        modules.push(
            Module::parse(Source::from_bytes(text), None, context)
                .map_err(|error| format!("{text}: {error}"))?,
        );
    }
    for pair in modules.windows(2) {
        for request in pair[0].requested_modules() {
            pair[0].set_imported_module(request, &pair[1]);
        }
    }
    modules[0]
        .link(context)
        .map_err(|error| error.to_string())?;
    let promise = modules[0]
        .evaluate(context)
        .map_err(|error| error.to_string())?;
    context.run_jobs().map_err(|error| error.to_string())?;
    if let PromiseState::Rejected(reason) = promise.state() {
        return Err(reason.display().to_string());
    }
    context
        .global_object()
        .get(js_string!("r"), context)
        .map_err(|error| error.to_string())
}

#[track_caller]
fn check_gives_seven(texts: &[&str]) {
    for late in [false, true] {
        assert_eq!(
            run(texts, late),
            Ok(JsValue::from(7)),
            "{texts:?} (late: {late})"
        );
    }
}

#[test]
fn a_reserved_word_is_a_name_between_modules() {
    for word in WORDS {
        let last = &format!("const x = 7; export {{ x as {word} }};");
        let import = &format!("import {{ {word} as a }} from 'm'; globalThis.r = (() => a)();");
        check_gives_seven(&[import, last]);
        // Through a module between the two.
        for between in [
            format!("export {{ {word} }} from 'm'"),
            format!("export {{ {word}, }} from 'm'"),
            format!("export {{ {word} as {word} }} from 'm'"),
        ] {
            check_gives_seven(&[import, &between, last]);
        }
        check_gives_seven(&[
            "import { b } from 'm'; globalThis.r = (() => b)();",
            &format!("export {{ {word} as b }} from 'm'"),
            last,
        ]);
        check_gives_seven(&[
            &format!("import {{ {word} as a }} from 'm'; globalThis.r = (() => a.x)();"),
            &format!("export * as {word} from 'm'"),
            "export const x = 7;",
        ]);
        check_gives_seven(&[
            &format!("import * as a from 'm'; globalThis.r = (() => a.{word})();"),
            last,
        ]);
    }
}

#[test]
fn a_word_with_an_escape_is_the_same_name() {
    check_gives_seven(&[
        "import { n\\u0075ll as a } from 'm'; globalThis.r = a;",
        "export { tru\\u0065 as null } from 'm'",
        "const x = 7; export { x as true };",
    ]);
}

#[test]
fn a_reserved_word_is_no_variable() {
    for word in WORDS {
        for text in [
            format!("export {{ {word} }}"),
            format!("export {{ {word} as a }}"),
            format!("import {{ {word} }} from 'm'"),
            format!("import {{ a as {word} }} from 'm'"),
            format!("import {word} from 'm'"),
            format!("import * as {word} from 'm'"),
        ] {
            assert!(!is_taken(&text), "{text}");
        }
    }
}

#[test]
fn a_reserved_word_is_the_key_of_an_attribute() {
    for word in ["null", "true", "false", "if", "type"] {
        for text in [
            format!("import 'm' with {{ {word}: 'a' }}"),
            format!("import a from 'm' with {{ b: 'c', {word}: 'a' }}"),
            format!("export * from 'm' with {{ {word}: 'a', }}"),
            format!("export {{ a }} from 'm' with {{ {word}: 'a' }}"),
        ] {
            assert!(is_taken(&text), "{text}");
        }
        for text in [
            format!("import 'm' with {{ {word} }}"),
            format!("import 'm' with {{ {word}: {word} }}"),
            format!("import 'm' with {{ {word}: 'a', '{word}': 'b' }}"),
        ] {
            assert!(!is_taken(&text), "{text}");
        }
    }
}

#[test]
fn one_comma_stands_between_two_exports() {
    for (list, right) in [
        ("", true),
        ("a", true),
        ("a,", true),
        ("a, b", true),
        ("a, b,", true),
        ("a as c, b as if,", true),
        ("a as 'c', b as null", true),
        ("a as as, b as from", true),
        ("a b", false),
        ("a\nb", false),
        ("a as c b", false),
        ("a as c b as d", false),
        ("a as 'c' b", false),
        ("a \\u0061s c", false),
        ("a, as c", false),
        ("a as", false),
        (",", false),
        (", a", false),
        ("a,, b", false),
        ("a,,", false),
        ("a, b,,", false),
        ("a; b", false),
    ] {
        for text in [
            format!("var a, b; export {{ {list} }}"),
            format!("export {{ {list} }} from 'm'"),
        ] {
            assert_eq!(is_taken(&text), right, "{text}");
        }
    }
    assert!(!is_taken("var a, b; export { a, b"));
    assert!(!is_taken("var a, b; export { a,"));
}

#[test]
fn a_word_of_the_grammar_has_no_escape() {
    for text in [
        "export * as a from 'm'",
        "export * as \\u0061s from 'm'",
        "import 'm' with {}",
        "export * as 'a b' from 'm'",
        "export * as '\\uD83D\\uDE00' from 'm'",
    ] {
        assert!(is_taken(text), "{text}");
    }
    for text in [
        "export * \\u0061s a from 'm'",
        "export * as a fro\\u006d 'm'",
        "import 'm' w\\u0069th {}",
        // A name between modules is well-formed Unicode.
        "export * as '\\uD83D' from 'm'",
        "export { a as '\\uD83D' } from 'm'",
        "export { '\\uD83D' as a } from 'm'",
        "import { '\\uD83D' as a } from 'm'",
    ] {
        assert!(!is_taken(text), "{text}");
    }
}
