//! Deeply nested script and data end in an error that can be caught, never in a stack overflow.
//!
//! Every test runs on a thread of 2 `MiB`: an overflow ends the whole test process.
#![allow(unused_crate_dependencies)]

use std::{cell::RefCell, rc::Rc};

use boa_engine::{
    Context, JsResult, JsValue, Module, NativeFunction, Script, Source,
    ast::{
        scope::Scope,
        stack,
        visitor::{VisitWith, Visitor},
    },
    builtins::promise::PromiseState,
    gc as boa_gc,
    interner::Interner,
    js_string,
    module::MapModuleLoader,
};

const DEEP: usize = 100_000;

fn on_a_small_thread(test: impl FnOnce() + Send + 'static) {
    on_a_thread(2 * 1024 * 1024, test);
}

/// A thread that has just the room which parsing and compiling ask for at their start, so that they
/// begin on it and not on a new piece of stack: what is deep in them has only the checks inside.
fn on_a_thread_without_a_new_piece(test: impl FnOnce() + Send + 'static) {
    let room = if cfg!(debug_assertions) { 6 } else { 2 };
    on_a_thread(room * 1024 * 1024 + 512 * 1024, test);
}

fn on_a_thread(stack_size: usize, test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(stack_size)
        .spawn(test)
        .expect("thread")
        .join()
        .expect("the test failed");
}

fn eval(context: &mut Context, source: &str) -> Result<JsValue, String> {
    context
        .eval(Source::from_bytes(source))
        .map_err(|error| error.to_string())
}

/// The name of the error that `code` throws to a `catch` of the script, or `ran`.
fn caught(code: &str) -> String {
    let mut context = Context::default();
    let source = format!("try {{ {code}; 'ran' }} catch (e) {{ e.name }}");
    let value = eval(&mut context, &source).expect("the script catches the error");
    let text = value.as_string().expect("a string").to_std_string_escaped();
    // The context still works.
    assert_eq!(
        eval(&mut context, "[1,[2]].flat().join()+1").map(|v| v.display().to_string()),
        Ok("\"1,21\"".into())
    );
    text
}

/// JavaScript that makes the text of `open` n times, `middle`, `close` n times.
fn nest_source(open: &str, middle: &str, close: &str, n: usize) -> String {
    format!("eval('{open}'.repeat({n}) + '{middle}' + '{close}'.repeat({n}))")
}

macro_rules! throws {
    ($($test:ident: $error:literal, $code:expr;)*) => {$(
        #[test]
        fn $test() {
            on_a_small_thread(|| assert_eq!(caught(&$code), $error));
        }
    )*};
}

/// `bind` puts "bound " in front of the name, so 100,000 of them without this take 30 GB.
const BIND: &str = "{ var g = f.bind(); Object.defineProperty(g, 'name', { value: '' }); f = g; }";

/// The nest of `[` is small enough to build in the script, so that `a` is data and not source.
fn with_nested_array(then: &str) -> String {
    format!("var a = []; for (var i = 0; i < {DEEP}; i++) a = [a]; {then}")
}

throws! {
    brackets: "SyntaxError", nest_source("[", "", "]", DEEP);
    parentheses: "SyntaxError", nest_source("(", "1", ")", DEEP);
    sum_of_terms: "SyntaxError", format!("eval('1+'.repeat({DEEP}) + '1')");
    stringify: "RangeError", with_nested_array("JSON.stringify(a)");
    flat: "RangeError", with_nested_array("a.flat(Infinity)");
    string_of_array: "RangeError", with_nested_array("String(a)");
    // The reviver of the first element replaces the second, which the walk has not reached.
    reviver_makes_the_value_deep: "RangeError", with_nested_array(
        "JSON.parse('[1,2]', function (k, v) { if (k === '0') this[1] = a; return v })");
    reviver_makes_a_cycle: "RangeError", String::from(
        "JSON.parse('[1,2]', function (k, v) { if (k === '0') this[1] = this; return v })");

    objects: "SyntaxError", nest_source("({a:", "1", "})", DEEP);
    blocks: "SyntaxError", nest_source("{", "", "}", DEEP);
    functions: "SyntaxError", nest_source("function f(){", "", "}", DEEP);
    ifs: "SyntaxError", nest_source("if(1)", ";", "", DEEP);
    unary: "SyntaxError", nest_source("-", " 1", "", DEEP);
    exponents: "SyntaxError", nest_source("2**", "1", "", DEEP);
    conditionals: "SyntaxError", nest_source("a?", "1", ":1", DEEP);
    assignments: "SyntaxError", nest_source("a=", "1", "", DEEP);
    arrows: "SyntaxError", nest_source("x=>", "1", "", DEEP);
    new_of_new: "SyntaxError", nest_source("new ", "a", "", DEEP);
    array_patterns: "SyntaxError", format!("eval('var ' + '['.repeat({DEEP}) + 'a' + ']'.repeat({DEEP}) + '=[]')");
    object_patterns: "SyntaxError", format!("eval('var ' + '{{a:'.repeat({DEEP}) + 'b' + '}}'.repeat({DEEP}) + '={{}}')");
    member_chain: "SyntaxError", format!("eval('a' + '.a'.repeat({DEEP}))");
    index_chain: "SyntaxError", format!("eval('a' + '[0]'.repeat({DEEP}))");
    call_chain: "SyntaxError", format!("eval('a' + '()'.repeat({DEEP}))");
    and_chain: "SyntaxError", format!("eval('1&&'.repeat({DEEP}) + '1')");
    or_chain: "SyntaxError", format!("eval('1||'.repeat({DEEP}) + '1')");
    coalesce_chain: "SyntaxError", format!("eval('1??'.repeat({DEEP}) + '1')");
    relational_chain: "SyntaxError", format!("eval('1<'.repeat({DEEP}) + '1')");
    function_constructor: "SyntaxError", format!("Function('('.repeat({DEEP}) + '1' + ')'.repeat({DEEP}))");
    // Chains inside nesting add up: each is short of the limit on its own.
    chains_in_parentheses: "SyntaxError",
        String::from("var s = '1'; for (var i = 0; i < 20; i++) s = '(' + s + '+1'.repeat(1000) + ')'; eval(s)");

    to_json_that_recurses: "RangeError", String::from("var o = { toJSON() { return JSON.stringify(o) } }; JSON.stringify(o)");
    getter_that_recurses: "RangeError", String::from("var o = { get a() { return this.a } }; o.a");
    constructor_that_recurses: "RangeError", String::from("function F() { Reflect.construct(F, []) } F()");
    proxy_trap_that_recurses: "RangeError", String::from("var p = new Proxy({}, { get() { return p.a } }); p.a");
    instanceof_of_bound_functions: "RangeError", format!("var f = function() {{}}; for (var i = 0; i < {DEEP}; i++) {BIND} ({{}}) instanceof f");
    regular_expression_groups: "SyntaxError", format!("new RegExp('('.repeat({DEEP}) + ')'.repeat({DEEP}))");
    // Without a reviver `JSON.parse` keeps its nesting on a stack of its own: any depth runs.
    json_parse: "ran", format!("JSON.parse('['.repeat({DEEP}) + ']'.repeat({DEEP}))");
    // With one the text is checked first, and that check stops at 128 levels.
    json_parse_with_reviver: "SyntaxError", format!("JSON.parse('['.repeat({DEEP}) + ']'.repeat({DEEP}), (k, v) => v)");
    news_of_proxies: "RangeError", format!("var f = function() {{}}; for (var i = 0; i < {DEEP}; i++) f = new Proxy(f, {{}}); new f()");
    class_heritages: "SyntaxError", format!(
        "eval('(' + 'class extends '.repeat({DEEP}) + 'Object' + ' {{}}'.repeat({DEEP}) + ')')");
    class_declaration_heritages: "SyntaxError", format!(
        "eval('class A extends ' + 'class extends '.repeat({DEEP}) + 'Object' + ' {{}}'.repeat({DEEP}) + ' {{}}')");
    chain_of_typed_arrays: "RangeError", format!(
        // Grown at the far end: the check for a cycle walks what is put under it.
        "var o = new Uint8Array(1), last = o; for (var i = 0; i < {DEEP}; i++) {{ var next = new Uint8Array(1); Object.setPrototypeOf(last, next); last = next }} o.zz");
    delegating_generators: "RangeError", format!(
        "function* g(n) {{ if (n) yield* g(n - 1); else yield 1 }} g({DEEP}).next()");
    proxies_of_proxies: "RangeError", format!("var p = {{}}; for (var i = 0; i < {DEEP}; i++) p = new Proxy(p, {{}}); p.a");
}

/// What the parser accepts is compiled, run and dropped on the same thread.
#[test]
fn accepted_nests_and_chains_run() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        for source in [
            nest_source("(", "1", ")", 300),
            nest_source("[", "", "]", 300),
            nest_source("({a:", "1", "})", 300),
            nest_source("if(1)", ";", "", 300),
            format!("eval('1+'.repeat({}) + '1')", stack::MAX_TREE_DEPTH - 10),
            format!(
                "eval('var x = {{}}; x.a = x; x' + '.a'.repeat({}))",
                stack::MAX_TREE_DEPTH - 10
            ),
        ] {
            if let Err(error) = eval(&mut context, &source) {
                panic!("{source}: {error}");
            }
        }
    });
}

/// A list of expressions is not a deep tree: minified scripts hold lists of many thousands.
#[test]
fn long_comma_lists_run() {
    on_a_small_thread(|| {
        // As the exports of a module are written, in a function that is parsed when it is first
        // called. The items run once each, from left to right.
        let list = "o.n = o.n * 3 % 1000003 + 1,".repeat(DEEP);
        let mut expected = 0_usize;
        for _ in 0..DEEP {
            expected = expected * 3 % 1_000_003 + 1;
        }
        assert_eq!(
            value_of(&format!(
                "function f(o) {{ return {list} o.n }} f({{ n: 0 }})"
            )),
            expected.to_string()
        );
        assert_eq!(value_of(&format!("eval('1,'.repeat({DEEP}) + '2')")), "2");
        // The parameters of an arrow function are read from such a list.
        assert_eq!(
            value_of(
                "((a, b, c, d, e, f, g) => [a, b, c, d, e, f, g].join(''))(1, 2, 3, 4, 5, 6, 7)"
            ),
            "\"1234567\""
        );
        // The last item can still be what is called, without a `this`.
        assert_eq!(
            value_of("var o = { f() { 'use strict'; return typeof this } }; (1, 2, 3, o.f)()"),
            "\"undefined\""
        );
    });
}

/// The levels of a long list count with those of what is in it.
#[test]
fn a_comma_list_of_deep_items_counts_its_own_levels() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        // The 31 links of the chain that a list begins with still fit above this item.
        let item = "1+".repeat(stack::MAX_TREE_DEPTH - 40) + "1";
        if let Err(error) = eval(&mut context, &format!("{item}, 2")) {
            panic!("two items: {error}");
        }
        let error = eval(&mut context, &format!("{item}{}", ",1".repeat(1 << 16)))
            .expect_err("more levels than the limit");
        assert!(error.contains("too much recursion"), "{error}");
    });
}

/// Nests of data that are dropped, collected and printed without recursion.
#[test]
fn deep_data_is_collected() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        let source = with_nested_array(
            "a = null; var o = {}; for (var i = 0; i < 100000; i++) o = {o}; o = null;",
        );
        assert!(eval(&mut context, &source).is_ok());
        boa_gc::force_collect();
        // A function that holds deeply nested functions has the text of the source.
        let text = eval(
            &mut context,
            "eval('(function(){' + 'function f(){'.repeat(500) + '}'.repeat(500) + '})').toString().length",
        );
        assert!(text.is_ok(), "{text:?}");
    });
}

/// A call through bound functions and proxies without traps is a loop, not a recursion.
#[test]
fn calls_through_wrappers_run() {
    on_a_small_thread(|| {
        for wrap in [BIND, "f = new Proxy(f, {});"] {
            let source =
                format!("var f = function() {{}}; for (var i = 0; i < {DEEP}; i++) {wrap} f()");
            assert_eq!(caught(&source), "ran", "{source}");
        }
        let source =
            format!("var f = function() {{}}; for (var i = 0; i < {DEEP}; i++) {BIND} new f()");
        assert_eq!(caught(&source), "ran", "{source}");
    });
}

/// Where the parser and the compiler copy a part of the tree, the copy has room.
#[test]
fn deep_parts_of_the_tree_are_copied() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        let chain = format!("'+1'.repeat({})", stack::MAX_TREE_DEPTH - 20);
        for (before, after) in [
            ("((1", "))"),
            ("(((x) => x)(1", "))"),
            ("var f = (a = 1", ") => a; f()"),
            ("var f = (b, {a} = 1", ") => a; f(1)"),
            ("var f = ({a = 1", "}) => a; f({})"),
            ("var a; ({a = 1", "} = {}); a"),
            ("var b; [b = 1", "] = []; b"),
            ("class C { constructor(a = 1", ") {} } new C()"),
            ("var x; for ((((x))) of [1", "]) {}"),
        ] {
            let source = format!("eval('{before}' + {chain} + '{after}')");
            if let Err(error) = eval(&mut context, &source) {
                panic!("{source}: {error}");
            }
        }
        // A list of parameters is a chain of commas.
        let parameters = "eval('var f = (' + Array.from({ length: 9000 }, (_, i) => 'p' + i).join() + ') => 1; f()')";
        eval(&mut context, parameters).expect("many parameters");
    });
}

/// A script that is not `eval`ed is analyzed and compiled on the thread's own stack.
#[test]
fn deep_scripts_are_compiled() {
    on_a_small_thread(compile_deep_scripts);
}

/// As above, where no new piece of stack is taken before the analysis and the compiler.
#[test]
fn deep_scripts_are_compiled_without_a_new_piece() {
    on_a_thread_without_a_new_piece(compile_deep_scripts);
}

fn compile_deep_scripts() {
    // Parsing an array or object that turns out to be a pattern takes more than the default
    // budget at these depths. This test is about what comes after the parser.
    stack::set_budget(4 * stack::DEFAULT_BUDGET);
    let n = stack::MAX_TREE_DEPTH - 20;
    // A level of these counts twice or more towards the limit of the parser.
    let half = stack::MAX_TREE_DEPTH / 3;
    let quarter = stack::MAX_TREE_DEPTH / 5;
    let mut failed = Vec::new();
    for source in [
        "1+".repeat(n) + "1",
        "!".repeat(n) + "1",
        "var a = {}; a.a = a; a".to_string() + &".a".repeat(n),
        // The copy of the parameters and of what is in them.
        "var f = (a = function () { ".to_string() + &"if(1)".repeat(n - 10) + "; }) => a; f()",
        "var f = (a = 1".to_string() + &"+1".repeat(n - 10) + ") => a; f()",
        "if(1)".repeat(n) + ";",
        "if(1)".repeat(n) + "1",
        "{".repeat(half) + &"}".repeat(half),
        "function g(".to_string() + &"[".repeat(half) + "a" + &"]".repeat(half) + "){}",
        "var g = (".to_string() + &"[".repeat(half) + "a" + &"]".repeat(half) + ") => 1",
        "var a; if (0) ".to_string() + &"[".repeat(half) + "a" + &"]".repeat(half) + " = 0",
        "var b; if (0) (".to_string() + &"{a:".repeat(half) + "b" + &"}".repeat(half) + " = 0)",
        "function f(){".repeat(half) + &"}".repeat(half),
        // Not run: each static block is a call, and calls have a limit of their own.
        "if (0) { ".to_string()
            + &"class A { static { ".repeat(quarter)
            + &"} }".repeat(quarter)
            + " }",
    ] {
        let mut context = Context::default();
        if let Err(error) = eval(&mut context, &source) {
            failed.push(format!("{}...: {error}", &source[..20]));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// `eval` and `Function` drop the tree of what they ran, also when called deep in a recursion,
/// wherever in its piece of stack that is.
#[test]
fn deep_trees_are_dropped_deep_in_a_recursion() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        context.runtime_limits_mut().set_recursion_limit(10_000);
        for call in ["eval(chain)", "Function('return ' + chain)"] {
            // Every level of the getter is a level of native recursion.
            let source = format!(
                "var chain = '1+'.repeat({n}) + '1';
                 var o = {{ n: 0, get a() {{ return this.n-- > 0 ? this.a : {call} }} }};
                 for (var depth = 0; depth < 600; depth += 3) {{ o.n = depth; o.a }}",
                n = stack::MAX_TREE_DEPTH - 20
            );
            if let Err(error) = eval(&mut context, &source) {
                panic!("{call}: {error}");
            }
        }
    });
}

/// A page reads a property of an object whose prototype is a proxy of that object, to see which
/// error comes, and does so again and again. The read never ends by itself, so what each one costs
/// is the number of levels that the limit allows: the getter of the handler counts them.
#[test]
fn a_prototype_cycle_through_a_proxy_ends_soon() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        let read = "var levels = 0;
            var o = {};
            Object.setPrototypeOf(o, new Proxy(o, { get get() { levels++; } }));
            var name; try { o.missing } catch (e) { name = e.name }
            name + ' ' + (levels > 1000) + ' ' + (levels <= 10000)";
        let value = eval(&mut context, read).expect("the script catches the error");
        assert_eq!(value.display().to_string(), "\"RangeError true true\"");
    });
}

/// An embedder that allows more levels of script than the stack holds gets an error too.
#[test]
fn native_recursion_past_a_high_limit_throws() {
    on_a_small_thread(|| {
        for code in [
            "function F() { Reflect.construct(F, []) } F()",
            "var o = { get a() { return this.a } }; o.a",
        ] {
            let mut context = Context::default();
            context.runtime_limits_mut().set_recursion_limit(1_000_000);
            context
                .runtime_limits_mut()
                .set_stack_size_limit(100_000_000);
            stack::set_budget(stack::DEFAULT_BUDGET);
            let source = format!("try {{ {code} }} catch (e) {{ e.name }}");
            let name = eval(&mut context, &source).expect("caught");
            assert_eq!(name.display().to_string(), "\"RangeError\"", "{code}");
        }
    });
}

/// A function that is parsed when it is first called: that call, and the drop of what was kept for
/// it, may be deep in a recursion. The check that finds such functions knows only the grammar with
/// annex B, so without the feature `annex-b` nothing is late.
///
/// This shows that both work with little stack left. The room of the late compile has a test of
/// its own, `probe_late_compile_with_little_left`.
#[cfg(feature = "annex-b")]
#[test]
fn late_functions_are_compiled_and_dropped_deep_in_a_recursion() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        context.set_late_functions(true);
        context
            .register_global_callable(
                js_string!("gc"),
                0,
                NativeFunction::from_copy_closure(|_, _, _| {
                    boa_gc::force_collect();
                    Ok(JsValue::undefined())
                }),
            )
            .expect("a global");
        context
            .register_global_callable(
                js_string!("deep"),
                1,
                NativeFunction::from_copy_closure(|_, args, context| {
                    let f = args.first().and_then(JsValue::as_callable);
                    let f = f.expect("a function");
                    // More than the checks of a recursion keep free.
                    let left = if cfg!(debug_assertions) {
                        1152 * 1024
                    } else {
                        512 * 1024
                    };
                    with_little_left(left, &mut || f.call(&JsValue::undefined(), &[], context))
                }),
            )
            .expect("a global");
        let chain = "1+".repeat(stack::MAX_TREE_DEPTH - 20) + "1";
        // Each in a script of its own: a script holds its functions, and `gc` is to free them.
        for source in [
            // Compiled when little is left.
            format!("var g = function (p = {chain}) {{ return {chain} }}"),
            "deep(g)".into(),
            // Never called, so that the parameters are still kept when it is freed.
            format!("g = function (p = {chain}) {{ return 1 }}"),
            "g = null; deep(gc)".into(),
        ] {
            if let Err(error) = eval(&mut context, &source) {
                panic!("{error}");
            }
        }
    });
}

/// The same parts of the tree with deeply nested statements in them.
#[test]
fn deep_statements_are_copied() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        let body = "if(1)".repeat(stack::MAX_TREE_DEPTH - 30) + ";";
        let source = format!("var f = (a = function () {{ {body} }}) => a; f()");
        if let Err(error) = eval(&mut context, &source) {
            panic!("{error}");
        }
    });
}

/// Many chains side by side are not one deep chain.
#[test]
fn siblings_do_not_add_up() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        let source = "eval('var a = 1; [' + '1+1+1+1+1+1+1+1+1+1,'.repeat(3000) + '];' + 'a+a+a+a+a+a+a+a+a+a;'.repeat(3000))";
        assert!(eval(&mut context, source).is_ok());
    });
}

/// What the script of `source` gives, where it must run.
fn value_of(source: &str) -> String {
    let mut context = Context::default();
    eval(&mut context, source)
        .unwrap_or_else(|error| panic!("{source}: {error}"))
        .display()
        .to_string()
}

/// Chains that are walked by loops: any length gives the right answer.
#[test]
fn long_chains_are_walked() {
    on_a_small_thread(|| {
        let chain = format!(
            "var end = {{ here: 1 }}; var o = end; for (var i = 0; i < {DEEP}; i++) o = Object.create(o);"
        );
        for (then, expected) in [
            (
                "[o.here, o.zz, 'here' in o, 'zz' in o].join()",
                "\"1,,true,false\"",
            ),
            (
                "o.zz = 2; [o.zz, end.zz, Object.hasOwn(o, 'zz')].join()",
                "\"2,,true\"",
            ),
            (
                "var r; with (o) { r = [here, typeof zz].join() } r",
                "\"1,undefined\"",
            ),
            (
                "Object.defineProperty(end, 'g', { get() { return this === o }, set(v) { this.s = v } }); o.g = 3; [o.g, o.s].join()",
                "\"true,3\"",
            ),
            (
                "Object.defineProperty(end, 'ro', { value: 1 }); o.ro = 3; o.ro",
                "1",
            ),
        ] {
            assert_eq!(value_of(&format!("{chain} {then}")), expected, "{then}");
        }

        let proxies =
            format!("var p = []; for (var i = 0; i < {DEEP}; i++) p = new Proxy(p, {{}});");
        assert_eq!(value_of(&format!("{proxies} Array.isArray(p)")), "true");
        // `toString` goes on to read `@@toStringTag` through the proxies, which has a limit.
        assert_eq!(
            caught(&format!("{proxies} Object.prototype.toString.call(p)")),
            "RangeError"
        );
        assert_eq!(
            caught(&format!(
                "var r = Proxy.revocable([], {{}}); var p = r.proxy; for (var i = 0; i < {DEEP}; i++) p = new Proxy(p, {{}}); r.revoke(); Array.isArray(p)"
            )),
            "TypeError"
        );

        let bound = format!("var f = function () {{}}; for (var i = 0; i < {DEEP}; i++) {BIND}");
        assert_eq!(
            value_of(&format!("{bound} typeof Reflect.construct(Date, [], f)")),
            "\"object\""
        );
        assert_eq!(
            caught(&format!(
                "var r = Proxy.revocable(function () {{}}, {{}}); var f = r.proxy; for (var i = 0; i < {DEEP}; i++) {BIND} r.revoke(); Reflect.construct(Date, [], f)"
            )),
            "TypeError"
        );
    });
}

fn without_limits_on_levels(context: &mut Context) {
    context.runtime_limits_mut().set_recursion_limit(1_000_000);
    context
        .runtime_limits_mut()
        .set_stack_size_limit(100_000_000);
}

/// Generators that delegate to each other, past what the stack holds: an error, and the engine goes
/// on.
#[test]
fn delegation_past_a_high_limit_throws() {
    on_a_small_thread(|| {
        for code in [
            "function* g(n) { if (n) yield* g(n - 1); else yield 1 } g(100000).next()",
            "async function* g(n) { if (n) yield* g(n - 1); else yield 1 } g(100000).next().catch(e => { out = e.name })",
        ] {
            let mut context = Context::default();
            without_limits_on_levels(&mut context);
            let source = format!("var out = 'none'; try {{ {code} }} catch (e) {{ out = e.name }}");
            eval(&mut context, &source).expect("caught");
            context.run_jobs().expect("jobs");
            let out = eval(&mut context, "out").expect("out");
            assert_eq!(out.display().to_string(), "\"RangeError\"", "{code}");
        }
    });
}

thread_local! {
    static PARSED: RefCell<Option<Script>> = const { RefCell::new(None) };
    static MODULE: RefCell<Option<Module>> = const { RefCell::new(None) };
}

/// A sum whose tree is nearly as deep as the parser accepts.
fn long_sum() -> String {
    "1+".repeat(9_899) + "1"
}

/// Runs `deepest` in the `catch` of a recursion that has used up the thread's stack, with no budget
/// for more, so that only what takes room without asking the budget still runs.
fn at_the_end_of_the_stack(context: &mut Context, deepest: &str) -> String {
    without_limits_on_levels(context);
    stack::set_budget(0);
    let source = format!(
        "var out, done = false;
         var o = {{ get a() {{
             try {{ return this.a }} catch (e) {{
                 if (done) throw e;
                 done = true;
                 try {{ out = String({deepest}) }} catch (e) {{ out = e.name }}
             }}
         }} }};
         o.a; out"
    );
    let out = eval(context, &source).expect("the script catches");
    stack::set_budget(stack::DEFAULT_BUDGET);
    out.as_string().expect("a string").to_std_string_escaped()
}

fn context_with(
    context: &mut Context,
    name: &str,
    probe: fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>,
) {
    context
        .register_global_callable(name.into(), 0, NativeFunction::from_fn_ptr(probe))
        .expect("global");
}

/// A parsed script that never ran is dropped by the collector with room, wherever it runs.
#[test]
fn kept_scripts_are_dropped_at_the_end_of_the_stack() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        context_with(&mut context, "dropScript", |_, _, context| {
            drop(Script::parse(
                Source::from_bytes(&long_sum()),
                None,
                context,
            )?);
            boa_gc::force_collect();
            Ok(js_string!("dropped").into())
        });
        assert_eq!(
            at_the_end_of_the_stack(&mut context, "dropScript()"),
            "dropped"
        );
    });
}

/// Compiling a script gives its tree up, with room.
#[test]
fn scripts_are_run_at_the_end_of_the_stack() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        context_with(&mut context, "runScript", |_, _, context| {
            Script::parse(Source::from_bytes(&long_sum()), None, context)?.evaluate(context)
        });
        assert_eq!(at_the_end_of_the_stack(&mut context, "runScript()"), "9900");
    });
}

/// A module that failed to link keeps its tree, which the collector drops with room.
#[test]
fn kept_modules_are_dropped_at_the_end_of_the_stack() {
    on_a_small_thread(|| {
        let loader = Rc::new(MapModuleLoader::new());
        let mut context = Context::builder()
            .module_loader(loader.clone())
            .build()
            .expect("context");
        let dependency = Module::parse(
            Source::from_bytes("export const y = 1;"),
            None,
            &mut context,
        )
        .expect("dependency");
        loader.insert("dependency", dependency);
        let source = format!("import {{ x }} from 'dependency'; {};", long_sum());
        let module =
            Module::parse(Source::from_bytes(&source), None, &mut context).expect("module");
        let linked = module.load_link_evaluate(&mut context);
        context.run_jobs().expect("jobs");
        assert!(matches!(linked.state(), PromiseState::Rejected(_)));
        MODULE.set(Some(module));
        context_with(&mut context, "dropModule", |_, _, _| {
            drop(MODULE.take().expect("a module"));
            boa_gc::force_collect();
            Ok(js_string!("dropped").into())
        });
        assert_eq!(
            at_the_end_of_the_stack(&mut context, "dropModule()"),
            "dropped"
        );
    });
}

/// `eval` and `Function` take room for their tree whatever the budget says.
#[test]
fn eval_and_function_take_room_at_the_end_of_the_stack() {
    on_a_small_thread(|| {
        for deepest in ["(0, eval)(chain)", "Function('return ' + chain)()"] {
            let mut context = Context::default();
            let chain = format!("var chain = '{}';", long_sum());
            eval(&mut context, &chain).expect("chain");
            assert_eq!(
                at_the_end_of_the_stack(&mut context, deepest),
                "9900",
                "{deepest}"
            );
        }
    });
}

/// A tree parsed earlier is compiled where the stack is used up: the compiler and the visitors that
/// it uses take room themselves.
fn compiled_at_the_end_of_the_stack(source: String) {
    on_a_small_thread(move || {
        let mut context = Context::default();
        // Parsing a pattern takes more than the default budget at these depths.
        stack::set_budget(4 * stack::DEFAULT_BUDGET);
        let script = Script::parse(Source::from_bytes(&source), None, &mut context)
            .unwrap_or_else(|error| panic!("{}: {error}", &source[..20]));
        PARSED.set(Some(script));
        context_with(&mut context, "runParsed", |_, _, context| {
            let script = PARSED.take().expect("a script");
            script.evaluate(context)?;
            Ok(js_string!("ran").into())
        });
        let out = at_the_end_of_the_stack(&mut context, "runParsed()");
        assert!(
            ["ran", "RangeError", "TypeError", "SyntaxError"].contains(&out.as_str()),
            "{}: {out}",
            &source[..20]
        );
    });
}

#[test]
fn deep_array_patterns_are_compiled_at_the_end_of_the_stack() {
    let half = stack::MAX_TREE_DEPTH / 3;
    compiled_at_the_end_of_the_stack(format!(
        "if (0) {{ let {}a{} = 0 }}",
        "[".repeat(half),
        "]".repeat(half)
    ));
}

#[test]
fn deep_object_patterns_are_compiled_at_the_end_of_the_stack() {
    let half = stack::MAX_TREE_DEPTH / 3;
    compiled_at_the_end_of_the_stack(format!(
        "if (0) {{ let {}b{} = 0 }}",
        "{a:".repeat(half),
        "}".repeat(half)
    ));
}

#[test]
fn deep_statements_of_a_function_are_compiled_at_the_end_of_the_stack() {
    compiled_at_the_end_of_the_stack(format!(
        "function f() {{ {}var x; }} f()",
        "if(1)".repeat(stack::MAX_TREE_DEPTH - 30)
    ));
}

#[test]
fn deep_blocks_of_a_function_are_compiled_at_the_end_of_the_stack() {
    let half = stack::MAX_TREE_DEPTH / 3;
    compiled_at_the_end_of_the_stack(format!(
        "function f() {{ {}let x;{} }} f()",
        "{".repeat(half),
        "}".repeat(half)
    ));
}

/// The budget is the embedder's: without any, only the thread's own stack is used.
#[test]
fn the_budget_is_set_by_the_embedder() {
    on_a_small_thread(|| {
        assert_eq!(stack::budget(), stack::DEFAULT_BUDGET);
        stack::set_budget(0);
        // More levels than fit in the piece that parsing takes at its start, whatever the budget,
        // and fewer than fit in the default budget where the frames are largest (about 4,700 in a
        // release build for Windows).
        assert_eq!(caught(&nest_source("(", "1", ")", 4_000)), "SyntaxError");
        assert_eq!(caught(&with_nested_array("String(a)")), "RangeError");
        stack::set_budget(stack::DEFAULT_BUDGET);
        assert_eq!(caught(&nest_source("(", "1", ")", 4_000)), "ran");
    });
}

/// Runs `f` with about `left` bytes of the thread's stack unused.
#[inline(never)]
fn with_little_left<T>(left: usize, f: &mut dyn FnMut() -> T) -> T {
    if stack::remaining().expect("the stack that is left is known") <= left {
        return f();
    }
    let used = std::hint::black_box([0_u8; 1024]);
    let result = with_little_left(left, f);
    std::hint::black_box(&used);
    result
}

/// What is left of the stack, such that the first check of a recursion passes and a later level has
/// to take a new piece. With the stack used up further, the first check of any kind takes one, and
/// the others are not needed.
fn just_above_the_checks() -> [usize; 3] {
    let (zone, unit) = if cfg!(debug_assertions) {
        (1024 * 1024, 4 * 1024)
    } else {
        (256 * 1024, 1024)
    };
    [16, 64, 192].map(|margin| zone + margin * unit)
}

/// Each recursion of the compiler and of the visitors that it uses checks the stack itself.
#[test]
fn each_recursion_of_the_compiler_takes_room() {
    on_a_small_thread(|| {
        let half = stack::MAX_TREE_DEPTH / 3;
        for source in [
            format!(
                "if (0) {{ let {}a{} = 0 }}",
                "[".repeat(half),
                "]".repeat(half)
            ),
            format!(
                "if (0) {{ let {}b{} = 0 }}",
                "{a:".repeat(half),
                "}".repeat(half)
            ),
            format!(
                "function f() {{ {}var x; }}",
                "if(1)".repeat(stack::MAX_TREE_DEPTH - 30)
            ),
            format!(
                "function f() {{ {}let x;{} }}",
                "{".repeat(half),
                "}".repeat(half)
            ),
        ] {
            for left in just_above_the_checks() {
                let mut context = Context::default();
                stack::set_budget(4 * stack::DEFAULT_BUDGET);
                let script =
                    Script::parse(Source::from_bytes(&source), None, &mut context).expect("parsed");
                with_little_left(left, &mut || {
                    script.codeblock(&mut context).expect("compiled");
                });
            }
        }
    });
}

/// Nested functions are copied and walked through `Declaration`, which checks the stack itself.
#[test]
fn nested_declarations_are_copied_and_walked() {
    struct Walk;
    impl Visitor<'_> for Walk {
        type BreakTy = std::convert::Infallible;
    }

    on_a_small_thread(|| {
        let half = stack::MAX_TREE_DEPTH / 3;
        let source = "function f(){".repeat(half) + &"}".repeat(half);
        stack::set_budget(4 * stack::DEFAULT_BUDGET);
        let script = boa_parser::Parser::new(Source::from_bytes(&source))
            .parse_script(&Scope::new_global(), &mut Interner::default())
            .expect("parsed");
        for left in just_above_the_checks() {
            let copy = with_little_left(left, &mut || script.clone());
            with_little_left(left, &mut || {
                let _ = copy.visit_with(&mut Walk);
            });
            stack::with_tree_room(|| drop(copy));
        }
        stack::with_tree_room(|| drop(script));
    });
}

/// A late function that is first called by a script which an embedder's
/// native function runs with little stack left. Nothing between the last check and the late
/// compile looks at the stack again.
#[cfg(feature = "annex-b")]
#[test]
fn probe_late_compile_with_little_left() {
    on_a_small_thread(|| {
        let mut context = Context::default();
        context.set_late_functions(true);
        context
            .register_global_callable(
                js_string!("low"),
                1,
                NativeFunction::from_copy_closure(|_, args, context| {
                    let text = args
                        .first()
                        .and_then(JsValue::as_string)
                        .expect("a text")
                        .to_std_string_escaped();
                    let left = if cfg!(debug_assertions) {
                        768 * 1024
                    } else {
                        160 * 1024
                    };
                    with_little_left(left, &mut || context.eval(Source::from_bytes(&text)))
                }),
            )
            .expect("a global");
        let n = stack::MAX_TREE_DEPTH - 20;
        let sum = "1+".repeat(n) + "1";
        let members = "o".to_string() + &".o".repeat(n);
        let calls = "f".to_string() + &"()".repeat(n);
        let source = format!(
            "var o = {{}}; o.o = o; function f() {{ return f }}
             var g1 = function () {{ return {sum} }};
             var g2 = function () {{ return {members} === o }};
             var g3 = function () {{ return {calls} === f }};"
        );
        eval(&mut context, &source).expect("defined");
        for (call, expected) in [
            ("g1()", format!("{}", n + 1)),
            ("g2()", "true".into()),
            ("g3()", "true".into()),
        ] {
            let out = eval(&mut context, &format!("low('{call}')"))
                .unwrap_or_else(|error| panic!("{call}: {error}"));
            assert_eq!(out.display().to_string(), expected, "{call}");
        }
    });
}
