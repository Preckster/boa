//! A `const` at the start of a function's body whose value the compiler knows is read without looking it up, and
//! every read gives what the lookup would give. V8 gives the same answers.

use crate::{Context, Script, Source};

/// Runs the scripts, each in a context of its own, and names every one that is wrong.
fn all_true(sources: &[&str]) {
    let mut wrong = Vec::new();
    for source in sources {
        match Context::default().eval(Source::from_bytes(source)) {
            Ok(value) if value.as_boolean() == Some(true) => {}
            other => wrong.push(format!("{source}\n    {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The byte code of the script's functions, as text. Each is called first, so that it is compiled.
fn code(source: &str) -> String {
    let context = &mut Context::default();
    context.set_late_functions(false);
    let script = Script::parse(Source::from_bytes(source), None, context).expect("it is right");
    let mut found = Vec::new();
    let mut open = vec![script.codeblock(context).expect("it compiles")];
    while let Some(block) = open.pop() {
        found.push(block.to_string());
        for constant in &block.constants {
            if let crate::vm::Constant::Function(function) = constant {
                open.push(function.clone());
            }
        }
    }
    found.join("\n")
}

#[test]
fn a_known_constant_is_not_looked_up() {
    let known =
        code("(function () { const k = (a => a).length + 40; return x => x ^ (3 ^ k); })()(0)");
    assert!(
        !known.contains("GetName ") && !known.contains("GetFixedName "),
        "{known}"
    );
    assert_eq!(known.matches("BitXor").count(), 1, "{known}");
    // `f()` runs before the second one has its value.
    let unknown =
        code("(function () { f(); const k = 41; function f() {} return x => x ^ (3 ^ k); })()(0)");
    assert!(unknown.contains("GetFixedName "), "{unknown}");
    assert_eq!(unknown.matches("BitXor").count(), 2, "{unknown}");
}

#[test]
fn a_switch_over_known_constants_has_a_table() {
    let source = "(function () { const k = 77; return x => { switch (x) {
        case 76 ^ k: return 'a'; case 79 ^ k: return 'b'; case 78 ^ k: return 'c'; case 73 ^ k: return 'd';
        case 72 ^ k: return 'e'; } }; })()(4)";
    assert_eq!(code(source).matches("SwitchTable").count(), 1);
}

#[test]
fn values() {
    all_true(&[
        "(function () { const k = 5; return (() => k)() === 5 && (() => k + 1)() === 6; })()",
        "(function () { const k = (a => a).length + 7; return (() => k)() === 8; })()",
        "(function () { const k = (function (a, b, ...c) {}).length; return (() => k)() === 2; })()",
        "(function () { const k = ((a, b = 1, c) => a).length; return (() => k)() === 1; })()",
        "(function () { const k = 5, l = k ^ 3, m = ~l; return (() => k + l + m)() === 4; })()",
        "(function () { const k = 2147483647; return (() => k + 1)() === 2147483648; })()",
        "(function () { const k = -2147483647; return (() => k - 2)() === -2147483649; })()",
        "(function () { const k = -1; return (() => k >>> 0)() === 4294967295; })()",
        "(function () { const k = -1; return (() => k >>> 28)() === 15 && (() => k << 33)() === -2; })()",
        "(function () { const k = -8; return (() => k >> 33)() === -4 && (() => 1 << k)() === 16777216; })()",
        "(function () { const k = 0; return Object.is((() => -k)(), -0) && Object.is((() => k)(), 0); })()",
        "(function () { const k = 0; return Object.is((() => k * -1)(), -0); })()",
        "(function () { const k = 0, m = -k; return Object.is((() => m)(), -0); })()",
        "(function () { const k = (a => a).name; return (() => k)() === ''; })()",
        "(function () { const k = (function (a) {}).prototype; return typeof (() => k)() === 'object'; })()",
        "(function () { const k = -2147483647 - 1; return (() => -k)() === 2147483648; })()",
        "(function () { const k = 5; return (() => 'a' + k)() === 'a5' && (() => k + 'a')() === '5a'; })()",
        "(function () { const k = 5; return (() => typeof k)() === 'number' && (() => ({ k }).k)() === 5; })()",
        "(function () { const k = 5; return (() => [k][0] === k && k.toString() === '5')(); })()",
        "(function* () { const k = 5; yield () => k; })().next().value() === 5",
    ]);
}

#[test]
fn a_nearer_name_wins() {
    all_true(&[
        "(function () { const k = 5; return (k => k)(6) === 6; })()",
        "(function () { const k = 5; return (() => { var k = 6; return k; })() === 6; })()",
        "(function () { const k = 5; { const k = 6; return (() => k)() === 6; } })()",
        "(function () { const k = 5; return (function k() { return typeof k; })() === 'function'; })()",
        "(function () { const k = 5; try { throw 6; } catch (k) { return (() => k)() === 6; } })()",
        "(function () { const k = 5; with ({ k: 6 }) { return (() => k)() === 6; } })()",
        "(function () { const k = 5; with ({ k: 6 }) { return (k ^ 1) === 7; } })()",
        "(function () { const k = 5; return (() => { eval('var k = 6'); return k; })() === 6; })()",
        "(function () { const k = 5; return (() => { eval('var k = 6'); return (() => k ^ 1)(); })() === 7; })()",
        "(function () { const k = 5; return eval('k ^ 1') === 4; })()",
        "(function () { const k = 5; with ({ k: 6 }) { return eval('k ^ 1') === 7; } })()",
        "(function () { const k = 5; with ({ k: 6 }) { return eval('(() => k ^ 1)()') === 7; } })()",
        "(function () { const k = 5; return (() => { eval('var k = 6'); return eval('k ^ 1'); })() === 7; })()",
        "(function () { const k = 5; return (() => { switch (6) { case k: return false; case 6: return true; } let z; })(); })()",
        "(function () { const k = 5; return (() => { switch (0) { default: try { k; } catch (e) { return e instanceof ReferenceError; } let k; } })(); })()",
        "var k = 6; (function (a = () => k) { const k = 5; return a() === 6 && (() => k)() === 5; })()",
    ]);
}

#[test]
fn a_read_before_the_value_throws() {
    let refused = |body: &str| {
        format!(
            "(function () {{ try {{ {body} }} catch (e) {{ return e instanceof ReferenceError; }} return false; }})()"
        )
    };
    let sources: Vec<String> = [
        "(function () { f(); const k = 5; function f() { return k; } })();",
        "(function () { k; const k = 5; })();",
        "(function () { const l = f(), k = 5; function f() { return k; } })();",
        "(function () { const l = 1, m = f(), k = 5; function f() { return k ^ l; } })();",
        "(function () { var x = f(); const k = 5; function f() { return k; } })();",
        "(function () { var { x = f() } = {}; const k = 5; function f() { return k; } })();",
        "(function () { class A { static x = f(); } const k = 5; function f() { return k; } })();",
        "(function () { let x = f(); const k = 5; function f() { return k; } })();",
        "(function () { { f(); } const k = 5; function f() { return k; } })();",
        "(function () { const k = k ^ 1; })();",
        "(function () { switch (1) { case 0: const k = 5; case 1: (() => k)(); } })();",
    ]
    .map(refused)
    .into();
    all_true(&sources.iter().map(String::as_str).collect::<Vec<_>>());
}

#[test]
fn it_stays_a_constant() {
    all_true(&[
        "(function () { const k = 5; try { (() => { k = 6; })(); } catch (e) { return e instanceof TypeError && k === 5; } })()",
        "(function () { const k = 5; try { (() => k++)(); } catch (e) { return e instanceof TypeError && k === 5; } })()",
        "(function () { const k = 5; return (() => delete k)() === false; })()",
        "(function () { let k = 5; const f = () => k; k = 6; return f() === 6; })()",
        "(function () { const f = (a => a), k = f.length; f; return (() => k)() === 1; })()",
    ]);
}

#[test]
fn a_switch_compares_as_before() {
    all_true(&[
        "(function () { const k = 77; const f = x => { switch (x) { case 76 ^ k: return 'a'; case 79 ^ k: return 'b';
            case 78 ^ k: return 'c'; case 73 ^ k: return 'd'; case 72 ^ k: return 'e'; default: return '-'; } };
            return [1, 2, 3, 4, 5, 6, 0, -0, 1.5, '1', NaN, null, 4.0].map(f).join('') === 'abcde-------d'; })()",
        "(function (n) { switch (n) { case '1': return false; case 1n: return false; case NaN: return false; case 1.5: return true; } })(1.5)",
        "(function (n) { switch (n) { case NaN: return false; default: return true; } })(NaN)",
        "(function (o) { switch (o) { case {}: return false; case o: return true; } })({})",
        "(function (s) { switch (s) { case 'ab': return true; } })('a' + 'b')",
        "(function (n) { switch (n) { case 0: return true; } })(-0)",
        "(function (n) { switch (n) { case 0.5 + 0.5: return true; } })(1)",
    ]);
}
