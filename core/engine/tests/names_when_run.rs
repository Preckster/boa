//! Whether a script may declare its global names is decided when it starts to run, by the scripts that
//! have run before it, and not when it is parsed (the topic `names-when-run`).

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, JsResult, JsValue, Script, Source, js_string};
use std::fmt::Write as _;

fn parse(text: &str, context: &mut Context) -> Script {
    Script::parse(Source::from_bytes(text), None, context).expect(text)
}

/// The value as a string, or the name of the error.
fn show(result: JsResult<JsValue>, context: &mut Context) -> String {
    match result {
        Ok(value) => value.display().to_string(),
        Err(error) => {
            let error = error.into_opaque(context).expect("an error of the script");
            let name = error
                .as_object()
                .expect("an error object")
                .get(js_string!("name"), context)
                .expect("a name");
            name.display().to_string().trim_matches('"').to_string()
        }
    }
}

fn run(text: &str, context: &mut Context) -> String {
    let result = context.eval(Source::from_bytes(text));
    show(result, context)
}

/// Every wrong row is listed, not only the first.
fn check(rows: impl IntoIterator<Item = (String, String, &'static str)>) {
    let mut wrong = String::new();
    for (what, found, expected) in rows {
        if found != expected {
            writeln!(wrong, "{what}\n    gives {found}, not {expected}").unwrap();
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// A declaration of `a`, and what `a = 7; a === 7` gives after it.
const DECLARATIONS: [(&str, &str); 5] = [
    ("let a = 1", "true"),
    ("const a = 1", "TypeError"),
    ("class a {}", "true"),
    ("var a = 1", "true"),
    ("function a() {}", "true"),
];

#[test]
fn a_script_that_was_only_parsed_declares_nothing() {
    let mut rows = Vec::new();
    for late in [false, true] {
        for (parsed, _) in DECLARATIONS {
            for (declaration, written) in DECLARATIONS {
                let context = &mut Context::default();
                context.set_late_functions(late);
                let what = format!("{parsed} | {declaration} | late: {late}");
                let write = "a = 7; return a === 7";

                run(
                    &format!("globalThis.before = () => {{ {write} }}; 0"),
                    context,
                );
                let waiting = parse(parsed, context);
                // It is compiled while the binding is that of the script that waits.
                run(
                    &format!("globalThis.between = () => {{ {write} }}; 0"),
                    context,
                );
                rows.push((
                    format!("{what} | the script"),
                    run(&format!("{declaration}; typeof a !== 'undefined'"), context),
                    "true",
                ));
                for writer in [
                    "before()",
                    "between()",
                    "(() => { a = 7; return a === 7 })()",
                ] {
                    rows.push((format!("{what} | {writer}"), run(writer, context), written));
                }

                // Two scripts may both declare `a` only if neither does it as `let`, `const` or `class`.
                let both = [parsed, declaration]
                    .iter()
                    .all(|text| text.starts_with("var") || text.starts_with("function"));
                let result = waiting.evaluate(context).map(|_| JsValue::from(true));
                rows.push((
                    format!("{what} | the one that waited"),
                    show(result, context),
                    if both { "true" } else { "SyntaxError" },
                ));
            }
        }
    }
    check(rows);
}

#[test]
fn a_script_that_was_refused_declares_nothing() {
    let mut rows = Vec::new();
    for refused in [
        "let a = 1; let taken = 2",
        "let a = 1; let undefined",
        "let a = 1; var declared",
        "let a = 1; function declared() {}",
        "var a = 1; let declared",
        "function a() {} let declared",
        "{ function a() {} } let declared",
        "{ function a() {} } let taken",
    ] {
        let context = &mut Context::default();
        run("var taken = 1; let declared = 1", context);
        rows.push((refused.into(), run(refused, context), "SyntaxError"));
        rows.push((
            format!("{refused} | typeof"),
            run("typeof a + ('a' in globalThis)", context),
            r#""undefinedfalse""#,
        ));
        rows.push((
            format!("{refused} | let"),
            run("let a = 3; a", context),
            "3",
        ));
    }
    check(rows);
}

#[test]
fn a_name_of_a_script_that_has_run_is_taken() {
    let mut rows = Vec::new();
    for first in ["let a = 1", "const a = 1", "class a {}"] {
        for second in [
            "let a",
            "const a = 2",
            "class a {}",
            "var a",
            "function a() {}",
            "{ var a }",
            "for (var a of []);",
            "let [b, { a }] = []",
            "(0, eval)('var a')",
            "eval('function a() {}')",
        ] {
            let context = &mut Context::default();
            // It is no error of the parser: the script is refused when it runs.
            let parsed_before = (!second.contains("eval")).then(|| parse(second, context));
            run(first, context);
            rows.push((
                format!("{first} | {second}"),
                run(second, context),
                "SyntaxError",
            ));
            if let Some(script) = parsed_before {
                let error = script
                    .evaluate(context)
                    .expect_err(second)
                    .try_native(context)
                    .expect("an error of the engine");
                rows.push((
                    format!("{first} | {second} | the message"),
                    error.message().to_string(),
                    "redeclaration of a",
                ));
            }
        }
    }
    check(rows);
}

/// Its names stay declared, also those after the error, which never get a value.
#[test]
fn a_script_that_threw_half_way_keeps_its_names() {
    let mut rows = Vec::new();
    for throwing in [
        "let a = 1; null.x; let b = 2",
        "const a = 1; null.x; const b = 2",
        "let a = 1; null.x; class b {}",
    ] {
        for (text, expected) in [
            ("a", "1"),
            ("typeof b", "ReferenceError"),
            ("b = 1", "ReferenceError"),
            ("let a", "SyntaxError"),
            ("var a", "SyntaxError"),
            ("let b", "SyntaxError"),
            ("function b() {}", "SyntaxError"),
            ("(0, eval)('var b')", "SyntaxError"),
        ] {
            let context = &mut Context::default();
            rows.push((throwing.into(), run(throwing, context), "TypeError"));
            rows.push((format!("{throwing} | {text}"), run(text, context), expected));
        }
    }
    check(rows);
}

/// A loop reads a `const` once. It may not do so for one that another script has not declared.
#[test]
fn a_loop_does_not_rely_on_a_const_that_is_not_declared() {
    let mut rows = Vec::new();
    for late in [false, true] {
        // The first is only parsed, the second is compiled too, and refused when it starts to run.
        for other in ["const a = 9", "const a = 9; let undefined"] {
            let make = || {
                let mut context = Context::default();
                context.set_late_functions(late);
                let script = parse(other, &mut context);
                if other.contains("undefined") {
                    script.evaluate(&mut context).expect_err(other);
                }
                context
            };
            let what = format!("{other} | late: {late}");

            let context = &mut make();
            run(
                "globalThis.steps = () => { let n = 0; while (a > n) { n++; if (n === 2) a = 0 } return n }; 0",
                context,
            );
            rows.push((
                format!("{what} | let"),
                run("let a = 5; steps()", context),
                "2",
            ));

            // The global object has the name, and no script ever declares it.
            rows.push((
                format!("{what} | a property"),
                run(
                    "globalThis.a = 5; let n = 0; while (a > n) { n++; if (n === 2) globalThis.a = 0 } n",
                    &mut make(),
                ),
                "2",
            ));
        }
    }
    check(rows);
}

/// The text of a global `eval` may declare what no script has declared yet.
#[test]
fn a_global_eval_does_not_see_a_name_that_was_only_parsed() {
    let context = &mut Context::default();
    let waiting = parse("let a = 1, b = 2", context);
    assert_eq!(run("(0, eval)('var a = 5'); a", context), "5");
    assert_eq!(
        run("eval('function b() {}'); typeof b", context),
        r#""function""#
    );
    // Such a `var` can be deleted, so a script may declare its name.
    waiting.evaluate(context).expect("the declaration");
    assert_eq!(run("a + b", context), "3");
}

#[cfg(feature = "annex-b")]
#[test]
fn a_function_in_a_block_is_a_var_unless_a_script_that_has_run_has_the_name() {
    let block = "{ function a() {} } typeof a + ('a' in globalThis)";
    let context = &mut Context::default();
    let waiting = parse("let a = 1", context);
    assert_eq!(run(block, context), r#""functiontrue""#);
    let result = waiting.evaluate(context);
    assert_eq!(show(result, context), "SyntaxError");

    let context = &mut Context::default();
    run("let a = 1", context);
    assert_eq!(run(block, context), r#""numberfalse""#);

    // To compile a script is not to run it.
    let context = &mut Context::default();
    parse(block, context).codeblock(context).expect("compiled");
    assert_eq!(run("'a' in globalThis", context), "false");
}

/// Each run of a script declares its names anew.
#[test]
fn a_script_runs_a_second_time_only_without_lexical_names() {
    let context = &mut Context::default();
    for (text, expected) in [
        ("var a = 1; a", "1"),
        ("{ let b = 2; b }", "2"),
        ("let c = 3; c", "SyntaxError"),
    ] {
        let script = parse(text, context);
        script.evaluate(context).expect(text);
        let again = script.evaluate(context);
        assert_eq!(show(again, context), expected, "{text}");
    }
}
