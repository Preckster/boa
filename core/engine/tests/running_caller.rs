//! `caller` of a function that is not strict, while it runs (the topic `sloppy-caller`).
//!
//! What is expected is what the shell of SpiderMonkey 153.9.0 printed for the same script, except
//! where the names of the tests say that the engine gives less.

#![allow(unused_crate_dependencies)]

use boa_engine::realm::Realm;
use boa_engine::{Context, JsResult, JsString, JsValue, Source, js_string, property::Attribute};

/// `get` reads `caller` and says what came; `t` asks for its own caller; `row` runs a case.
const SETUP: &str = r"
var lines = [];
var out = line => lines.push(line);
function who(v) {
    if (v === null) return 'null';
    if (v === undefined) return 'undefined';
    if (typeof v === 'function') return 'function ' + (v.tag || v.name || '(anonymous)');
    return typeof v + ' ' + String(v);
}
function get(f) {
    try { return who(f.caller); } catch (e) { return 'throws ' + e.constructor.name; }
}
function t() { return get(t); }
function row(name, value) {
    var v;
    try { v = value(); } catch (e) { v = 'error ' + e; }
    out(name + ': ' + v);
}
";

const CASES: &str = r#"
row('top level', () => get(t));
out('top level direct: ' + t());
row('from sloppy', function () { function g() { return t(); } return g(); });
row('from strict', () => { function g() { 'use strict'; return t(); } return g(); });
row('from arrow', function () { var g = () => { var r = t(); return r; }; g.tag = 'arrow'; return g(); });
row('from strict arrow', () => { var g = () => { 'use strict'; var r = t(); return r; }; return g(); });
row('from method', () => { var o = { m() { var r = t(); return r; } }; return o.m(); });
row('from getter', () => { var o = { get p() { var r = t(); return r; } }; return o.p; });
row('from class ctor', () => { var r; class C { constructor() { r = t(); } } new C(); return r; });
row('from class method', () => { class C { m() { var r = t(); return r; } } return new C().m(); });
row('from constructor', () => { function C() { this.r = t(); } return new C().r; });
row('from generator', () => { function* g() { yield t(); } return g().next().value; });
row('from async', () => { var r; async function g() { r = t(); } g(); return r; });
row('from async arrow', () => { var r; var g = async () => { r = t(); }; g(); return r; });
row('from Function', function () { var g = new Function('t', 'var r = t(); return r;'); return g(t); });
row('from bound', function () { function g() { var r = t(); return r; } return g.bind(null)(); });
row('called as bound', function () { var b = t.bind(null); function g() { var r = b(); return r; } return g(); });
row('through call', function () { function g() { var r = t.call(null); return r; } return g(); });
row('through apply', function () { function g() { var r = t.apply(null); return r; } return g(); });
row('through Reflect.apply', function () { function g() { var r = Reflect.apply(t, null, []); return r; } return g(); });
row('through map', function () { function g() { return [1].map(t)[0]; } return g(); });
row('through forEach', function () { function g() { var r; [1].forEach(function inner() { r = t(); }); return r; } return g(); });
row('map at top level', () => { 'use strict'; return [1].map(t)[0]; });
out('map at top level direct: ' + [1].map(t)[0]);
row('through sort', function () { var r; function g() { [2, 1].sort(function () { r = t(); return 0; }); return r; } return g(); });
row('through proxy', function () { var p = new Proxy(t, {}); function g() { var r = p(); return r; } return g(); });
row('through proxy trap', function () { var p = new Proxy(function () {}, { apply: function trap() { var r = t(); return r; } }); function g() { return p(); } return g(); });
row('constructed bound asks', function () { function a() { this.r = get(a); } var b = a.bind(null); function g() { return new b().r; } return g(); });
row('constructed proxy asks', function () { function a() { this.r = get(a); } var p = new Proxy(a, {}); function g() { return new p().r; } return g(); });
row('from constructed bound', function () { function C() { this.r = t(); } var B = C.bind(null); return new B().r; });
row('from constructed proxy', function () { var P = new Proxy(function C() { this.r = t(); }, {}); return new P().r; });
row('callee through proxy', function () { function a() { return arguments.callee === a; } return new Proxy(a, {})(); });
row('callee constructed bound', function () { function a() { this.r = arguments.callee === a; } return new (a.bind(null))().r; });
row('callee constructed proxy', function () { function a() { this.r = arguments.callee === a; } return new (new Proxy(a, {}))().r; });
row('through direct eval', function () { function g() { return eval('t()'); } return g(); });
row('through indirect eval', function () { function g() { globalThis.tt = t; return (0, eval)('tt()'); } return g(); });
row('through two evals', function () { function g() { return eval('eval("t()")'); } return g(); });
row('through valueOf', function () { function g() { var o = { valueOf: function v() { return 1; } }; var r; o.valueOf = function v() { r = get(v); return 1; }; +o; return r; } return g(); });
row('from strict through map', () => { function g() { 'use strict'; return [1].map(t)[0]; } return g(); });
row('recursion', function () { function r(n) { if (n) return r(n - 1); return get(r); } return r(2); });
row('recursion outer', function () { function r(n) { if (n) { var x = r(n - 1); return x; } return get(r); } function g() { return r(0); } return g(); });
row('asked for another running', function () { function a() { return b(); } function b() { return get(a); } function g() { return a(); } return g(); });
row('asked after return', function () { function a() {} function g() { a(); return get(a); } return g(); });
row('Reflect.get', function () { function a() { return who(Reflect.get(a, 'caller')); } function g() { return a(); } return g(); });
row('computed', function () { function a() { var k = 'cal' + 'ler'; return who(a[k]); } function g() { return a(); } return g(); });
row('arguments.callee.caller', function () { function a() { return who(arguments.callee.caller); } function g() { return a(); } return g(); });
row('many reads, changing caller', function () { function a() { return get(a); } function g() { return a(); } function h() { return a(); } var s = []; for (var i = 0; i < 12; i++) s.push(i % 2 ? g() : h()); return s.join(); });
row('write', function () { function a() { a.caller = 1; return get(a); } function g() { return a(); } return g(); });
row('arrow asks', () => { var a = () => get(a); function g() { return a(); } return g(); });
row('method asks', () => { var o = { m() { return get(o.m); } }; function g() { return o.m(); } return g(); });
row('generator asks', () => { function* a() { yield get(a); } function g() { return a().next().value; } return g(); });
row('async asks', () => { var r; async function a() { r = get(a); } function g() { a(); return r; } return g(); });
row('strict asks', () => { function a() { 'use strict'; return get(a); } function g() { return a(); } return g(); });
row('built-in asks', () => get(Math.max));
row('constructed asks', function () { function a() { this.r = get(a); } function g() { return new a().r; } return g(); });
"#;

const SPIDERMONKEY: &str = "\
top level: null
top level direct: null
from sloppy: function g
from strict: null
from arrow: function arrow
from strict arrow: null
from method: function m
from getter: function get p
from class ctor: null
from class method: null
from constructor: function C
from generator: null
from async: null
from async arrow: null
from Function: function anonymous
from bound: function g
called as bound: function g
through call: function g
through apply: function g
through Reflect.apply: function g
through map: function g
through forEach: function inner
map at top level: null
map at top level direct: null
through sort: function (anonymous)
through proxy: function g
through proxy trap: function trap
constructed bound asks: function g
constructed proxy asks: function g
from constructed bound: function C
from constructed proxy: function C
callee through proxy: true
callee constructed bound: true
callee constructed proxy: true
through direct eval: function g
through indirect eval: function g
through two evals: function g
through valueOf: function g
from strict through map: null
recursion: function r
recursion outer: function g
asked for another running: function g
asked after return: null
Reflect.get: function g
computed: function g
arguments.callee.caller: function g
many reads, changing caller: function h,function g,function h,function g,function h,function g,function h,function g,function h,function g,function h,function g
write: function g
arrow asks: throws TypeError
method asks: throws TypeError
generator asks: throws TypeError
async asks: throws TypeError
strict asks: throws TypeError
built-in asks: throws TypeError
constructed asks: function g
";

fn run(context: &mut Context, source: &str) -> JsValue {
    context
        .eval(Source::from_bytes(source))
        .expect("the script runs")
}

fn string(context: &mut Context, source: &str) -> JsResult<String> {
    Ok(run(context, source)
        .to_string(context)?
        .to_std_string_escaped())
}

fn context() -> Context {
    let mut context = Context::default();
    run(&mut context, SETUP);
    context
}

#[test]
fn the_caller_is_what_spidermonkey_gives() -> JsResult<()> {
    let context = &mut context();
    run(context, CASES);
    let lines = string(context, "lines.join('\\n')")?;
    assert_eq!(
        lines.lines().collect::<Vec<_>>(),
        SPIDERMONKEY.lines().collect::<Vec<_>>()
    );
    Ok(())
}

/// The host's own calls, and the jobs that it runs, have no calling function.
#[test]
fn a_call_of_the_host_has_no_caller() -> JsResult<()> {
    let context = &mut context();
    let function = run(context, "t").as_callable().expect("a function");
    let value = function.call(&JsValue::undefined(), &[], context)?;
    assert_eq!(value, js_string!("null").into());

    run(
        context,
        "Promise.resolve().then(t).then(v => out('job: ' + v));
         Promise.resolve()
             .then(function then() { var r = t(); return r; })
             .then(v => out('through then: ' + v));",
    );
    context.run_jobs()?;
    assert_eq!(
        string(context, "lines.join()")?,
        "job: null,through then: function then"
    );
    Ok(())
}

/// Makes the function `name` in `realm` and puts it on the global of the current realm.
fn from_realm(context: &mut Context, realm: &Realm, name: &str, source: &str) -> JsResult<()> {
    let old = context.enter_realm(realm.clone());
    let function = run(context, source);
    context.enter_realm(old);
    context.register_global_property(JsString::from(name), function, Attribute::all())
}

/// SpiderMonkey gives a caller of another realm of the same origin too. The engine knows no
/// origins, so it gives none of another realm.
#[test]
fn a_function_of_another_realm_is_not_given() -> JsResult<()> {
    let context = &mut context();
    let other = context.create_realm()?;
    from_realm(
        context,
        &other,
        "call",
        "(function call(f) { var r = f(); return r; })",
    )?;
    from_realm(
        context,
        &other,
        "own",
        "(function own() { return own.caller === null ? 'null' : typeof own.caller; })",
    )?;
    assert_eq!(string(context, "call(t)")?, "null");
    assert_eq!(
        string(context, "(function g() { var r = own(); return r; })()")?,
        "null"
    );
    // A function of the same realm, called by way of the other one, is still given.
    assert_eq!(
        string(
            context,
            "(function g() { function h() { var r = call(t); return r; } return [1].map(h)[0]; })()"
        )?,
        "null"
    );
    assert_eq!(
        string(
            context,
            "function k() { var r = t(); return r; }
             (function g() { var r = call(k); return r; })()"
        )?,
        "function k"
    );
    Ok(())
}

/// A resumed generator runs on a stack of its own: what called it cannot be read from there.
/// SpiderMonkey gives the function.
#[test]
fn nothing_below_a_resumed_generator_is_given() -> JsResult<()> {
    let context = &mut context();
    let source = "
        function outer() {
            function* body() { yield get(outer); yield t(); var r = inside(); yield r; }
            function inside() { return get(outer) + ' ' + get(inside); }
            var it = body();
            return [it.next().value, it.next().value, it.next().value].join();
        }
        function g() { return outer(); }
        // So many arguments that the frames above `g` lie beyond the end of the generator's own
        // stack: to read one of them from there would stop the engine.
        g.apply(null, new Array(1000))";
    assert_eq!(string(context, source)?, "null,null,null null");
    // After the generator, and in an async function after it waited, calls are found again.
    let source = "
        function a() { return get(a); }
        async function waits() { await 0; out(a()); var r = t(); out(r); }
        waits();";
    run(context, source);
    context.run_jobs()?;
    assert_eq!(string(context, "lines.join()")?, "null,null");
    Ok(())
}

#[test]
fn only_caller_and_only_the_engines_own_accessor_are_answered() -> JsResult<()> {
    let context = &mut context();
    let source = "
        var d = Object.getOwnPropertyDescriptor(Function.prototype, 'caller');
        var a = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments');
        function f() {
            return [d.get === a.get, who(f.arguments), who(d.get.call(f)),
                    who(Reflect.get(Function.prototype, 'caller', f))].join();
        }
        function g() { var r = f(); return r; }
        g()";
    assert_eq!(string(context, source)?, "true,null,null,function g");
    let source = "
        Object.defineProperty(Function.prototype, 'caller', { get() { return 'mine'; }, configurable: true });
        function h() { return h.caller; }
        (function g() { var r = h(); return r; })()";
    assert_eq!(string(context, source)?, "mine");
    Ok(())
}

/// One place that reads by name keeps what it found. It must not keep the getter, which would
/// answer `null`, and it must go on to keep what else it finds on `Function.prototype`.
#[test]
fn a_read_by_name_asks_again_each_time() -> JsResult<()> {
    let context = &mut context();
    let source = "
        Function.prototype.mark = 'mark';
        function a() { var s = ''; for (var i = 0; i < 4; i++) s += a.caller.name + a.mark + a['mark']; return s; }
        function x() { var r = a(); return r; }
        function y() { var r = a(); return r; }
        [x(), y(), x()].join()";
    assert_eq!(
        string(context, source)?,
        [
            "xmarkmark".repeat(4),
            "ymarkmark".repeat(4),
            "xmarkmark".repeat(4)
        ]
        .join(",")
    );
    // A read that gives `null` is the ordinary one, which a place may keep; it must not.
    let source = "
        function b() { return who(b.caller); }
        function s() { 'use strict'; var r = b(); return r; }
        function n() { var r = b(); return r; }
        [s(), n(), s(), n()].join()";
    assert_eq!(string(context, source)?, "null,function n,null,function n");
    Ok(())
}

/// Runs `source` and its jobs, and gives the lines that it wrote.
fn lines_after_jobs(source: &str) -> JsResult<String> {
    let context = &mut context();
    run(context, source);
    context.run_jobs()?;
    string(context, "lines.join()")
}

/// After it waited, `Array.fromAsync` goes on with a copy of the frame that was on top when it was
/// called. The function of that frame is not running any more, so it is nobody's caller. What is
/// expected here was worked out by hand, not printed by SpiderMonkey.
#[test]
fn nothing_below_array_from_async_after_it_waited() -> JsResult<()> {
    // Called from a job: the copy is of the frame that is always there, and its stack is empty.
    let source = "
        function m() { out(get(m)); return 1; }
        Promise.resolve().then(Array.fromAsync.bind(Array, [1, 2, 3], m))
            .catch(e => out('rejected ' + e));";
    assert_eq!(lines_after_jobs(source)?, "null,null,null");
    // The same with no script function above the copy. The mapper gets each value as its third
    // argument, which `Reflect.get` takes for the receiver: the values have to be `f`.
    let source = "
        function f() {}
        Promise.resolve()
            .then(Array.fromAsync.bind(Array, [f, f, f], Reflect.get.bind(null, f, 'caller')))
            .then(v => out(v.map(who).join('/')), e => out('rejected ' + e));";
    assert_eq!(lines_after_jobs(source)?, "null/null/null");
    // The function that called `Array.fromAsync` has returned.
    let source = "
        function m() { out(get(m)); return 1; }
        function g() { Array.fromAsync([1, 2, 3], m).catch(e => out('rejected ' + e)); }
        Promise.resolve().then(function then() { g(); out('g returned'); });";
    assert_eq!(lines_after_jobs(source)?, "g returned,null,null,null");
    let source = "
        function m() { out(get(m)); return 1; }
        function g() { var p = Array.fromAsync([1, 2, 3], m); return p; }
        g(); out('g returned');";
    assert_eq!(lines_after_jobs(source)?, "g returned,null,null,null");
    // Nor is a caller of that function found by way of the copy.
    let source = "
        function m() { out(get(g)); return 1; }
        function g() { var p = Array.fromAsync([1, 2], m); return p; }
        function h() { var p = g(); return p; }
        h(); out('h returned');";
    assert_eq!(lines_after_jobs(source)?, "h returned,null,null");
    Ok(())
}

/// Calls and `new` through proxies and bound functions: the frame holds the function that runs.
/// What is expected here was worked out by hand, not printed by SpiderMonkey.
#[test]
fn proxies_and_bound_functions() -> JsResult<()> {
    let source = r#"
        function B() { this.c = arguments.callee === B; this.n = new.target; this.r = get(B); this.a = [].join.call(arguments, '+'); }
        function g() {
            var p = new Proxy(new Proxy(B, {}).bind(null, 1), {});
            var o = new p(2, 3);
            out([o.c, o.n === B, o.r, o.a].join('|'));
            var q = new Proxy(B, {});
            o = new q(4); out([o.c, o.n === q, o.r, o.a].join('|'));
            class D extends q { constructor() { super(5); } }
            o = new D(); out([o.c, o.n === D, o.r, o.a].join('|'));
            o = Reflect.construct(q.bind(null, 6), [7], Map); out([o.c, o.n === Map, o.r, o.a].join('|'));
            out(new Proxy(Math.max, {})(1, 9) + '|' + new Proxy(Math.max.bind(null, 20), {})(1, 9));
            out(new (new Proxy(Array, {}))(1, 2, 3).join('+'));
        }
        g();
        out(typeof Function.prototype + '|' + Function.prototype() + '|' + Function.prototype.name + '|' + Object.prototype.toString.call(Function.prototype));
        try { new Function.prototype(); } catch (e) { out(e.constructor.name); }
        function s() { var r = eval("'use strict'; (function () { return 1; })(); k()"); return r; }
        function k() { return get(k); }
        out(s());"#;
    assert_eq!(
        lines_after_jobs(source)?,
        "true|false|function g|1+2+3,true|true|function g|4,true|true|null|5,\
         true|true|function g|6+7,9|20,1+2+3,function|undefined||[object Function],\
         TypeError,function s"
    );
    Ok(())
}
