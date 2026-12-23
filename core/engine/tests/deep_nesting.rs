//! Deeply nested script and data end in an error that can be caught, never in a stack overflow.
//!
//! Every test runs on a thread of 2 `MiB`: an overflow ends the whole test process.
#![allow(unused_crate_dependencies)]

use boa_engine::{Context, JsValue, Source, ast::stack, gc as boa_gc};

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
    comma_chain: "SyntaxError", format!("eval('1,'.repeat({DEEP}) + '1')");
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

/// The budget is the embedder's: without any, only the thread's own stack is used.
#[test]
fn the_budget_is_set_by_the_embedder() {
    on_a_small_thread(|| {
        assert_eq!(stack::budget(), stack::DEFAULT_BUDGET);
        stack::set_budget(0);
        // More levels than fit in the piece that parsing takes at its start, whatever the budget.
        assert_eq!(caught(&nest_source("(", "1", ")", 3_000)), "SyntaxError");
        assert_eq!(caught(&with_nested_array("String(a)")), "RangeError");
        stack::set_budget(stack::DEFAULT_BUDGET);
        assert_eq!(caught(&nest_source("(", "1", ")", 3_000)), "ran");
    });
}
