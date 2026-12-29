//! The names that an `import` declaration can bind, and the commas between them (issue 2277 of the
//! browser).

#![allow(unused_crate_dependencies)]

use boa_engine::builtins::promise::PromiseState;
use boa_engine::{Context, JsValue, Module, Source, js_string};

/// Words that are names in a module, although some mean something elsewhere.
const NAMES: &[&str] = &[
    "a", "as", "from", "get", "set", "of", "async", "using", "type", "meta", "target", "defer",
    "source", "accessor",
];

/// Words that no variable of a module can have as its name.
const NO_NAMES: &[&str] = &[
    "let",
    "static",
    "await",
    "yield",
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
    "eval",
    "arguments",
    "if",
    "default",
    "import",
    "enum",
];

fn is_taken(text: &str) -> bool {
    Module::parse(Source::from_bytes(text), None, &mut Context::default()).is_ok()
}

/// Runs a module that imports from `other` and sets the global `r`, and gives that. With `late`,
/// functions are parsed when they are first called.
fn run(text: &str, other: &str, late: bool) -> Result<JsValue, String> {
    let context = &mut Context::default();
    context.set_late_functions(late);
    let mut parse = |text: &str| {
        Module::parse(Source::from_bytes(text), None, context).map_err(|error| error.to_string())
    };
    let (main, other) = (parse(text)?, parse(other)?);
    for request in main.requested_modules() {
        main.set_imported_module(request, &other);
    }
    main.link(context).map_err(|error| error.to_string())?;
    let promise = main.evaluate(context).map_err(|error| error.to_string())?;
    context.run_jobs().map_err(|error| error.to_string())?;
    if let PromiseState::Rejected(reason) = promise.state() {
        return Err(reason.display().to_string());
    }
    context
        .global_object()
        .get(js_string!("r"), context)
        .map_err(|error| error.to_string())
}

/// The import gives the value 7 to `name`, here and in a function.
#[track_caller]
fn check_works(import: &str, name: &str, other: &str) {
    let text = format!("{import}; function f() {{ return {name}; }} globalThis.r = {name} + f();");
    for late in [false, true] {
        assert_eq!(
            run(&text, other, late),
            Ok(JsValue::from(14)),
            "{text} (late: {late})"
        );
    }
}

#[test]
fn a_word_that_is_a_name_here_can_be_imported() {
    for name in NAMES {
        let named = format!("const x = 7; export {{ x as {name}, x }};");
        for import in [
            format!("import {{ {name} }} from 'm'"),
            format!("import {{ {name}, }} from 'm'"),
            format!("import {{ {name}, x as other }} from 'm'"),
            format!("import {{ x as other, {name} }} from 'm'"),
            format!("import {{ x as {name} }} from 'm'"),
            format!("import {{ {name} as {name} }} from 'm'"),
            format!("import {{\n{name}\n}}\nfrom 'm'"),
        ] {
            check_works(&import, name, &named);
        }
        check_works(
            &format!("import {{ {name} as other }} from 'm'"),
            "other",
            &named,
        );

        let default = "export default 7; export const x = 1;";
        for import in [
            format!("import {name} from 'm'"),
            format!("import {name}\nfrom 'm'"),
            format!("import {name}, {{ x }} from 'm'"),
            format!("import {name}, * as other from 'm'"),
        ] {
            check_works(&import, name, default);
        }
        check_works(
            &format!("import * as {name} from 'm'"),
            &format!("{name}.default"),
            default,
        );
    }
}

#[test]
fn a_word_with_an_escape_is_the_same_name() {
    let other = "const x = 7; export { x as of, x as async, x as default };";
    check_works("import { \\u006ff } from 'm'", "of", other);
    check_works("import { \\u0061sync } from 'm'", "async", other);
    check_works("import \\u0061sync from 'm'", "async", other);
    check_works("import \\u006ff from 'm'", "of", other);
}

#[test]
fn an_imported_function_with_such_a_name_can_be_called() {
    let other = "export default x => x + 1; export function of(x) { return x * 2; }";
    for late in [false, true] {
        assert_eq!(
            run(
                "import async, { of } from 'm'; globalThis.r = async(of(3));",
                other,
                late
            ),
            Ok(JsValue::from(7))
        );
    }
}

#[test]
fn a_reserved_word_can_be_imported_only_with_another_name() {
    for word in NO_NAMES {
        let other = format!("const x = 7; export {{ x as {word} }};");
        check_works(
            &format!("import {{ {word} as other }} from 'm'"),
            "other",
            &other,
        );
        for import in [
            format!("import {word} from 'm'"),
            format!("import {word}, {{ x }} from 'm'"),
            format!("import * as {word} from 'm'"),
            format!("import {{ {word} }} from 'm'"),
            format!("import {{ {word}, x }} from 'm'"),
            format!("import {{ x as {word} }} from 'm'"),
        ] {
            assert!(!is_taken(&import), "{import}");
        }
    }
}

#[test]
fn one_comma_stands_between_two_names() {
    for import in [
        "import {} from 'm'",
        "import { a } from 'm'",
        "import { a, } from 'm'",
        "import { a, b } from 'm'",
        "import { a as c, b, } from 'm'",
        "import { 'a' as c, if as d } from 'm'",
        "import a, {} from 'm'",
        "import { as } from 'm'",
        "import { as as as } from 'm'",
        "import { as, as as from } from 'm'",
    ] {
        assert!(is_taken(import), "{import}");
    }
    for import in [
        "import { a b } from 'm'",
        "import { a\nb } from 'm'",
        "import { a as c b } from 'm'",
        "import { a 'b' as c } from 'm'",
        "import { 'a' as c b } from 'm'",
        "import { of async } from 'm'",
        "import { a if as c } from 'm'",
        "import { , } from 'm'",
        "import { , a } from 'm'",
        "import { a,, b } from 'm'",
        "import { a,, } from 'm'",
        "import { a; b } from 'm'",
        "import { a",
        "import { a,",
        "import { as as } from 'm'",
        "import { as as as as } from 'm'",
        "import { a \\u0061s b } from 'm'",
        "import a { b } from 'm'",
        "import of async from 'm'",
        "import a, b from 'm'",
        "import from 'm'",
    ] {
        assert!(!is_taken(import), "{import}");
    }
}
