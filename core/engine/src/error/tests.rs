use std::{fmt::Write, path::Path};

use crate::{
    Context, JsError, JsValue, Source,
    builtins::{function::OrdinaryFunction, promise::PromiseState},
    module::Module,
    vm::{shadow_stack::ShadowEntry, source_info::SourcePath},
};
use indoc::indoc;

/// Helper to extract backtrace entries from a rejected module promise.
fn get_backtrace_from_rejection(
    context: &mut Context,
    js_code: &[u8],
    path: &str,
) -> Vec<ShadowEntry> {
    let source = Source::from_bytes(js_code).with_path(Path::new(path));
    let module = Module::parse(source, None, context).unwrap();
    let promise = module.load_link_evaluate(context);
    context.run_jobs().unwrap();

    match promise.state() {
        PromiseState::Rejected(err) => {
            let js_error = JsError::from_opaque(err);
            js_error
                .backtrace
                .as_ref()
                .expect("error should have a backtrace")
                .iter()
                .cloned()
                .collect()
        }
        PromiseState::Fulfilled(_) => panic!("Module should have thrown an error"),
        PromiseState::Pending => panic!("Module evaluation should not be pending"),
    }
}

/// Assert that a `ShadowEntry::Bytecode` frame matches expected function name, path, line, and column.
#[track_caller]
fn assert_bytecode_frame(
    entry: &ShadowEntry,
    expected_fn: &str,
    expected_path: &Path,
    expected_line: u32,
    expected_col: u32,
) {
    match entry {
        ShadowEntry::Bytecode {
            pc,
            function_name,
            map,
        } => {
            assert_eq!(
                function_name.to_std_string_escaped(),
                expected_fn,
                "function name mismatch"
            );
            assert_eq!(
                map.path(),
                &SourcePath::Path(expected_path.into()),
                "path mismatch"
            );
            let pos = map.find(*pc).expect("should have a source position");
            assert_eq!(pos.line_number(), expected_line, "line number mismatch");
            assert_eq!(pos.column_number(), expected_col, "column number mismatch");
        }
        ShadowEntry::Native { .. } => panic!("expected Bytecode frame, got Native"),
    }
}

/// Assert that a `ShadowEntry` is a `Native` frame.
#[track_caller]
fn assert_native_frame(entry: &ShadowEntry) {
    assert!(
        matches!(entry, ShadowEntry::Native { .. }),
        "expected Native frame, got Bytecode"
    );
}

/// Test that errors caught by internal handlers (e.g. async module evaluation)
/// preserve their backtrace through promise rejection (`JsError` -> `JsValue` -> `JsError`).
#[test]
fn backtrace_preserved_through_promise_rejection() {
    let mut context = Context::default();
    let entries = get_backtrace_from_rejection(
        &mut context,
        indoc! {br#"
            let x = undefined;
            x()
        "#},
        "test.js",
    );

    let path = Path::new("test.js");

    // Backtrace stored bottom-up: [Native (call site), Bytecode (<main>)]
    assert_eq!(entries.len(), 2, "expected 2 backtrace entries");
    assert_native_frame(&entries[0]);
    assert_bytecode_frame(&entries[1], "<main>", path, 2, 2);
}

/// Test that nested call frames produce a full backtrace through the
/// promise rejection round-trip.
#[test]
fn nested_backtrace_preserved_through_promise_rejection() {
    let mut context = Context::default();
    let entries = get_backtrace_from_rejection(
        &mut context,
        indoc! {br#"
            function foo() {
                function baz() {
                    import.meta.non_existent()
                }
                baz()
            }

            foo()
        "#},
        "test.js",
    );

    let path = Path::new("test.js");

    // Backtrace stored bottom-up: [Native, <main>, foo, baz]
    assert_eq!(entries.len(), 4, "expected 4 backtrace entries");
    assert_native_frame(&entries[0]);
    assert_bytecode_frame(&entries[1], "<main>", path, 8, 4);
    assert_bytecode_frame(&entries[2], "foo", path, 5, 8);
    assert_bytecode_frame(&entries[3], "baz", path, 3, 33);
}

/// Test that an explicit `throw new Error(...)` inside a module also preserves
/// the backtrace through the promise rejection round-trip.
#[test]
fn explicit_throw_backtrace_preserved_through_promise_rejection() {
    let mut context = Context::default();
    let entries = get_backtrace_from_rejection(
        &mut context,
        indoc! {br#"
            function foo() {
                throw new Error("test")
            }
            foo()
        "#},
        "test.js",
    );

    let path = Path::new("test.js");

    // Backtrace stored bottom-up: [Native, <main>, foo]
    assert_eq!(entries.len(), 3, "expected 3 backtrace entries");
    assert_native_frame(&entries[0]);
    assert_bytecode_frame(&entries[1], "<main>", path, 4, 4);
    assert_bytecode_frame(&entries[2], "foo", path, 2, 11);
}

/// The `ReferenceError` of a name that does not exist is placed at the name, however it is read.
#[test]
fn a_read_of_a_missing_name_is_placed_at_the_name() {
    for (code, line, column) in [
        ("1;\nmissing();", 2, 1),
        ("1;\nlet x = missing.x;", 2, 9),
        ("function f() {\n    return missing;\n}\nf();", 2, 12),
        ("let a = 1;\n  [a, missing];", 2, 7),
        ("1;\n({ missing });", 2, 4),
        (
            "function f() {\n    let q = 1;\n    return q + missing;\n}\nf();",
            3,
            16,
        ),
        // Read before its declaration: a name with no register yet, which throws.
        (
            "function f() {\n    let a = [q];\n    let q;\n}\nf();",
            2,
            14,
        ),
    ] {
        let mut context = Context::default();
        let source = Source::from_bytes(code).with_path(Path::new("test.js"));
        let error = context.eval(source).expect_err("the name does not exist");
        let entry = error
            .backtrace
            .as_ref()
            .and_then(|backtrace| backtrace.iter().last())
            .expect("a backtrace");
        let ShadowEntry::Bytecode { pc, map, .. } = entry else {
            panic!("expected a bytecode frame for {code:?}");
        };
        let position = map.find(*pc).expect("a position");
        assert_eq!(
            (position.line_number(), position.column_number()),
            (line, column),
            "{code:?}"
        );
    }
}

/// The table of a long function is in several blocks. Each error in it has its own line and column.
#[test]
fn an_error_deep_in_a_long_function_has_its_line_and_column() {
    let mut code = String::from("function f(n, o) {\n  let v;\n");
    for i in 0..300 {
        writeln!(code, "  if (n === {i}) v = o.a.b;").expect("a String takes all");
    }
    code.push_str("}\nf");
    let mut context = Context::default();
    let f = context
        .eval(Source::from_bytes(&code))
        .expect("the code runs");
    let f = f.as_callable().expect("a function");
    for i in (0..300).step_by(7) {
        let error = f
            .call(&JsValue::undefined(), &[i.into(), 0.into()], &mut context)
            .expect_err("`o.a` is undefined");
        let entry = error
            .backtrace
            .as_ref()
            .and_then(|backtrace| backtrace.iter().last())
            .expect("a backtrace");
        let ShadowEntry::Bytecode { pc, map, .. } = entry else {
            panic!("expected a bytecode frame for {i}");
        };
        let column = format!("  if (n === {i}) v = o.a.b").len() as u32;
        let position = map.find(*pc).expect("a position");
        assert_eq!(
            (position.line_number(), position.column_number()),
            (i + 3, column),
            "{i}"
        );
    }
}

/// A name that has its own register is only moved, which cannot throw, so it gets no position.
#[test]
fn a_read_of_a_name_in_a_register_has_no_position() {
    let mut context = Context::default();
    let mut positions = |code: &str| {
        let function = context
            .eval(Source::from_bytes(code))
            .expect("the code runs");
        let function = function.as_object().expect("a function");
        let function = function
            .downcast_ref::<OrdinaryFunction>()
            .expect("an ordinary function");
        function.codeblock().source_info().map().entries().count()
    };
    assert_eq!(
        positions("(function () { let q = 1; return { q }; })"),
        positions("(function () { let q = 1; return { q: 1 }; })"),
    );
}

/// Sanity check: `context.eval()` errors include a backtrace (relates to
/// <https://github.com/boa-dev/boa/discussions/4475>).
#[test]
fn eval_error_has_backtrace() {
    let mut context = Context::default();
    let code = indoc! {br#"
        const a = 0;
        iWillCauseAnError
        const b = a + 1;
    "#};
    let source = Source::from_reader(code.as_slice(), Some(Path::new("test.js")));
    match context.eval(source) {
        Ok(_) => panic!("Should have thrown a ReferenceError"),
        Err(e) => {
            assert!(e.backtrace.is_some(), "eval error should have a backtrace");
            let entries: Vec<_> = e.backtrace.as_ref().unwrap().iter().collect();
            assert!(
                !entries.is_empty(),
                "backtrace should have at least one entry"
            );
        }
    }
}

/// The calls of the backtrace of the error that `code` ends with, the first one first: the name of the function,
/// and the line in it or `None` for a function of the host.
fn calls_of(code: &str, limit: usize) -> Vec<(String, Option<u32>)> {
    let mut context = Context::default();
    context.runtime_limits_mut().set_backtrace_limit(limit);
    let source = Source::from_bytes(code).with_path(Path::new("test.js"));
    let error = context.eval(source).expect_err("the code throws");
    error
        .backtrace
        .expect("a backtrace")
        .iter()
        .map(|entry| {
            let line = match entry {
                ShadowEntry::Native { .. } => None,
                ShadowEntry::Bytecode { pc, map, .. } => {
                    map.find(*pc).map(boa_ast::Position::line_number)
                }
            };
            let shown = entry.display(true).to_string();
            let name = shown.split(" (").next().unwrap_or_default();
            (name.to_owned(), line)
        })
        .collect()
}

/// Functions of the host have no frame, and stand in a backtrace where they were called. Calls that have
/// returned, thrown or been left by an error before do not stand in it.
#[test]
fn a_backtrace_has_the_calls_of_scripts_and_of_the_host_in_their_order() {
    let named = |calls: &[(&str, Option<u32>)]| {
        calls
            .iter()
            .map(|(name, line)| ((*name).to_owned(), *line))
            .collect::<Vec<_>>()
    };
    let nested = "function g() {
    missing;
}
function f() {
    [1].map(g);
}
function r() {} r(); r(); try { f() } catch (e) {}
[1].some(() => { try { [1].map(g) } catch (e) {} });
[1].forEach(f);";
    let calls = [
        ("<main>", Some(9)),
        ("forEach", None),
        ("f", Some(5)),
        ("map", None),
        ("g", Some(2)),
    ];
    assert_eq!(calls_of(nested, 50), named(&calls));
    // The last ones, if there are more than the limit.
    assert_eq!(calls_of(nested, 2), named(&calls[3..]));

    // A generator goes on in a frame of its own.
    let generator = "function* h() {
    yield 1;
    missing;
}
const it = h();
it.next();

it.next();";
    assert_eq!(
        calls_of(generator, 50),
        named(&[("<main>", Some(8)), ("next", None), ("h", Some(3))])
    );
}

/// A host that wants no calls in its backtraces gets none.
#[test]
fn a_backtrace_may_have_no_calls() {
    assert_eq!(calls_of("missing", 0).len(), 0);
    assert_eq!(calls_of("throw new Error('x')", 0).len(), 0);
}

/// `new Error()` keeps the calls around it, and not the call of `Error` itself.
#[test]
fn the_stack_of_a_new_error_has_the_calls_around_it() {
    let mut context = Context::default();
    let code = "function f() {
    return new Error('x').stack;
}
[1].map(f)[0]";
    let source = Source::from_bytes(code).with_path(Path::new("test.js"));
    let stack = context.eval(source).expect("the code runs");
    let stack = stack.as_string().expect("a text").to_std_string_escaped();
    let lines: Vec<_> = stack.lines().collect();
    assert_eq!(lines.len(), 3, "{stack}");
    assert!(lines[0].starts_with("    at f (test.js:2:"), "{stack}");
    assert!(lines[1].starts_with("    at map (native"), "{stack}");
    assert!(lines[2].starts_with("    at <main> (test.js:4:"), "{stack}");
}

/// A direct `eval` is at its name, not at its `(`, whatever takes its result.
#[test]
fn a_direct_eval_is_at_its_name() {
    for code in [
        "1;\n  eval('missing');",
        "1;\n  eval(...['missing']);",
        "1;\n  eval\n('missing');",
        "var v =\n  eval('missing');",
    ] {
        let mut context = Context::default();
        let source = Source::from_bytes(code).with_path(Path::new("test.js"));
        let error = context
            .eval(source)
            .expect_err("the code throws")
            .to_string();
        assert!(
            error.contains("at <main> (test.js:2:3)"),
            "{code:?}: {error}"
        );
    }
}

/// The call around a direct `eval` keeps its place after the `eval`.
#[test]
fn a_call_keeps_its_place_after_a_direct_eval() {
    for call in ["f(eval('1'))", "f(eval())"] {
        let code = format!("function f() {{ throw new Error('x') }}\n  {call};");
        let mut context = Context::default();
        let source = Source::from_bytes(&code).with_path(Path::new("test.js"));
        let error = context
            .eval(source)
            .expect_err("the code throws")
            .to_string();
        assert!(error.contains("at <main> (test.js:2:4)"), "{call}: {error}");
    }
}
