//! An object whose conversion to a primitive converts the object again, and arrays that hold themselves
//! (the topic `own-conversion`). The values are those of `SpiderMonkey`.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Source, ast::stack};
use std::fmt::Write as _;

/// The value of `code` as text, or the name of the error that it throws.
fn run(code: &str, context: &mut Context) -> String {
    let source = format!("try {{ String((() => {{ {code} }})()) }} catch (e) {{ e.name }}");
    match context.eval(Source::from_bytes(&source)) {
        Ok(value) => value.as_string().expect("a string").to_std_string_escaped(),
        Err(error) => format!("not caught: {error}"),
    }
}

/// Every wrong row is listed, not only the first. All rows run in one context, so that a row that leaves
/// something behind is seen in the next ones.
fn check(rows: &[(&str, &str)]) {
    let context = &mut Context::default();
    let mut wrong = String::new();
    for (code, expected) in rows {
        let found = run(code, context);
        if found != *expected {
            writeln!(wrong, "{code}\n    gives {found}, not {expected}").unwrap();
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn a_conversion_inside_the_conversion_of_the_same_object() {
    check(&[
        (
            "let n = 3; const s = { toString() { return n-- > 0 ? 'a' + s : 'z' } }; return '' + s",
            "aaaz",
        ),
        (
            "let n = 3; const s = { valueOf() { return n-- > 0 ? 2 + s : 0 } }; return +s",
            "6",
        ),
        (
            "let n = 3; const s = { toString() { return n-- > 0 ? 'a' + String(s) : 'z' } }; return `${s}`",
            "aaaz",
        ),
        (
            "let n = 4; const a = { toString() { return n-- > 0 ? 'a' + b : 'z' } };
             const b = { toString() { return 'b' + a } }; return '' + a",
            "ababababz",
        ),
        (
            "let n = 2; const o = { k: 1, xk: 2, xxk: 3 };
             const s = { toString() { return n-- > 0 ? 'x' + s : 'k' } }; return o[s]",
            "3",
        ),
        (
            "let n = 2; const d = new Date(0); d.toString = () => n-- > 0 ? 'd' + d : 'z'; return '' + d",
            "ddz",
        ),
        (
            "let n = 2; const e = new Error('m');
             e.name = { toString() { return n-- > 0 ? 'n' + e : 'z' } }; return '' + e",
            "nnz: m: m: m",
        ),
        (
            "let n = 2; const a = [1]; a.join = function () { return n-- > 0 ? 'j' + this : 'e' }; return '' + a",
            "jje",
        ),
    ]);
}

#[test]
fn a_conversion_that_never_ends_throws() {
    let codes = [
        "const s = { toString() { return '' + s } }; return '' + s",
        "const s = { valueOf() { return +s } }; return +s",
        "const a = { toString() { return '' + b } }, b = { toString() { return '' + a } }; return '' + a",
        "const e = new Error(); e.message = e; return '' + e",
        "let a = []; for (let i = 0; i < 100000; i++) a = [a]; return a.join()",
        "let a = []; for (let i = 0; i < 100000; i++) a = [a]; return a.toLocaleString()",
    ];
    check(&codes.map(|code| (code, "RangeError")));

    // With a limit on the calls that is never met, the check of the stack throws.
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            for code in codes {
                let context = &mut Context::default();
                let limits = context.runtime_limits_mut();
                limits.set_recursion_limit(1_000_000);
                limits.set_stack_size_limit(100_000_000);
                stack::set_budget(stack::DEFAULT_BUDGET);
                assert_eq!(run(code, context), "RangeError", "{code}");
                assert_eq!(
                    run("return [1, [2]].join()", context),
                    "1,2",
                    "after {code}"
                );
            }
        })
        .expect("a thread")
        .join()
        .expect("the test failed");
}

#[test]
fn arrays_that_hold_themselves() {
    check(&[
        (
            "const a = [1, 2]; a[2] = a;
             return ['' + a, a.join('-'), a.toString(), a.toLocaleString(), a + 1, a == '1,2,'].join('|')",
            "1,2,|1-2-|1,2,|1,2,|1,2,1|true",
        ),
        ("const a = []; a[0] = a; return +a", "0"),
        (
            "const a = [1], b = [2, a]; a[1] = b; return ['' + a, '' + b, a.join('-'), a.toLocaleString()].join('|')",
            "1,2,|2,1,|1-2,|1,2,",
        ),
        (
            "const a = [1]; a[1] = { toString() { return '<' + a + '>' } }; return a.join('-')",
            "1-<>",
        ),
        // `join` and `toLocaleString` see each other.
        (
            "const a = [1]; a[1] = { toLocaleString() { return '<' + a.join() + '>' } }; return a.toLocaleString()",
            "1,<>",
        ),
        (
            "const a = [1]; a[1] = { toString() { return '<' + a.toLocaleString() + '>' } }; return a.join()",
            "1,<>",
        ),
        (
            "const o = { length: 2, 0: 1, toString() { return Array.prototype.join.call(this) } }; o[1] = o;
             return ['' + o, Array.prototype.toLocaleString.call(o)].join('|')",
            "1,|1,",
        ),
        // A proxy of an array is another object.
        (
            "const a = [1], p = new Proxy(a, {}); a[1] = p; return ['' + a, '' + p].join('|')",
            "1,1,|1,",
        ),
    ]);
}

#[test]
fn what_is_no_array_inside_itself() {
    check(&[
        ("const b = [1, 2]; return '' + [b, b, [b]]", "1,2,1,2,1,2"),
        // The array is converted by its own method, which may be the script's.
        (
            "const a = [1]; a[1] = a; a.toString = () => 'x'; return a.join()",
            "1,x",
        ),
        // An error leaves nothing behind.
        (
            "const a = [1, { toString() { throw 1 } }]; try { a.join() } catch {} a[1] = 2;
             return a.join()",
            "1,2",
        ),
        (
            "const a = [1, { toLocaleString() { throw 1 } }]; try { a.toLocaleString() } catch {} a[1] = 2;
             return a.toLocaleString()",
            "1,2",
        ),
        (
            "const a = [{ toString() { return '' + this } }]; try { a.join() } catch {} a[0] = 1; return a.join()",
            "1",
        ),
    ]);
}

/// The inner call reads neither the length nor the separator.
#[test]
fn the_inner_call_does_nothing() {
    check(&[
        (
            "let n = 0; const o = { get length() { n++; return 1 } };
             o[0] = { toString() { return 'i' + Array.prototype.join.call(o) } };
             return Array.prototype.join.call(o) + n",
            "i1",
        ),
        (
            "let n = 0; const separator = { toString() { n++; return '-' } };
             const a = [1]; a[1] = { toString() { return 'i' + a.join(separator) } }; return a.join(separator) + n",
            "1-i1",
        ),
        (
            "const a = [1, 2]; return a.join({ toString() { return '<' + a + '>' } })",
            "1<>2",
        ),
    ]);
}
