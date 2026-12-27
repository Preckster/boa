//! Writes to a `let`, `const` or `class` whose declaration has not run (9.1.1.1.5), and reads where a
//! `switch` jumps past the declaration. Every expected answer is what V8 gives.

use crate::{TestAction, run_test_actions};

const DECLARATIONS: &[&str] = &["let c = 1", "let c", "const c = 1", "class c {}"];

/// Every form of write. Each one throws before it reads anything else.
const WRITES: &[&str] = &[
    "c = 3",
    "c += 3",
    "c **= 3",
    "c ||= 3",
    "c &&= 3",
    "c ??= 3",
    "c++",
    "++c",
    "c--",
    "--c",
    "x = c++",
    "x = ++c",
    "[c] = [3]",
    "[...c] = [3]",
    "({c} = {c: 3})",
    "({a: c = 3} = {})",
    "({...c} = {})",
    "for (c of [3]) ;",
    "for (c in {a: 0}) ;",
    "for ([c] of [[3]]) ;",
    "for ({c} of [{c: 3}]) ;",
];

/// Runs each script and compares its `result` with `expected`.
fn assert_each_leaves(scripts: impl IntoIterator<Item = (String, &'static str)>) {
    for (script, expected) in scripts {
        run_test_actions([
            TestAction::run(format!("var x, result = 'silent'; {script}")),
            TestAction::assert(format!("String(result) === {expected:?}")),
        ]);
    }
}

/// Each write with each declaration, in the text that `script` makes of them.
fn assert_each_write_leaves(script: impl Fn(&str, &str) -> String, expected: &'static str) {
    assert_each_leaves(DECLARATIONS.iter().flat_map(|declaration| {
        let script = &script;
        WRITES
            .iter()
            .map(move |write| (script(write, declaration), expected))
    }));
}

/// The write, with what it throws in `result`.
fn caught(write: &str) -> String {
    format!("try {{ {write} }} catch (e) {{ result = e.name }}")
}

#[test]
fn a_write_in_the_same_function() {
    assert_each_write_leaves(
        |write, declaration| format!("(function () {{ {}; {declaration} }})()", caught(write)),
        "ReferenceError",
    );
}

#[test]
fn a_write_in_a_block_and_in_a_loop() {
    assert_each_write_leaves(
        |write, declaration| {
            format!(
                "(function () {{ for (var i = 0; i < 2; ++i) {{ result = 'silent'; {}; {declaration} }} }})()",
                caught(write)
            )
        },
        "ReferenceError",
    );
}

#[test]
fn a_write_in_a_closure() {
    assert_each_write_leaves(
        |write, declaration| {
            format!(
                "(function () {{ const f = () => {{ {write} }}; {}; {declaration} }})()",
                caught("f()")
            )
        },
        "ReferenceError",
    );
}

#[test]
fn a_write_in_an_eval_and_at_the_top_of_a_script() {
    assert_each_write_leaves(
        |write, declaration| {
            format!(
                "(function () {{ {}; {declaration} }})()",
                caught(&format!("eval({write:?})"))
            )
        },
        "ReferenceError",
    );
    assert_each_write_leaves(
        |write, declaration| format!("{}; {declaration}", caught(write)),
        "ReferenceError",
    );
}

/// The case with the declaration does not run, and stands before the one with the write.
#[test]
fn a_write_in_a_later_case_of_a_switch() {
    assert_each_write_leaves(
        |write, declaration| {
            format!(
                "(function (v) {{ switch (v) {{ case 0: {declaration}; break; case 1: {} }} }})(1)",
                caught(write)
            )
        },
        "ReferenceError",
    );
}

/// The same with a table of jumps, and a variable that a closure takes.
#[test]
fn a_write_in_a_later_case_of_a_switch_with_a_table_and_a_closure() {
    assert_each_write_leaves(
        |write, declaration| {
            format!(
                "(function (v) {{ switch (v) {{ case 0: {declaration}; () => c; break; \
                 case 1: case 2: case 3: case 4: case 5: {} }} }})(4)",
                caught(write)
            )
        },
        "ReferenceError",
    );
}

#[test]
fn a_write_that_threw_leaves_the_variable_without_a_value() {
    assert_each_write_leaves(
        |write, declaration| {
            format!(
                "(function () {{ try {{ {write} }} catch {{}} {}; {declaration} }})()",
                caught("result = c")
            )
        },
        "ReferenceError",
    );
}

/// A `const` and the name of a class inside the class have a value here, so the error is another.
#[test]
fn a_write_after_the_declaration() {
    for write in WRITES {
        if write.contains("||=") || write.contains("??=") {
            continue;
        }
        assert_each_leaves([
            (
                format!("(function () {{ const c = 1; {} }})()", caught(write)),
                "TypeError",
            ),
            (
                format!(
                    "(function () {{ const c = 1; (() => {{ {} }})() }})()",
                    caught(write)
                ),
                "TypeError",
            ),
            (
                format!(
                    "(function () {{ switch (0) {{ case 0: const c = 1; case 1: {} }} }})()",
                    caught(write)
                ),
                "TypeError",
            ),
            (
                format!(
                    "(function () {{ class c {{ static m() {{ {} }} }} c.m() }})()",
                    caught(write)
                ),
                "TypeError",
            ),
            (
                format!("(function () {{ let c = 1; {}; }})()", caught(write)),
                "silent",
            ),
        ]);
    }
}

#[test]
fn a_write_inside_the_declaration_itself() {
    let throws = [
        "let c = (c = 1)",
        "const c = (c = 1)",
        "const c = eval('c = 40')",
        "let [a = (c = 1), c] = []",
        "let {a = (c = 1), c} = {}",
        "class c extends (c = 1, Object) {}",
        "class c { [c = 1]() {} }",
        "for (let c = (c = 1); ; ) break",
        "for (let c = c; ; ) break",
        "for (let a = (c = 1), c = 2; ; ) break",
        "for (let a = (c = 1), c = 2, f = () => a; ; ) break",
        "for (let c of (c = 1, [])) ;",
        "for (const c in (c = 1, {})) ;",
        "(function (a = (c = 1), c) {})()",
        "(function (a = ([c] = [1]), c) {})()",
    ];
    assert_each_leaves(throws.into_iter().map(|code| {
        let script =
            format!("(function () {{ try {{ {code} }} catch (e) {{ result = e.name }} }})()");
        (script, "ReferenceError")
    }));
}

#[test]
fn the_value_is_evaluated_before_the_write_throws() {
    assert_each_leaves([
        (
            "(function () { try { c = (x = 5) } catch (e) { result = e.name + x } let c })()"
                .into(),
            "ReferenceError5",
        ),
        (
            "(function () { try { c = (x = 5) } catch (e) { result = e.name + x } const c = 1 })()"
                .into(),
            "ReferenceError5",
        ),
        (
            "(function () { try { (function (a = (c = (x = 5)), c) {})() } \
             catch (e) { result = e.name + x } })()"
                .into(),
            "ReferenceError5",
        ),
    ]);
}

/// `delete` of a name does not look at the value.
#[test]
fn a_delete_before_the_declaration() {
    assert_each_leaves([(
        "(function () { result = delete c; let c })()".into(),
        "false",
    )]);
}

#[test]
fn a_read_in_a_later_case_of_a_switch() {
    let reads = [
        "c", "typeof c", "c + 1", "1 + c", "f(c)", "c()", "c.a", "[c]", "`${c}`", "c < 1", "{c}",
    ];
    for declaration in DECLARATIONS {
        for closure in ["", "() => c;"] {
            assert_each_leaves(reads.into_iter().map(|read| {
                let read = caught(&format!("result = 'silent'; x = {read}"));
                let script = format!(
                    "(function (v, f) {{ switch (v) {{ case 0: {declaration}; {closure} break; \
                     default: {read} }} }})(1, () => 0)"
                );
                (script, "ReferenceError")
            }));
        }
    }
}

/// What the cases say of their declarations is made new each time the switch runs.
#[test]
fn a_switch_that_runs_more_than_once() {
    let script = |closure: &str| {
        format!(
            "(function () {{ const seen = []; \
             for (const v of [0, 1, 2, 1, 0, 3]) {{ \
                 try {{ \
                     switch (v) {{ \
                         case 0: let c = 1; const k = 5; {closure} \
                         case 1: c += 1; seen.push(c, k); \
                         case 2: if (v === 2) break; c++; let d = c; \
                         default: seen.push(d) \
                     }} \
                 }} catch (e) {{ seen.push(e.name[0]) }} \
             }} \
             result = seen.join() }})()"
        )
    };
    assert_each_leaves([
        (script(""), "2,5,3,R,R,2,5,3,R"),
        (script("() => [c, k];"), "2,5,3,R,R,2,5,3,R"),
    ]);
}

/// The default case stands in the middle, and the cases after it are reached through it.
#[test]
fn a_switch_with_the_default_in_the_middle() {
    let script = |v: u32| {
        format!(
            "(function (v) {{ try {{ switch (v) {{ case 0: result = 'zero'; break; \
             default: let c = 7; case 1: result = c; c = 8; result += c }} }} \
             catch (e) {{ result = e.name }} }})({v})"
        )
    };
    assert_each_leaves([
        (script(0), "zero"),
        (script(1), "ReferenceError"),
        (script(2), "15"),
    ]);
}

#[test]
fn a_generator_keeps_what_its_switch_declared() {
    assert_each_leaves([(
        "function* g(v) { switch (v) { case 0: let c = 1; yield c; case 1: yield 9; c++; yield c } } \
         const seen = [...g(0)]; try { for (const v of g(1)) seen.push(v) } \
         catch (e) { seen.push(e.name) } result = seen.join()"
            .into(),
        "1,9,2,9,ReferenceError",
    )]);
}
