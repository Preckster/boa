//! A function sees the global `let`, `const` and `class` names of every script that has run by the time
//! of the call, also of scripts that were parsed after its own (the topic `late-global-names`).

#![allow(unused_crate_dependencies)]

use boa_engine::realm::Realm;
use boa_engine::{Context, JsResult, JsValue, Script, Source, js_string, property::Attribute};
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
fn check(rows: impl IntoIterator<Item = (String, String, String)>) {
    let mut wrong = String::new();
    for (what, found, expected) in rows {
        if found != expected {
            writeln!(wrong, "{what}\n    gives {found}, not {expected}").unwrap();
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// The body of `g`, then what it gives before `y` is declared, while `y` has no value yet, and with
/// `let y = 5`, `const y = 5` and `class y {}`.
const USES: &[(&str, [&str; 5])] = &[
    (
        "return typeof y",
        [
            r#""undefined""#,
            "ReferenceError",
            r#""number""#,
            r#""number""#,
            r#""function""#,
        ],
    ),
    (
        "return y === 5",
        ["ReferenceError", "ReferenceError", "true", "true", "false"],
    ),
    (
        "return (() => () => y === 5)()()",
        ["ReferenceError", "ReferenceError", "true", "true", "false"],
    ),
    (
        "return [...(function* () { yield y === 5 })()][0]",
        ["ReferenceError", "ReferenceError", "true", "true", "false"],
    ),
    (
        "return eval('y === 5')",
        ["ReferenceError", "ReferenceError", "true", "true", "false"],
    ),
    (
        "return (0, eval)('y === 5')",
        ["ReferenceError", "ReferenceError", "true", "true", "false"],
    ),
    (
        "return new Function('return y === 5')()",
        ["ReferenceError", "ReferenceError", "true", "true", "false"],
    ),
    (
        "return new Function('return typeof y')()",
        [
            r#""undefined""#,
            "ReferenceError",
            r#""number""#,
            r#""number""#,
            r#""function""#,
        ],
    ),
    (
        "with ({}) { return y === 5 }",
        ["ReferenceError", "ReferenceError", "true", "true", "false"],
    ),
    (
        "with ({ y: 5 }) { return y === 5 }",
        ["true", "true", "true", "true", "true"],
    ),
    (
        "'use strict'; y = 3; return y",
        ["ReferenceError", "ReferenceError", "3", "TypeError", "3"],
    ),
    (
        "'use strict'; new Function('\"use strict\"; y = 3')(); return y",
        ["ReferenceError", "ReferenceError", "3", "TypeError", "3"],
    ),
    (
        "y++; return y === 6",
        [
            "ReferenceError",
            "ReferenceError",
            "true",
            "TypeError",
            "false",
        ],
    ),
    (
        "y += 1; return y === 6",
        [
            "ReferenceError",
            "ReferenceError",
            "true",
            "TypeError",
            "false",
        ],
    ),
    (
        "y ??= 1; return y === 5",
        ["ReferenceError", "ReferenceError", "true", "true", "false"],
    ),
    (
        "y &&= 1; return y",
        ["ReferenceError", "ReferenceError", "1", "TypeError", "1"],
    ),
    (
        "new Function('y++')(); return y === 6",
        [
            "ReferenceError",
            "ReferenceError",
            "true",
            "TypeError",
            "false",
        ],
    ),
];

/// Writes that make a property of the global object when there is no such name. They are apart because
/// that property stays.
const SLOPPY_WRITES: &[&str] = &[
    "y = 3",
    "[y] = [3]",
    "({ y } = { y: 3 })",
    "for (y of [3]);",
    "for (y in { 3: 0 });",
    "new Function('y = 3')()",
    "new Function('for (y of [3]);')()",
    "eval('y = 3')",
    "with ({}) { y = 3 }",
];

const DECLARATIONS: [&str; 3] = ["let y = 5", "const y = 5", "class y {}"];

/// How the scripts are parsed and run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Order {
    /// The script of `g` is done before the other is parsed.
    After,
    /// Both are parsed, then both run.
    ParsedTogether,
    /// The other script is parsed first, so that `y` is found when `g` is compiled, and runs last.
    ParsedBefore,
}

const ORDERS: [Order; 3] = [Order::After, Order::ParsedTogether, Order::ParsedBefore];

/// Runs the script that makes `g`, and gives the script that declares `y`, which has not run.
fn make_g(body: &str, other: &str, order: Order, context: &mut Context) -> Script {
    let first = format!("globalThis.g = function () {{ {body} }}; 0");
    if order == Order::After {
        context.eval(Source::from_bytes(&first)).expect(&first);
        return parse(other, context);
    }
    let (first, other) = if order == Order::ParsedTogether {
        let first = parse(&first, context);
        (first, parse(other, context))
    } else {
        let other = parse(other, context);
        (parse(&first, context), other)
    };
    first.evaluate(context).expect("g is made");
    other
}

#[test]
fn a_function_sees_the_names_of_a_script_after_its_own() {
    let mut rows = Vec::new();
    for (body, expected) in USES {
        for (kind, declaration) in DECLARATIONS.iter().enumerate() {
            for order in ORDERS {
                // Whether it was called before the name was there makes no difference.
                for called_before in [false, true] {
                    let context = &mut Context::default();
                    let other = format!(
                        "let during; try {{ during = g() }} catch (e) {{ during = e.name }} {declaration}; during"
                    );
                    let other = make_g(body, &other, order, context);
                    let what = format!("{body} | {declaration} | {order:?} {called_before}");

                    if called_before {
                        rows.push((
                            format!("{what} | before"),
                            run("g()", context),
                            expected[0].to_string(),
                        ));
                    }
                    let during = other.evaluate(context);
                    rows.push((
                        format!("{what} | while it runs"),
                        show(during, context).trim_matches('"').to_string(),
                        expected[1].to_string(),
                    ));
                    rows.push((
                        format!("{what} | after"),
                        run("g()", context),
                        expected[2 + kind].to_string(),
                    ));
                }
            }
        }
    }
    check(rows);
}

#[test]
fn a_write_to_a_name_that_is_not_declared_goes_to_the_global_object() {
    let mut rows = Vec::new();
    for body in SLOPPY_WRITES {
        for (declaration, after) in
            DECLARATIONS
                .iter()
                .zip([r#""written 3""#, "TypeError", r#""written 3""#])
        {
            for order in ORDERS {
                let context = &mut Context::default();
                let other = make_g(body, declaration, order, context);
                let what = format!("{body} | {declaration} | {order:?}");

                rows.push((
                    format!("{what} | before"),
                    run("g(); 'made ' + globalThis.y + delete globalThis.y", context),
                    r#""made 3true""#.to_string(),
                ));
                other.evaluate(context).expect("the declaration");
                rows.push((
                    format!("{what} | after"),
                    run("g(); 'written ' + y", context),
                    after.to_string(),
                ));
                rows.push((
                    format!("{what} | the global object"),
                    run("'y' in globalThis", context),
                    "false".to_string(),
                ));
            }
        }
    }
    check(rows);
}

/// `delete` of a name removes a property, and never a declaration.
#[test]
fn delete_of_a_name() {
    let mut rows = Vec::new();
    for order in ORDERS {
        let context = &mut Context::default();
        let other = make_g("return delete y", "let y = 5", order, context);
        for (text, expected) in [
            ("g()", "true"),
            ("globalThis.y = 1; g() && !('y' in globalThis)", "true"),
        ] {
            rows.push((
                format!("{order:?} {text}"),
                run(text, context),
                expected.into(),
            ));
        }
        other.evaluate(context).expect("the declaration");
        rows.push((
            format!("{order:?} after"),
            run("globalThis.y = 1; [g(), y, globalThis.y].join()", context),
            r#""false,5,1""#.into(),
        ));
    }
    check(rows);
}

/// A declaration hides a property of the global object with the same name, also where a function has
/// already read the property.
#[test]
fn a_declaration_hides_a_property_of_the_global_object() {
    let mut rows = Vec::new();
    for order in ORDERS {
        let context = &mut Context::default();
        let other = make_g("return y", "let y = 5", order, context);
        rows.push((
            format!("{order:?} before"),
            run("globalThis.y = 1; g() + g() + g()", context),
            "3".into(),
        ));
        other.evaluate(context).expect("the declaration");
        rows.push((
            format!("{order:?} after"),
            run("[g(), g(), globalThis.y].join()", context),
            r#""5,5,1""#.into(),
        ));
    }
    check(rows);
}

/// Each script that declares something makes the kept answers invalid, also the answer "not there".
#[test]
fn names_are_found_as_scripts_declare_them_one_after_the_other() {
    let context = &mut Context::default();
    run(
        "globalThis.g = () => [typeof a, typeof b, typeof c, typeof d].join(); 0",
        context,
    );
    // They are parsed in one order and run in another.
    let scripts =
        ["let a = 1", "const b = ''", "class c {}", "let d = 1n"].map(|text| parse(text, context));
    let mut rows = Vec::new();
    for (script, expected) in [
        (3, "undefined,undefined,undefined,bigint"),
        (1, "undefined,string,undefined,bigint"),
        (0, "number,string,undefined,bigint"),
        (2, "number,string,function,bigint"),
    ] {
        scripts[script].evaluate(context).expect("a declaration");
        for _ in 0..2 {
            rows.push((
                format!("after script {script}"),
                run("g()", context),
                format!("\"{expected}\""),
            ));
        }
    }
    check(rows);
}

/// The names of a script that throws are declared; those after the error never get a value.
#[test]
fn a_script_that_throws_has_declared_its_names() {
    let context = &mut Context::default();
    run(
        "globalThis.g = () => a; globalThis.h = () => typeof b; 0",
        context,
    );
    assert_eq!(run("let a = 1; null.x; let b = 2", context), "TypeError");
    assert_eq!(run("g()", context), "1");
    assert_eq!(run("h()", context), "ReferenceError");
}

/// A script that may not declare one of its names declares none.
#[test]
fn a_script_that_may_not_run_declares_nothing() {
    let context = &mut Context::default();
    run(
        "var taken = 1; globalThis.g = () => typeof free + typeof taken; 0",
        context,
    );
    assert_eq!(run("let free = 1; let taken = 2", context), "SyntaxError");
    assert_eq!(run("g()", context), r#""undefinednumber""#);
    assert_eq!(
        run("new Function('return typeof free')()", context),
        r#""undefined""#
    );

    // A function that cannot be declared fails later than the names are checked.
    run(
        "Object.defineProperty(globalThis, 'fixed', { value: 1 }); 0",
        context,
    );
    assert_eq!(
        run("let other = 1; function fixed() {}", context),
        "TypeError"
    );
    assert_eq!(
        run("new Function('return typeof other')()", context),
        r#""undefined""#
    );
}

/// A script sees its own `const` in a write before the declaration as one without a value.
#[test]
fn a_write_to_a_const_before_its_declaration_is_a_reference_error() {
    let context = &mut Context::default();
    assert_eq!(run("a = 1; const a = 2", context), "ReferenceError");
    assert_eq!(run("const b = 2; b = 1", context), "TypeError");
    assert_eq!(run("with ({ b: 1 }) { b = 3 } b", context), "2");
}

/// Assignments that were begun before the declaration keep the place that the name had then.
#[test]
fn an_assignment_resolves_its_name_before_the_right_side() {
    let mut rows = Vec::new();
    for (late, order, expected) in [
        (false, Order::After, r#""5,3""#),
        // A known limit: the compiler found the name, and then it is resolved after the right side. The
        // specification says "5,3" here too. It takes a right side that runs a script which was parsed
        // before `g` was compiled, and a script is compiled when it runs, not when it is parsed.
        (false, Order::ParsedTogether, r#""3,""#),
        (false, Order::ParsedBefore, r#""3,""#),
        // A late `g` is compiled when it is called, and by then the other script is always parsed.
        (true, Order::After, r#""3,""#),
        (true, Order::ParsedTogether, r#""3,""#),
        (true, Order::ParsedBefore, r#""3,""#),
    ] {
        // Whether another name is declared by then makes no difference.
        for first in ["0", "let unrelated"] {
            let context = &mut Context::default();
            context.set_late_functions(late);
            run(first, context);
            let other = make_g("y = arguments[0]()", "let y = 5", order, context);
            context
                .register_global_callable(
                    js_string!("declare"),
                    0,
                    boa_engine::NativeFunction::from_copy_closure_with_captures(
                        |_, _, other: &Script, context| other.evaluate(context),
                        other,
                    ),
                )
                .expect("the function is registered");
            run("g(() => { declare(); return 3 })", context);
            rows.push((
                format!("{order:?} after {first}, late: {late}"),
                run("[y, globalThis.y].join()", context),
                expected.to_string(),
            ));
        }
    }
    check(rows);
}

/// A name that is only parsed is not there either when other names are declared.
#[test]
fn a_parsed_name_is_not_there_while_another_one_is_declared() {
    let mut rows = Vec::new();
    for order in ORDERS {
        let context = &mut Context::default();
        let other = make_g("return y", "let y = 5", order, context);
        for (text, expected) in [
            ("let unrelated = 1; g()", "ReferenceError"),
            ("globalThis.y = 1; g() + g()", "2"),
        ] {
            rows.push((
                format!("{order:?} {text}"),
                run(text, context),
                expected.to_string(),
            ));
        }
        other.evaluate(context).expect("the declaration");
        rows.push((format!("{order:?} after"), run("g()", context), "5".into()));
    }
    check(rows);
}

/// The variable of a `for` loop that has no declaration of its own is written like in an assignment.
#[test]
fn a_loop_writes_its_variable_like_an_assignment() {
    let mut rows = Vec::new();
    for (text, expected) in [
        ("for (a of [1]); let a = 2", "ReferenceError"),
        ("for (b in { k: 1 }); const b = 2", "ReferenceError"),
        ("(() => { let c = 2; for (c of [1]); return c })()", "1"),
        (
            "(() => { 'use strict'; for (missing of [1]); })()",
            "ReferenceError",
        ),
        (
            "(() => { 'use strict'; for (missing in { k: 1 }); })()",
            "ReferenceError",
        ),
        ("for (made of [1]); globalThis.made", "1"),
        ("(() => { const d = 1; for (d of [2]); })()", "TypeError"),
    ] {
        rows.push((
            text.to_string(),
            run(text, &mut Context::default()),
            expected.to_string(),
        ));
    }
    check(rows);
}

/// A `var` of a global `eval` can be removed, so a script may declare a `let` of that name while the
/// `eval` runs. What the `eval` then writes goes to the `let`.
#[test]
fn a_var_of_a_global_eval_that_a_script_declares_as_let() {
    let mut rows = Vec::new();
    for (declaration, expected) in [
        ("let y = 5", r#""2,1""#),
        ("const y = 5", "TypeError"),
        ("null.x; let y", "ReferenceError"),
    ] {
        let context = &mut Context::default();
        context
            .register_global_callable(
                js_string!("script"),
                1,
                boa_engine::NativeFunction::from_fn_ptr(|_, args, context| {
                    let text = args[0].to_string(context)?.to_std_string_escaped();
                    drop(context.eval(Source::from_bytes(&text)));
                    Ok(JsValue::undefined())
                }),
            )
            .expect("the function is registered");
        let text = format!(
            "(0, eval)('for (var y of [1, 2]) if (y === 1) script(\"{declaration}\")');
             [y, globalThis.y].join()"
        );
        rows.push((
            declaration.to_string(),
            run(&text, context),
            expected.into(),
        ));
    }
    check(rows);
}

/// A `var` and a `let` of the same name in two scripts, both parsed before one runs: the `var` is a
/// property of the global object, and the script with the `let` may not run.
#[test]
fn a_var_is_not_the_let_of_a_script_that_has_not_run() {
    for text in [
        "var y; typeof y + ('y' in globalThis)",
        "var y = undefined; typeof y + ('y' in globalThis)",
        "for (var y of [undefined]); typeof y + ('y' in globalThis)",
        "for (var [y] of [[]]); typeof y + ('y' in globalThis)",
        "for (var y in { k: 1 }); y = undefined; typeof y + ('y' in globalThis)",
    ] {
        let context = &mut Context::default();
        let first = parse(text, context);
        let other = parse("let a, b, y = 5", context);
        let result = first.evaluate(context);
        assert_eq!(show(result, context), r#""undefinedtrue""#, "{text}");
        let result = other.evaluate(context);
        assert_eq!(show(result, context), "SyntaxError", "{text}");
        assert_eq!(
            run("typeof y + typeof a", context),
            r#""undefinedundefined""#
        );
    }
}

fn in_realm<T>(realm: &Realm, context: &mut Context, f: impl FnOnce(&mut Context) -> T) -> T {
    let old = context.enter_realm(realm.clone());
    let result = f(context);
    context.enter_realm(old);
    result
}

/// Each function sees the names of its own realm, whoever calls it.
#[test]
fn a_function_sees_the_names_of_its_own_realm() {
    let context = &mut Context::default();
    let first = context.realm().clone();
    let second = context.create_realm().expect("a second realm");
    let text = "globalThis.g = () => typeof y; globalThis.set = () => { y = 1 }; globalThis";

    let mut globals = Vec::new();
    for realm in [&first, &second] {
        globals.push(in_realm(realm, context, |context| {
            context.eval(Source::from_bytes(text)).expect("a realm")
        }));
    }
    context
        .register_global_property(js_string!("other"), globals[1].clone(), Attribute::all())
        .expect("the property");

    let both = "[g(), other.g(), [0].map(other.g)[0]].join()";
    assert_eq!(run(both, context), r#""undefined,undefined,undefined""#);

    // Parsed for the second realm while the first is the current one, and not run.
    let script = Script::parse(Source::from_bytes("const y = 5"), Some(second), context)
        .expect("a script for the second realm");
    assert_eq!(run(both, context), r#""undefined,undefined,undefined""#);
    script.evaluate(context).expect("the declaration");
    assert_eq!(run(both, context), r#""undefined,number,number""#);

    assert_eq!(run("let y = ''; 0", context), "0");
    assert_eq!(run(both, context), r#""string,number,number""#);
    assert_eq!(run("set(); y", context), "1");
    assert_eq!(
        run("try { other.set() } catch (e) { e.name }", context),
        r#""TypeError""#
    );
}
