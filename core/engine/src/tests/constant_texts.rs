//! A template without a value is the text that it holds, and a constant text as a property's name is that name.
//! V8 gives the same answers.

use crate::{Context, Script, Source};
use cow_utils::CowUtils;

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

/// The byte code of the script and of its functions, as text.
fn code(source: &str) -> String {
    let context = &mut Context::default();
    context.set_late_functions(false);
    let script = Script::parse(Source::from_bytes(source), None, context).expect("it is right");
    let mut found = Vec::new();
    let mut open = vec![script.codeblock(context).expect("it compiles")];
    while let Some(block) = open.pop() {
        // The source map holds columns, and they differ between two ways of writing the same code.
        let text = block.to_string();
        let end = text.find("Source Map:").unwrap_or(text.len());
        found.push(text[..end].to_owned());
        for constant in &block.constants {
            if let crate::vm::Constant::Function(function) = constant {
                open.push(function.clone());
            }
        }
    }
    // Where a function is in memory and how many were compiled before it are not part of its code.
    let text = found
        .join("\n")
        .lines()
        .filter(|line| !line.contains("Compiled Output:"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut parts = text.split("0x");
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        text.push_str(part.trim_start_matches(|c: char| c.is_ascii_hexdigit()));
    }
    text
}

/// Forms of code with `@` where a property is named: `.name`, `["name"]` and the same in backticks.
const NAMED: &[&str] = &[
    "(function (o) { return o@; })",
    "(function (o) { var x = o@; return x; })",
    "(function (o) { return o@(1); })",
    "(function (o) { o@(1); })",
    "(function (o) { o@ = 1; })",
    "(function (o) { return o@ = 1; })",
    "(function (o) { return o@ += 1; })",
    "(function (o) { return o@ ||= 1; })",
    "(function (o) { return o@++; })",
    "(function (o) { --o@; })",
    "(function (o) { return delete o@; })",
    "(function (o, v) { [o@] = v; })",
    "(function (o, v) { for (o@ of v) {} })",
    "(function (o) { return (o@)(); })",
    "(function (o) { return o?.a@; })",
    "(function (o) { return (o?.a@)(); })",
    "(function (o) { return delete o?.a@; })",
    "({ m() { return super@; } })",
    "({ m() { return super@(1); } })",
    "({ m() { super@ = 1; } })",
    "({ m() { return super@ += 1; } })",
    "({ m() { return super@++; } })",
    // The compiler knows the `length` of a new function.
    "(function () { const k = (a => a)@; return () => k ^ 3; })",
];

#[test]
fn a_constant_name_compiles_as_after_a_dot() {
    for form in NAMED {
        for name in ["name", "length", "__proto__"] {
            let dot = code(&form.cow_replace("@", &format!(".{name}")));
            for written in [
                format!("[\"{name}\"]"),
                format!("['{name}']"),
                format!("[`{name}`]"),
                format!("[(`{name}`)]"),
            ] {
                let source = form.cow_replace("@", &written);
                assert_eq!(code(&source), dot, "{source}");
            }
        }
    }
    // Names that nobody can write after a dot.
    for name in ["a b", "a-b", "", "é.", "\\n"] {
        for written in [format!("[\"{name}\"]"), format!("[`{name}`]")] {
            let code = code(&format!("(function (o) {{ return o{written}; }})"));
            assert!(code.contains("GetPropertyByName"), "{written}\n{code}");
        }
    }
}

#[test]
fn a_name_that_may_be_a_number_stays_a_key() {
    for name in [
        "0",
        "1",
        "4294967294",
        "4294967296",
        "1.5",
        "-0",
        "-1",
        "1e+21",
        "Infinity",
        "-Infinity",
        "NaN",
        "01",
    ] {
        for written in [format!("[\"{name}\"]"), format!("[`{name}`]")] {
            let code = code(&format!("(function (o) {{ return o{written}; }})"));
            assert!(code.contains("GetPropertyByValue"), "{written}\n{code}");
            assert!(!code.contains("GetPropertyByName"), "{written}\n{code}");
        }
    }
}

#[test]
fn a_template_without_a_value_compiles_as_a_text() {
    for form in [
        "@;",
        "var x = @; x;",
        "(function () { return @; })",
        "(function (f) { f(@); })",
        "(function (x) { x = @; return x; })",
        "(function (x) { while (x) { x = x === @; } })",
        "(function () { @; return 1; })",
        "(function () { @; const k = 1; return () => k ^ 3; })",
    ] {
        for text in ["", "text", "a\\n\\u0041"] {
            let quoted = code(&form.cow_replace("@", &format!("\"{text}\"")));
            let source = form.cow_replace("@", &format!("`{text}`"));
            assert_eq!(code(&source), quoted, "{source}");
        }
    }
    let plain = code("(function () { return `text`; })");
    assert!(!plain.contains("ConcatToString"), "{plain}");
    let with_a_value = code("(function (x) { return `text${x}`; })");
    assert!(with_a_value.contains("ConcatToString"), "{with_a_value}");
}

#[test]
fn values() {
    all_true(&[
        "`` === '' && `a` === 'a' && `a\\n\\u0041` === 'a\\nA' && `\\uD800`.charCodeAt(0) === 0xD800",
        "var o = { a: 1 }; o[`a`] === 1 && o['a'] === 1 && (o[`a`] = 2) === 2 && o.a === 2",
        "var o = { f() { return this === o; } }; o[`f`]() && o['f']() && (o?.['f'])()",
        "'abc'[`length`] === 3 && [1, 2]['length'] === 2 && typeof ''[`charAt`] === 'function'",
        "var o = { 'a b': 1, '': 2 }; o['a b'] === 1 && o[``] === 2",
        "var a = [7, 8]; a[`0`] === 7 && a['1'] === 8 && (a[`2`] = 9, a.length === 3 && a[2] === 9)",
        "var o = { '-0': 1, '1.5': 2, NaN: 3, Infinity: 4 };
            o['-0'] === 1 && o[`1.5`] === 2 && o['NaN'] === 3 && o[`Infinity`] === 4",
        // A typed array answers a number's text itself, also where another object with its prototype has
        // been read at the same place before.
        "Uint8Array.prototype['1.5'] = 1; Uint8Array.prototype['-0'] = 1;
            function read(o) { return [o['1.5'], o[`-0`]].join(); }
            var plain = Object.create(Uint8Array.prototype);
            read(plain) === '1,1' && read(new Uint8Array(1)) === ',' && read(plain) === '1,1'",
        "var o = {}; o['__proto__'] === Object.prototype && o[`__proto__`] === Object.prototype",
        "var p = { x: 1 }, o = {}; o[`__proto__`] = p;
            Object.getPrototypeOf(o) === p && o.x === 1 && !Object.hasOwn(o, '__proto__')",
        // In an object's literal a computed name is a property of its own, and the name itself sets the prototype.
        "var p = {}; [{ [`__proto__`]: p }, { ['__proto__']: p }].every(o =>
            Object.hasOwn(o, '__proto__') && Object.getPrototypeOf(o) === Object.prototype && o['__proto__'] === p)",
        "var p = {}, o = { __proto__: p };
            !Object.hasOwn(o, '__proto__') && Object.getPrototypeOf(o) === p && o['__proto__'] === p",
        "var o = { ['0']: 1, [`1`]: 2 }; o[0] === 1 && o['1'] === 2 && o[`0`] === 1 && Object.keys(o).join() === '0,1'",
        "var o = {}; o['0'] = 1; o[`1`] = 2; o[0] === 1 && o[1] === 2 && delete o[`0`] && !(0 in o)",
        "function tag(s) { return s; } var t = tag`a`; Array.isArray(t) && t[0] === 'a' && t.raw[0] === 'a'",
        "function tag(s) { return s.length === 1 && s[0] === undefined && s.raw[0] === '\\\\u'; } tag`\\u`",
        "var o = { a: 1 }; function tag(s) { return s[0]; } o[tag`a`] === 1",
        "var o = { a1: 1 }; o[`a${1}`] === 1",
        "function at() { return `x`; } at() === 'x' && typeof `x` === 'string' && `x` + `y` === 'xy'",
        "try { null[`a`]; false } catch (e) { e instanceof TypeError }",
        "try { undefined['a'] = 1; false } catch (e) { e instanceof TypeError }",
        "(function () { 'use strict'; try { Object.freeze({ a: 1 })[`a`] = 2; return false; }
            catch (e) { return e instanceof TypeError; } })()",
        // A directive is a text in quotes, never one in backticks.
        "(function () { `use strict`; return this !== undefined; })()",
    ]);
}
