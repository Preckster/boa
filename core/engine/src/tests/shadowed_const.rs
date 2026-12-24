//! Writes to a name that is immutable where the compiler finds it, while a `with` object or a `var`
//! of a direct `eval` can stand in front of it (9.4.2, 13.15.2).

use crate::{Context, JsNativeErrorKind, Script, Source, TestAction, run_test_actions};
use cow_utils::CowUtils;

/// Every form of write, and what `[inner, outer]` is after it.
const WRITES: &[(&str, &str)] = &[
    ("c = 3", "3,1"),
    ("c += 3", "5,1"),
    ("c *= 3", "6,1"),
    ("c ||= 3", "2,1"),
    ("c &&= 3", "3,1"),
    ("c ??= 3", "2,1"),
    ("c++", "3,1"),
    ("++c", "3,1"),
    ("c--", "1,1"),
    ("--c", "1,1"),
    ("[c] = [3]", "3,1"),
    ("({c} = {c: 3})", "3,1"),
    ("({a: c = 3} = {})", "3,1"),
    ("[...c] = [3]", "3,1"),
    ("for (c of [3]) ;", "3,1"),
    ("for (c in {3: 0}) ;", "3,1"),
    ("for ([c] of [[3]]) ;", "3,1"),
    ("for ({c} of [{c: 3}]) ;", "3,1"),
];

/// Runs each source made by `script` from the writes, and compares what it gives with `expected`.
fn check(script: impl Fn(&str) -> String, expected: impl Fn(&str) -> String) {
    for (write, values) in WRITES {
        let source = format!("String({}) === '{}'", script(write), expected(values));
        run_test_actions([TestAction::assert(source)]);
    }
}

#[test]
fn a_var_of_eval_shadows_a_const() {
    check(
        |write| {
            format!(
                "(() => {{ const c = 1; \
                 const inner = (function () {{ eval('var c = 2'); {write}; return c }})(); \
                 return [inner, c] }})()"
            )
        },
        str::to_owned,
    );
}

#[test]
fn a_property_of_a_with_object_shadows_a_const() {
    check(
        |write| {
            format!(
                "(() => {{ const c = 1; const o = {{c: 2}}; with (o) {{ {write} }} \
                 return [o.c, c] }})()"
            )
        },
        str::to_owned,
    );
}

#[test]
fn a_var_of_eval_shadows_the_name_of_a_function() {
    check(
        |write| {
            format!(
                "(function c() {{ return [(function () {{ eval('var c = 2'); {write}; return c }})(), \
                 typeof c] }})()"
            )
        },
        |values| values.cow_replace(",1", ",function").into_owned(),
    );
}

#[test]
fn a_const_of_the_script_that_is_shadowed() {
    for (write, values) in WRITES {
        for script in [
            format!(
                "const c = 1; const r = (function () {{ eval('var c = 2'); {write}; return c }})(); \
                 String([r, c]) === '{values}'"
            ),
            format!(
                "const c = 1; const o = {{c: 2}}; with (o) {{ {write} }} String([o.c, c]) === '{values}'"
            ),
        ] {
            run_test_actions([TestAction::assert(script)]);
        }
    }
    run_test_actions([TestAction::assert(
        "const c = 1; (function () { eval('var c = 0'); for (var n = 0; c < 3 && n < 9; c++) n++; \
         return String([n, c]) })() === '3,3'",
    )]);
}

#[test]
fn a_const_that_nothing_shadows_still_throws() {
    // `||=` and `??=` do not write, as 1 is truthy and not nullish.
    let writes = WRITES
        .iter()
        .map(|(write, _)| *write)
        .filter(|write| !write.contains("||=") && !write.contains("??="));
    for write in writes {
        for script in [
            format!("(function () {{ const c = 1; {write} }})()"),
            format!("(function () {{ const c = 1; eval(''); {write} }})()"),
            format!("(function () {{ const c = 1; (function () {{ eval(''); {write} }})() }})()"),
            format!("(function () {{ const c = 1; with ({{}}) {{ {write} }} }})()"),
            format!("(function () {{ with ({{}}) {{ const c = 1; {write} }} }})()"),
        ] {
            run_test_actions([TestAction::assert_native_error(
                script,
                JsNativeErrorKind::Type,
                "cannot mutate an immutable binding 'c'",
            )]);
        }
    }
}

#[test]
fn the_name_of_a_function_that_nothing_shadows_is_not_written() {
    run_test_actions([
        TestAction::assert("(function f() { eval(''); f = 3; return typeof f })() === 'function'"),
        TestAction::assert("(function f() { with ({}) f++; return typeof f })() === 'function'"),
    ]);
}

#[test]
fn a_write_before_the_const_is_initialized_is_a_reference_error() {
    run_test_actions([TestAction::assert_native_error(
        "(function () { with ({}) { c = 2 } const c = 1 })()",
        JsNativeErrorKind::Reference,
        "cannot assign to uninitialized binding `c`",
    )]);
}

#[test]
fn the_variable_is_found_before_the_value_is_evaluated() {
    run_test_actions([TestAction::assert(
        "(() => { const c = 1; const o = {c: 2}; with (o) { c = (delete o.c, 3) } \
         return String([o.c, c]) })() === '3,1'",
    )]);
}

/// A relational comparison in a loop reads a `const` once, but not one that can be shadowed.
#[test]
fn a_loop_reads_the_variable_that_shadows_a_const_each_time() {
    run_test_actions([
        TestAction::assert(
            "(() => { const c = 1; return (function () { eval('var c = 0'); let n = 0; \
             for (; c < 3 && n < 9; c++) n++; return String([n, c]) })() })() === '3,3'",
        ),
        TestAction::assert(
            "(() => { const c = 1; return (function () { eval('var c = 0'); let n = 0; \
             for (; c < 3; c++) if (++n > 9) break; return String([n, c]) })() })() === '3,3'",
        ),
        TestAction::assert(
            "(() => { const c = 9; const o = {c: 0}; let n = 0; \
             with (o) for (; c < 3; c++) if (++n > 9) break; \
             return String([n, o.c]) })() === '3,3'",
        ),
        TestAction::assert(
            "(() => { const c = 0; const o = {c: 9}; let n = 0; \
             with (o) while (3 > c) if (++n > 9) break; \
             return n })() === 0",
        ),
        // The name is on the right here: a literal on the right is what is read once instead.
        TestAction::assert(
            "(() => { const c = 1; return (function () { eval('var c = 0'); let n = 0; \
             for (; 3 > c; c++) if (++n > 9) break; return String([n, c]) })() })() === '3,3'",
        ),
    ]);
}

/// A logical assignment that does not write leaves nothing behind for the next write.
#[test]
fn a_short_circuit_does_not_change_where_the_next_write_goes() {
    run_test_actions([
        TestAction::assert(
            "(() => { let a = 0; const c = 1; with ({}) a = (c ||= 5); \
             return String([a, c]) })() === '1,1'",
        ),
        TestAction::run(
            "var a = 0; var v = 1; a = (v ||= 2); var w = 0; w = (v &&= 1) + (v ??= 7);",
        ),
        TestAction::assert("String([a, v, w]) === '1,1,2'"),
    ]);
}

/// The compiler still decides that a write throws where nothing can come between.
#[test]
fn a_write_to_a_const_that_cannot_be_shadowed_needs_no_lookup() {
    for source in [
        "{ const c = 1; (() => c); c = 2 }",
        "{ const c = 1; (function () { eval('') }); (() => c); c++ }",
        "{ const c = 1; (() => c); [c] = [2] }",
    ] {
        let context = &mut Context::default();
        let script = Script::parse(Source::from_bytes(source), None, context).expect("parses");
        let code = script.codeblock(context).expect("compiles").to_string();
        assert!(code.contains("ThrowMutateImmutable"), "{source}\n{code}");
        assert!(!code.contains("SetNameUnlessImmutable"), "{source}\n{code}");
    }
}

/// `Function` compiles in a `with` statement text that the analysis did not see in one.
#[test]
fn a_const_in_the_text_of_a_function_made_in_a_with_statement() {
    for script in [
        "with ({}) { new Function('const c = 1; c = 2')() }",
        "with ({}) { eval('const c = 1; c = 2') }",
    ] {
        run_test_actions([TestAction::assert_native_error(
            script,
            JsNativeErrorKind::Type,
            "cannot mutate an immutable binding 'c'",
        )]);
    }
}

/// The value deletes the `var` that the write was to go to, so that it is the `const` again.
#[test]
fn a_var_of_eval_that_the_value_deletes() {
    for write in ["c = (delete c, 3)", "c += (delete c, 3)"] {
        // A `const` of the script, and one of a function: they are written by two instructions.
        for script in [
            format!("const c = 1; (function () {{ eval('var c = 2'); {write} }})()"),
            format!(
                "(function () {{ const c = 1; (() => c); \
                 (function () {{ eval('var c = 2'); {write} }})() }})()"
            ),
        ] {
            run_test_actions([TestAction::assert_native_error(
                script,
                JsNativeErrorKind::Type,
                "cannot mutate an immutable binding 'c'",
            )]);
        }
    }
}

#[test]
fn a_later_call_and_a_function_made_before_the_eval() {
    run_test_actions([
        TestAction::run(
            "const c = 1; function f(declare) { if (declare) eval('var c = 2'); \
             var g = function () { c = 3 }; g(); return c; }",
        ),
        TestAction::assert("f(true) === 3"),
        TestAction::assert_native_error(
            "f(false)",
            JsNativeErrorKind::Type,
            "cannot mutate an immutable binding 'c'",
        ),
        TestAction::assert("f(true) === 3"),
        TestAction::assert(
            "(() => { const d = 1; return (function () { const set = () => { d = 3 }; \
             eval('var d = 2'); set(); return d })() })() === 3",
        ),
        TestAction::assert(
            "(() => { const e = 1; return (function () { eval('var e = 2'); \
             eval('e = 3'); return e })() })() === 3",
        ),
    ]);
}
