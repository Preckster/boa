use crate::{
    JsNativeErrorKind, JsValue, TestAction, js_string, native_function::NativeFunctionObject,
    object::builtins::JsRegExp, run_test_actions,
};
use boa_macros::js_str;
use indoc::indoc;

#[test]
fn constructors() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                var constructed = new RegExp("[0-9]+(\\.[0-9]+)?");
                var literal = /[0-9]+(\.[0-9]+)?/;
                var ctor_literal = new RegExp(/[0-9]+(\.[0-9]+)?/);
            "#}),
        TestAction::assert("constructed.test('1.0')"),
        TestAction::assert("literal.test('1.0')"),
        TestAction::assert("ctor_literal.test('1.0')"),
    ]);
}

#[test]
fn species() {
    run_test_actions([
        TestAction::run(indoc! {r#"
        var descriptor = Object.getOwnPropertyDescriptor(RegExp, Symbol.species);
        var accessor = descriptor.get;
        var name = Object.getOwnPropertyDescriptor(accessor, "name");
        var length = Object.getOwnPropertyDescriptor(accessor, "length");
        var thisVal = {};
        "#}),
        // length
        TestAction::assert_eq("length.value", 0),
        TestAction::assert("!length.enumerable"),
        TestAction::assert("!length.writable"),
        TestAction::assert("length.configurable"),
        // return-value
        TestAction::assert("Object.is(accessor.call(thisVal), thisVal)"),
        // symbol-species-name
        TestAction::assert_eq("name.value", js_str!("get [Symbol.species]")),
        TestAction::assert("!name.enumerable"),
        TestAction::assert("!name.writable"),
        TestAction::assert("name.configurable"),
        // symbol-species
        TestAction::assert_eq("descriptor.set", JsValue::undefined()),
        TestAction::assert_with_op("accessor", |v, _| {
            v.as_object()
                .is_some_and(|o| o.is::<NativeFunctionObject>())
        }),
        TestAction::assert("!descriptor.enumerable"),
        TestAction::assert("descriptor.configurable"),
    ]);
}

#[test]
fn flags() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                var re_gi = /test/gi;
                var re_sm = /test/sm;
                var re_u = /test/u;
            "#}),
        TestAction::assert("re_gi.global"),
        TestAction::assert("re_gi.ignoreCase"),
        TestAction::assert("!re_gi.multiline"),
        TestAction::assert("!re_gi.dotAll"),
        TestAction::assert("!re_gi.unicode"),
        TestAction::assert("!re_gi.sticky"),
        TestAction::assert_eq("re_gi.flags", js_str!("gi")),
        //
        TestAction::assert("!re_sm.global"),
        TestAction::assert("!re_sm.ignoreCase"),
        TestAction::assert("re_sm.multiline"),
        TestAction::assert("re_sm.dotAll"),
        TestAction::assert("!re_sm.unicode"),
        TestAction::assert("!re_sm.sticky"),
        TestAction::assert_eq("re_sm.flags", js_str!("ms")),
        //
        TestAction::assert("!re_u.global"),
        TestAction::assert("!re_u.ignoreCase"),
        TestAction::assert("!re_u.multiline"),
        TestAction::assert("!re_u.dotAll"),
        TestAction::assert("re_u.unicode"),
        TestAction::assert("!re_u.sticky"),
        TestAction::assert_eq("re_u.flags", js_str!("u")),
    ]);
}

#[test]
fn escape() {
    run_test_actions([
        TestAction::assert_eq(
            r"RegExp.escape('The Quick Brown Fox')",
            js_str!("\\x54he\\x20Quick\\x20Brown\\x20Fox"),
        ),
        TestAction::assert_eq(
            r"RegExp.escape('Buy it. use it. break it. fix it.')",
            js_str!("\\x42uy\\x20it\\.\\x20use\\x20it\\.\\x20break\\x20it\\.\\x20fix\\x20it\\."),
        ),
        TestAction::assert_eq(r"RegExp.escape('(*.*)')", js_str!("\\(\\*\\.\\*\\)")),
        TestAction::assert_eq(r"RegExp.escape('｡^･ｪ･^｡')", js_str!("｡\\^･ｪ･\\^｡")),
        TestAction::assert_eq(
            r"RegExp.escape('😊 *_* +_+ ... 👍')",
            js_str!("😊\\x20\\*_\\*\\x20\\+_\\+\\x20\\.\\.\\.\\x20👍"),
        ),
        TestAction::assert_eq(
            r"RegExp.escape('\\d \\D (?:)')",
            js_str!("\\\\d\\x20\\\\D\\x20\\(\\?\\x3a\\)"),
        ),
        TestAction::assert_native_error(
            "RegExp.escape(1)",
            JsNativeErrorKind::Type,
            "RegExp.escape requires a string argument",
        ),
    ]);
}

#[test]
fn last_index() {
    run_test_actions([
        TestAction::run(r"var regex = /[0-9]+(\.[0-9]+)?/g;"),
        TestAction::assert_eq("regex.lastIndex", 0),
        TestAction::assert("regex.test('1.0foo')"),
        TestAction::assert_eq("regex.lastIndex", 3),
        TestAction::assert("!regex.test('1.0foo')"),
        TestAction::assert_eq("regex.lastIndex", 0),
    ]);
}

#[test]
fn exec() {
    run_test_actions([
        TestAction::run_harness(),
        TestAction::run(indoc! {r"
                var re = /quick\s(brown).+?(jumps)/ig;
                var result = re.exec('The Quick Brown Fox Jumps Over The Lazy Dog');
            "}),
        TestAction::assert(indoc! {r#"
            arrayEquals(
                result,
                ["Quick Brown Fox Jumps", "Brown", "Jumps"]
            )
        "#}),
        TestAction::assert_eq("result.index", 4),
        TestAction::assert_eq(
            "result.input",
            js_str!("The Quick Brown Fox Jumps Over The Lazy Dog"),
        ),
    ]);
}

/// A long text that is searched again and again, by more than one regular expression and with other
/// texts in between, gives the same matches as a short one.
#[test]
fn matches_in_a_long_text() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            const long = 'x1 y22 z333 '.repeat(100);
            const other = 'x9 '.repeat(100);
            const wide = '\u4e2d1 '.repeat(100);
            let found = [], re = /([a-z])(\d+)/g, m;
            while ((m = re.exec(long))) {
                found.push(m[2] + '@' + m.index + /\d/.exec('a5')[0] + /\d/.exec(other)[0] + /\d/.exec(wide)[0]);
            }
        "#}),
        TestAction::assert_eq("found.length", 300),
        TestAction::assert_eq("found[1]", js_str!("22@3591")),
        TestAction::assert_eq("found[299]", js_str!("333@1195591")),
        TestAction::assert_eq(
            "long.replace(/\\d+/g, '').replace(/x/g, 'yy')",
            js_string!("yy y z ".repeat(100).as_str()),
        ),
    ]);
}

/// One pattern is compiled once, but each object has its own state, and flags change the meaning.
#[test]
fn one_pattern_in_many_objects() {
    run_test_actions([
        TestAction::run("const make = flags => new RegExp('a.', flags)"),
        TestAction::run("const one = make('g'), two = make('g'); one.exec('a1a2')"),
        TestAction::assert_eq("one.lastIndex", 2),
        TestAction::assert_eq("two.lastIndex", 0),
        TestAction::assert("one !== two"),
        TestAction::assert("!make('').test('A1')"),
        TestAction::assert("make('i').test('A1')"),
        TestAction::assert("!make('').test('a\\n')"),
        TestAction::assert("make('s').test('a\\n')"),
        TestAction::assert("!new RegExp('^b').test('a\\nb')"),
        TestAction::assert("new RegExp('^b', 'm').test('a\\nb')"),
        TestAction::assert_eq("make('').exec('a\\u{1f600}')[0].length", 2),
        TestAction::assert_eq("make('u').exec('a\\u{1f600}')[0].length", 3),
        TestAction::assert("make('').exec('ab').indices === undefined"),
        TestAction::assert_eq("make('d').exec('xab').indices.join()", js_str!("1,3")),
        TestAction::assert_eq(
            "/(?<n>a)(b)?/d.exec('xa').indices.groups.n.join()",
            js_str!("1,2"),
        ),
    ]);
}

#[test]
fn no_panic_on_parse_fail() {
    run_test_actions([
        TestAction::assert_native_error(
            r"var re = /]/u;",
            JsNativeErrorKind::Syntax,
            "Invalid regular expression literal: Invalid atom character at line 1, col 10",
        ),
        TestAction::assert_native_error(
            r"var re = /a{/u;",
            JsNativeErrorKind::Syntax,
            "Invalid regular expression literal: Invalid quantifier at line 1, col 10",
        ),
    ]);
}

#[test]
fn to_string() {
    run_test_actions([
        TestAction::assert_eq("(new RegExp('a+b+c')).toString()", js_str!("/a+b+c/")),
        TestAction::assert_eq("(new RegExp('bar', 'g')).toString()", js_str!("/bar/g")),
        TestAction::assert_eq(r"(new RegExp('\\n', 'g')).toString()", js_string!(r"/\n/g")),
        TestAction::assert_eq(r"/\n/g.toString()", js_string!(r"/\n/g")),
        TestAction::assert_eq(r"/,\;/.toString()", js_string!(r"/,\;/")),
    ]);
}
#[test]
fn search() {
    const ERROR: &str = "RegExp.prototype[Symbol.search] method called on incompatible value";
    run_test_actions([
        TestAction::run(indoc! {r#"
                var search = Object.getOwnPropertyDescriptor(RegExp.prototype, Symbol.search);
                var length = Object.getOwnPropertyDescriptor(search.value, 'length');
                var name = Object.getOwnPropertyDescriptor(search.value, 'name');
            "#}),
        // prop-desc
        TestAction::assert("!search.enumerable"),
        TestAction::assert("search.writable"),
        TestAction::assert("search.configurable"),
        // length
        TestAction::assert_eq("length.value", 1),
        TestAction::assert("!length.enumerable"),
        TestAction::assert("!length.writable"),
        TestAction::assert("length.configurable"),
        // name
        TestAction::assert_eq("name.value", js_str!("[Symbol.search]")),
        TestAction::assert("!name.enumerable"),
        TestAction::assert("!name.writable"),
        TestAction::assert("name.configurable"),
        // success-return-val
        TestAction::assert_eq("/a/[Symbol.search]('abc')", 0),
        TestAction::assert_eq("/b/[Symbol.search]('abc')", 1),
        TestAction::assert_eq("/c/[Symbol.search]('abc')", 2),
        // failure-return-val
        TestAction::assert_eq("/z/[Symbol.search]('a')", -1),
        // coerce-string
        TestAction::assert_eq(
            indoc! {r#"
                /ring/[Symbol.search]({
                    toString: function() {
                        return 'toString value';
                    }
                });
            "#},
            4,
        ),
        // this-val-non-obj
        TestAction::assert_native_error("search.value.call()", JsNativeErrorKind::Type, ERROR),
        TestAction::assert_native_error(
            "search.value.call(undefined)",
            JsNativeErrorKind::Type,
            ERROR,
        ),
        TestAction::assert_native_error("search.value.call(null)", JsNativeErrorKind::Type, ERROR),
        TestAction::assert_native_error("search.value.call(true)", JsNativeErrorKind::Type, ERROR),
        TestAction::assert_native_error(
            "search.value.call('string')",
            JsNativeErrorKind::Type,
            ERROR,
        ),
        TestAction::assert_native_error(
            "search.value.call(Symbol.search)",
            JsNativeErrorKind::Type,
            ERROR,
        ),
        TestAction::assert_native_error("search.value.call(86)", JsNativeErrorKind::Type, ERROR),
        // u-lastindex-advance
        TestAction::assert_eq(r"/\udf06/u[Symbol.search]('\ud834\udf06')", -1),
        TestAction::assert_eq("/a/[Symbol.search](\"a\")", 0),
        TestAction::assert_eq("/a/[Symbol.search](\"ba\")", 1),
        TestAction::assert_eq("/a/[Symbol.search](\"bb\")", -1),
        TestAction::assert_eq("/u/[Symbol.search](null)", 1),
        TestAction::assert_eq("/d/[Symbol.search](undefined)", 2),
    ]);
}

#[test]
fn regular_expression_construction_independent_of_global_reg_exp() {
    let regex = "/abc/";
    run_test_actions([
        TestAction::run(regex),
        TestAction::run("RegExp = null"),
        TestAction::run(regex),
    ]);
}

#[test]
fn regexp_no_panic_on_empty_class_quantifier() {
    // Regression test for https://github.com/boa-dev/boa/issues/2718
    // `/[]*1/u.exec()` previously caused a panic in the regress crate.
    // It should return null without panicking.
    run_test_actions([TestAction::assert_eq("/[]*1/u.exec()", JsValue::null())]);
}

#[test]
fn unicode_and_unicode_sets_flags_refuse_annex_b_patterns() {
    // Annex B allows these patterns only without `u` and `v`; `v` has the strict grammar of `u`.
    run_test_actions([
        TestAction::run(indoc! {r#"
            function throwsSyntaxError(pattern, flags) {
                try {
                    new RegExp(pattern, flags);
                } catch (e) {
                    return e instanceof SyntaxError;
                }
                return false;
            }
            var lenient = ["a{", "a{1", "a{1,", "]", "}", "\\-", "\\a", "\\c"];
            var valid = ["a\\{", "[\\-]", "a{1}", "\\p{L}"];
        "#}),
        TestAction::assert(indoc! {r#"
            ["u", "v", "ui", "vi"].every(
                (flags) => lenient.every((pattern) => throwsSyntaxError(pattern, flags))
            )
        "#}),
        // Without the flags the same patterns stay valid (Annex B).
        TestAction::assert(indoc! {r#"
            ["", "i"].every(
                (flags) => lenient.every((pattern) => !throwsSyntaxError(pattern, flags))
            )
        "#}),
        // Valid patterns stay valid with the flags, and the set notation of `v` works.
        TestAction::assert(indoc! {r#"
            ["u", "v"].every((flags) => valid.every((pattern) => !throwsSyntaxError(pattern, flags)))
                && !throwsSyntaxError("[\\p{L}--[a-z]]", "v")
                && !throwsSyntaxError("[[a-z]&&[aeiou]]", "v")
                && throwsSyntaxError("[(]", "v")
        "#}),
        // `v` folds case as `u` does: U+212A KELVIN SIGN folds to `k` under unicode case folding only.
        TestAction::assert(r"/\u212a/vi.test('k') && /\u212a/ui.test('k') && !/\u212a/i.test('k')"),
    ]);
}

#[test]
fn unicode_sets_flag_allows_two_different_signs_side_by_side() {
    // `v` reserves only the doubled signs of the standard's list (`&&`, `##` and so on).
    run_test_actions([
        TestAction::assert(r##"/[#&?]/v.test("#") && /[#&?]/v.test("&") && /[#&?]/v.test("?")"##),
        TestAction::run(indoc! {r#"
            const signs = [..."&!#$%*+,.:;<=>?@^`~"];
            const wrong = [];
            for (const x of signs) {
                for (const y of signs) {
                    // `&&` is the operator for the common part, asserted below.
                    if (x + y === "&&") continue;
                    const pattern = "^[a" + x + y + "b]$";
                    let compiled;
                    try {
                        compiled = new RegExp(pattern, "v");
                    } catch (e) {
                        if (x !== y || !(e instanceof SyntaxError)) wrong.push(pattern);
                        continue;
                    }
                    // A doubled sign must not compile; any other class matches all its members.
                    if (x === y || ![..."a" + x + y + "b"].every((c) => compiled.test(c))) {
                        wrong.push(pattern);
                    }
                }
            }
        "#}),
        TestAction::assert_eq("signs.length", 19),
        TestAction::assert_eq("wrong.join(' ')", js_str!("")),
        TestAction::assert(r#"![..."a&b"].some((c) => /^[a&&b]$/v.test(c))"#),
    ]);
}

#[test]
fn unicode_sets_flag_replaces_and_splits_whole_code_points() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            const pile = '\u{1f600}', two = '\u{1f600}\u{1f601}';
        "#}),
        TestAction::assert(
            r"JSON.stringify(('a' + pile).split(/[^b]*a/v)) === JSON.stringify(['', pile])",
        ),
        TestAction::assert(r"pile.replace(/(?:)/gv, '-') === `-${pile}-`"),
        TestAction::assert(r"two.replace(/(?:)/gvy, '-') === '-\u{1f600}-\u{1f601}-'"),
        // An empty match at the end.
        TestAction::assert(r"('a' + pile).replace(/$/gv, '-') === `a${pile}-`"),
        TestAction::assert(
            r"JSON.stringify(('a' + pile).split(/$/v)) === JSON.stringify(['a' + pile])",
        ),
        TestAction::assert(r"JSON.stringify(pile.match(/(?:)/gv)) === JSON.stringify(['', ''])"),
        // A split with a limit.
        TestAction::assert(r"JSON.stringify(two.split(/(?:)/v, 1)) === JSON.stringify([pile])"),
        TestAction::assert(
            r"JSON.stringify(('x' + two).split(/(x?)/v, 3)) === JSON.stringify(['', 'x', pile])",
        ),
    ]);
}

#[test]
fn unicode_sets_flag_split_never_asks_inside_a_surrogate_pair() {
    run_test_actions([
        // `exec` steps back from the middle of a pair, so only an `exec` of the script sees how far
        // `split` moved.
        TestAction::assert(indoc! {r#"
            const seen = [];
            class Seen extends RegExp {
                exec(s) {
                    seen.push(this.lastIndex);
                    return super.exec(s);
                }
            }
            new Seen('(?!)', 'v')[Symbol.split]('\u{1f600}\u{1f601}');
            JSON.stringify(seen) === '[0,2]'
        "#}),
    ]);
}

#[test]
fn last_index_inside_a_surrogate_pair() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function at(pattern, flags, lastIndex) {
                const re = new RegExp(pattern, flags);
                re.lastIndex = lastIndex;
                const m = re.exec('a\u{1f600}');
                return JSON.stringify([m && [m.index, m[0]], re.lastIndex]);
            }
            const whole = JSON.stringify([[1, '\u{1f600}'], 3]);
            const empty = JSON.stringify([[1, ''], 1]);
            const none = JSON.stringify([null, 0]);
        "#}),
        // With `u` or `v` the match starts where the code point starts.
        TestAction::assert(indoc! {r#"
            ['ug', 'uy', 'vg', 'vy'].every((flags) =>
                at('.', flags, 2) === whole
                && at('(?<=a)', flags, 2) === empty
                && at('\\udc00|\\ude00', flags, 2) === none
                // This ended the process.
                && at('[^b]*a', flags, 2) === none)
        "#}),
        // Half a pair is a character of its own, also with the flags.
        TestAction::assert(indoc! {r#"
            ['u', 'v'].every((flags) => ['a\udc00', '\ud800a'].every((text) => {
                const re = new RegExp('.', flags + 'y');
                re.lastIndex = 1;
                return re.exec(text)[0] === text[1];
            }))
        "#}),
        // Without them a surrogate is a character of its own.
        TestAction::assert("at('.', 'y', 2) === JSON.stringify([[2, '\\ude00'], 3])"),
        TestAction::assert(indoc! {r#"
            ['u', 'v'].every((flags) => {
                const re = new RegExp('.', flags + 'y');
                re.lastIndex = 2;
                return 'a\u{1f600}'.replace(re, '-') === 'a-' && re.lastIndex === 3;
            })
        "#}),
    ]);
}

/// Without a stack of their own the long lists overflow the 2 `MiB` of this thread.
#[test]
fn large_patterns_do_not_end_the_process() {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            run_test_actions([
                TestAction::run(indoc! {r#"
                    var nest = (open, close, n) => open.repeat(n) + 'a' + close.repeat(n);
                    var long = 'a|'.repeat(400);
                    function outcome(pattern, flags) {
                        try { return new RegExp(pattern, flags).test('a'); }
                        catch (e) { return e.name; }
                    }
                "#}),
                TestAction::assert("outcome('a|'.repeat(100000)) === true"),
                TestAction::assert("outcome('b|'.repeat(100000) + 'a', 'u') === true"),
                // A literal is parsed by the lexer, here the one of `eval`.
                TestAction::assert("eval('/' + 'a|'.repeat(100000) + '/').test('a')"),
                TestAction::assert("outcome(nest('(?:' + long, ')', 255)) === true"),
                TestAction::assert("outcome(nest('(', ')', 255)) === true"),
                TestAction::assert("outcome(nest('(?=', ')', 255)) === true"),
                TestAction::assert("outcome(nest('(?:', ')*', 255)) === true"),
                TestAction::assert("outcome(nest('(?:', ')', 100000)) === 'SyntaxError'"),
                TestAction::assert("outcome(nest('[', ']', 100000), 'v') === 'SyntaxError'"),
                TestAction::assert("outcome('a*'.repeat(100000)) !== undefined"),
                TestAction::assert("outcome('(a)'.repeat(100000)) !== undefined"),
                TestAction::assert("outcome('a{2}'.repeat(100000)) !== undefined"),
                // The most that is taken, and the stack that goes with it.
                // `|` alone collapses early; `a|` stays a list as long as it is written.
                TestAction::assert("outcome('a|'.repeat(1 << 18)) === true"),
                TestAction::assert("outcome('|'.repeat(1 << 18)) === true"),
                TestAction::assert("outcome('|'.repeat((1 << 18) + 1)) === 'SyntaxError'"),
            ]);
        })
        .unwrap()
        .join()
        .unwrap();
}

/// The optimiser of `regress` takes minutes for the longest list that is taken.
#[test]
fn long_lists_are_not_optimised() {
    let no_opt = |pattern: &str| {
        let pattern: Vec<u32> = pattern.chars().map(u32::from).collect();
        super::regress_flags(super::RegExpFlags::empty(), &pattern).no_opt
    };
    // 5,792 * 11,584 is just under the bound.
    assert!(!no_opt(&"a|".repeat(5792)));
    assert!(no_opt(&"a|".repeat(5793)));
    // Few alternatives that are long, and a long pattern without any.
    assert!(no_opt(&format!("{}|", "a".repeat(999)).repeat(300)));
    assert!(!no_opt(&"a".repeat(1 << 20)));
}

/// With the flag `y` the matcher tries one position only. It used to search the rest of the text and
/// throw a later match away, so `split` took time with the square of the length of the text.
#[test]
fn sticky_matches_only_at_last_index() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                // The match and the new lastIndex for each place where the search can begin.
                function all(re, text) {
                    let out = [];
                    for (let i = 0; i <= text.length + 1; i++) {
                        re.lastIndex = i;
                        const match = re.exec(text);
                        out.push(match ? `${match.index}:${match[0]}:${re.lastIndex}` : `-${re.lastIndex}`);
                    }
                    return out.join(' ');
                }
            "#}),
        // The text is Latin-1, then UTF-16, then UTF-16 with the flag `u`.
        TestAction::assert_eq(
            "all(/b+/y, 'abbab')",
            js_str!("-0 1:bb:3 2:b:3 -0 4:b:5 -0 -0"),
        ),
        TestAction::assert_eq(
            "all(/b+/gy, 'abbab')",
            js_str!("-0 1:bb:3 2:b:3 -0 4:b:5 -0 -0"),
        ),
        TestAction::assert_eq(
            r"all(/b+/y, '\u20acbb\u20acb')",
            js_str!("-0 1:bb:3 2:b:3 -0 4:b:5 -0 -0"),
        ),
        TestAction::assert_eq(r"all(/b/uy, '\u{1f600}b')", js_str!("-0 -0 2:b:3 -0 -0")),
        TestAction::assert_eq("all(/(?<=a)b|$/y, 'ab')", js_str!("-0 1:b:2 2::2 -0")),
        // `split` makes a sticky copy of its expression.
        TestAction::assert_eq(r"'a1b22c'.split(/\d+/).join('|')", js_str!("a|b|c")),
        TestAction::assert_eq(r"'a1b22c'.split(/(\d)/).join('|')", js_str!("a|1|b|2||2|c")),
        TestAction::assert_eq("'a, b,c'.split(/, ?/y).join('|')", js_str!("a|b|c")),
        TestAction::assert_eq("'abc'.split(/x/).join('|')", js_str!("abc")),
        TestAction::assert_eq(r"'\u{1f600}-\u{1f600}'.split(/-/u).length", 2),
    ]);
}

#[test]
fn source_escapes_what_would_end_the_literal() {
    run_test_actions([
        // A slash is escaped once, however the pattern came to be.
        TestAction::assert_eq(r"new RegExp('/').source", js_str!(r"\/")),
        TestAction::assert_eq(r"new RegExp('/').toString()", js_str!(r"/\//")),
        TestAction::assert_eq(r"/a\//.source", js_str!(r"a\/")),
        TestAction::assert_eq(r"/a\//g.toString()", js_str!(r"/a\//g")),
        TestAction::assert_eq(r"new RegExp('\\/').source", js_str!(r"\/")),
        // An escaped backslash does not escape the slash after it.
        TestAction::assert_eq(r"new RegExp('\\\\/').source", js_str!(r"\\\/")),
        TestAction::assert_eq(r"new RegExp(/a\//).source", js_str!(r"a\/")),
        TestAction::assert_eq(r"new RegExp(new RegExp('/').source).source", js_str!(r"\/")),
        // In a class a slash ends nothing.
        TestAction::assert_eq(r"/[/]/.source", js_str!("[/]")),
        TestAction::assert_eq(r"/[\/]/.toString()", js_str!(r"/[\/]/")),
        TestAction::assert_eq(r"new RegExp('[\\]/]/').source", js_str!(r"[\]/]\/")),
        TestAction::assert_eq(r"new RegExp('\\[/').source", js_str!(r"\[\/")),
        TestAction::assert_eq(r"new RegExp('[[]/').source", js_str!(r"[[]\/")),
        TestAction::assert_eq(r"new RegExp('').source", js_str!("(?:)")),
        TestAction::assert_eq(r"new RegExp('').toString()", js_str!("/(?:)/")),
    ]);
}

#[test]
fn source_has_no_line_terminators() {
    run_test_actions([
        TestAction::assert_eq(r"new RegExp('\n').source", js_str!(r"\n")),
        TestAction::assert_eq(r"new RegExp('\r').source", js_str!(r"\r")),
        TestAction::assert_eq(r"new RegExp('\u2028').source", js_str!(r"\u2028")),
        TestAction::assert_eq(r"new RegExp('[\u2029]').source", js_str!(r"[\u2029]")),
        TestAction::assert_eq(r"new RegExp('\\\n').source", js_str!(r"\n")),
        TestAction::assert_eq(r"new RegExp('\\\u2028').toString()", js_str!(r"/\u2028/")),
        TestAction::assert_eq(r"new RegExp('\\\\\n').source", js_str!(r"\\\n")),
        TestAction::assert("new RegExp(new RegExp('\\\\\\n').source).test('\\n')"),
    ]);
}

#[test]
fn legacy_static_properties() {
    run_test_actions([
        // Before any match they are all empty.
        TestAction::assert("RegExp.$1 === '' && RegExp.lastMatch === '' && RegExp.input === ''"),
        TestAction::run("/(\\d+)-(\\d+)?x/.exec('ab 12-x cd')"),
        TestAction::assert_eq(
            "[RegExp.$1, RegExp.$2, RegExp.$3, RegExp.lastParen].join('|')",
            js_str!("12|||"),
        ),
        TestAction::assert_eq(
            "[RegExp.lastMatch, RegExp['$&'], RegExp.leftContext, RegExp['$`']].join('|')",
            js_str!("12-x|12-x|ab |ab "),
        ),
        TestAction::assert_eq(
            "[RegExp.rightContext, RegExp[\"$'\"], RegExp.input, RegExp.$_].join('|')",
            js_str!(" cd| cd|ab 12-x cd|ab 12-x cd"),
        ),
        // A search that finds nothing leaves them.
        TestAction::run("/z/.test('abc')"),
        TestAction::assert_eq("RegExp.$1", js_str!("12")),
        // `input` can be set, and only it changes.
        TestAction::run("RegExp.$_ = 5"),
        TestAction::assert_eq(
            "[RegExp.input, RegExp.lastMatch, RegExp.rightContext].join('|')",
            js_str!("5|12-x| cd"),
        ),
        // The last group is not one of the nine; the methods of strings count too.
        TestAction::run("'abcdefghijk'.replace(/(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)/, '')"),
        TestAction::assert_eq(
            "[RegExp.$9, RegExp.lastParen, RegExp['$+']].join('|')",
            js_str!("i|j|j"),
        ),
        // A match by an object of a subclass counts, as in other browsers.
        TestAction::run("new (class extends RegExp {})('q(r)').exec('pqr')"),
        TestAction::assert_eq("RegExp.$1", js_str!("r")),
        // Only `RegExp` itself may be asked.
        TestAction::assert_native_error(
            "Object.getOwnPropertyDescriptor(RegExp, '$1').get.call({})",
            JsNativeErrorKind::Type,
            "this is a property of the RegExp constructor alone",
        ),
        TestAction::assert_native_error(
            "(class extends RegExp {}).input = ''",
            JsNativeErrorKind::Type,
            "this is a property of the RegExp constructor alone",
        ),
    ]);
}

#[test]
fn a_match_of_the_host_leaves_the_legacy_statics() {
    run_test_actions([
        TestAction::run("/(x)/.exec('ax')"),
        TestAction::inspect_context(|context| {
            let regexp = JsRegExp::new(js_string!("(y)"), js_string!(""), context).unwrap();
            let found = regexp.exec_without_statics(js_string!("by"), context);
            assert!(found.unwrap().is_some());
        }),
        TestAction::assert_eq(
            "[RegExp.$1, RegExp.leftContext, RegExp.input].join('|')",
            js_str!("x|a|ax"),
        ),
    ]);
}

#[test]
fn nested_repetitions_do_not_hang_in_a_text_of_16_bits() {
    run_test_actions([
        TestAction::run("var text = 'A'.repeat(5000).toLowerCase() + '!';"),
        TestAction::assert("!/^(?:a+)+$/.test(text)"),
        TestAction::assert("!/(?:a+)+b/.test(('a'.repeat(5000) + '\\u0100').slice(0, -1))"),
        // Every match of the loop is found in the same narrow copy.
        TestAction::assert_eq(
            "('aab-'.repeat(200) + '\\u0100').slice(0, -1).match(/(?:a+)+b/g).length",
            200,
        ),
    ]);
}

#[test]
fn a_long_everyday_text_is_searched_in_linear_time() {
    run_test_actions([
        TestAction::run("var text = 'ab'.repeat(500000) + '!';"),
        TestAction::assert("!/^(?:\\w+\\s?)+$/.test(text)"),
    ]);
}

#[test]
fn nested_repetitions_do_not_hang() {
    run_test_actions([
        TestAction::run("var text = 'a'.repeat(5000);"),
        TestAction::assert("!/(?:a+)+b/.test(text)"),
        TestAction::assert("!/^(?:a+)+$/.test(text + '!')"),
        // `split` searches with the `y` flag.
        TestAction::assert_eq("(text + '!').split(/(?:a+)+b/).length", 1),
        TestAction::assert_eq("'xaab-ab'.split(/(?:a+)+b/).join()", js_str!("x,-,")),
        TestAction::assert_eq(
            "var re = /(?:a+)+(b)/g; re.exec('xaab-ab'); re.exec('xaab-ab').index + RegExp.$1",
            js_str!("5b"),
        ),
    ]);
}
