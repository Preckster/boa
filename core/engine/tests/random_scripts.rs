//! Random scripts: none may make the engine panic, and two builds can be compared by what each
//! script gives. How to run it: `docs/random-scripts.md`.

#![allow(unused_crate_dependencies, clippy::print_stdout)]

use boa_ast::scope::Scope;
use boa_engine::{
    Context, Module, Source, builtins::promise::PromiseState, error::EngineError, script::Script,
};
use boa_interner::{Interner, ToInternedString};
use boa_parser::Parser;
use cow_utils::CowUtils;
use std::{
    cell::RefCell,
    fmt::Write as _,
    panic::{AssertUnwindSafe, catch_unwind},
};

/// The same seed gives the same script, in every build.
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        let mut r = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03);
        for _ in 0..4 {
            r.next();
        }
        r
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 20) % n as u64) as usize
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    fn pick(&mut self, from: &[&'static str]) -> &'static str {
        from[self.below(from.len())]
    }
}

const BINARY: &[&str] = &[
    "|",
    "^",
    "&",
    "==",
    "!=",
    "===",
    "!==",
    "<",
    ">",
    "<=",
    ">=",
    "instanceof",
    "in",
    "<<",
    ">>",
    ">>>",
    "+",
    "-",
    "*",
    "/",
    "%",
];
const OTHER: &[&str] = &[
    "&&",
    "||",
    "??",
    "**",
    ",",
    "=",
    "+=",
    "**=",
    "&&=",
    "??=",
    "?",
    ":",
    "=>",
    "\\u0069n",
    "i\\u006estanceof",
    "\n",
    "\n/",
    "/",
    "++",
    "--",
    ".",
    "?.",
    "of",
    "/=",
    "!",
    ";",
];
const OPERANDS: &[&str] = &[
    "a",
    "b",
    "c",
    "1",
    "'s'",
    "0x1f",
    "1n",
    "#p",
    "#q",
    "#p in b",
    "#p in b",
    "(a)",
    "(a, b)",
    "()",
    "(a in b)",
    "x => x",
    "(x, y) => x + y",
    "(...x) => x",
    "async x => x",
    "async (x) => { return x in b }",
    "function () { return a * b + c }",
    "class { #p; m() { return #p in a } }",
    "-a",
    "!a",
    "typeof a",
    "void 0",
    "delete a.b",
    "a++",
    "--a",
    "++a",
    "/r/g",
    "/[/]/",
    "/=x/",
    "`t${a + b * c}u`",
    "a`x${b}`",
    "{}",
    "{a: 1}",
    "{a = 1}",
    "[a, , b]",
    "[...a]",
    "new a",
    "new a(b)",
    "new.target",
    "a.b",
    "a?.b",
    "a[b in c]",
    "a(b, ...c)",
    "yield",
    "yield a",
    "yield* a",
    "await a",
    "async",
    "let",
    "of",
    "this",
    "null",
    "in",
    "eval",
    "arguments",
    "\\u{61}b",
    "import('a')",
    "super.x",
    "a ** b",
    "-a ** b",
    "caf\u{e9}",
    "\u{4e2d}",
    "'\\ud800'",
    "\"\"",
    "a /* c */",
    "a // c\n",
    "a\n",
    "a <!-- c\n",
    "a\n--> c\n",
];

fn expression(r: &mut Rng) -> String {
    let mut s = String::new();
    let n = 1 + r.below(6);
    for i in 0..n {
        if i > 0 {
            s.push(' ');
            s.push_str(if r.one_in(9) {
                r.pick(OTHER)
            } else {
                r.pick(BINARY)
            });
            s.push(' ');
        }
        let simple = r.below(3) > 0;
        if r.one_in(12) {
            s.push('(');
            let inner = expression(r);
            s.push_str(&inner);
            s.push(')');
        } else if simple {
            s.push_str(r.pick(&["a", "b", "c", "1", "#p", "(a)", "#p in b"]));
        } else {
            s.push_str(r.pick(OPERANDS));
        }
        if r.one_in(80) {
            s.push_str(r.pick(OTHER));
        }
    }
    s
}

fn expression_case(r: &mut Rng) -> String {
    let s = expression_case_raw(r);
    // A private name outside a class ends the parse at once: mostly another operand there.
    if s.starts_with("class") || r.one_in(8) {
        s
    } else {
        s.cow_replace("#p in b", "(b in a)")
            .cow_replace("#p; m() { return #p in a }", "")
            .cow_replace("#p", "d")
            .cow_replace("#q", "e")
            .into_owned()
    }
}

fn expression_case_raw(r: &mut Rng) -> String {
    let e = expression(r);
    match r.below(16) {
        0..=3 => format!("x = {e};"),
        4 => e.clone(),
        5 => format!("for (var x = {e}; ; ) break;"),
        6 => format!("for (x = {e}; {}; ) break;", expression(r)),
        7 => format!("for ({e} in b) ;"),
        8 => format!("for (var x of {e}) ;"),
        9 | 10 => format!("class A {{ #p; #q; m(a, b, c) {{ return {e}; }} }}"),
        11 => format!("class A {{ #p; f = {e}; m() {{ for (var x = {e}; ; ) break; }} }}"),
        12 => format!("function* g() {{ {e} }}"),
        13 => format!("async function f() {{ return {e} }}"),
        14 => format!("'use strict'; x = {e}"),
        _ => format!("x = `${{{e}}}` + ((a, b = {e}) => {e})"),
    }
}

const NAMES: &[&str] = &[
    "a",
    "b",
    "\\u0061",
    "caf\u{e9}",
    "caf\\u00e9",
    "\u{e9}",
    "\u{4e2d}",
    "\\u4e2d",
    "v3",
    "v11",
    "break_",
    "name",
    "arguments",
    "undefined",
    "f",
    "\u{1d4b3}",
    "\\u{1d4b3}",
];

/// Programs about names: which binding is found, set, shadowed, deleted or missing.
fn block(r: &mut Rng, depth: usize, strict: bool, out: &mut String) {
    for _ in 0..=r.below(4) {
        statement(r, depth, strict, out);
    }
}

/// Strict code in a script that is not strict: what stands before and after it, and whether
/// `arguments` may be read at its end. The functions have the parameter `a`.
const STRICT_PLACES: &[(&str, &str, bool)] = &[
    ("(function (a) { 'use strict'; ", " })(1);", true),
    ("new (class { m(a) { ", " } })().m(1);", true),
    ("new (class { f = (function (a) { ", " })(1); })();", true),
    ("(class { static { (function (a) { ", " })(1); } });", true),
    (
        "(function (a) { 'use strict'; (() => { ",
        " })(); })(1);",
        true,
    ),
    ("new (class { m(a) { (() => { ", " })(); } })().m(1);", true),
    ("(class { static { ", " } });", false),
];

fn declared(r: &mut Rng) -> &'static str {
    loop {
        let n = r.pick(NAMES);
        if !matches!(n, "undefined" | "arguments") || r.one_in(12) {
            return n;
        }
    }
}

/// A statement with a `using` or `await using` declaration of `d`, in one of the places where one can
/// be written.
fn placed_using(r: &mut Rng, d: &str) -> String {
    let decl = r.pick(&["using", "await using"]);
    let a = if decl == "using" { "" } else { "async " };
    let u = format!("{decl} {d} = null; F.push(() => {d});");
    let place = r.below(12);
    let code = match place {
        0 => u,
        1 => format!("{{ {u} }}"),
        2 => format!("switch (0) {{ default: {u} }}"),
        3 => format!("({a}function () {{ {{ {u} }} }})();"),
        4 => format!("({a}function () {{ {u} }})();"),
        5 => format!("({a}() => {{ {u} }})();"),
        6 => format!("({{ {a}m() {{ {u} }} }}).m();"),
        7 => format!("({a}function* () {{ {u} }})().next();"),
        8 => format!("(class {{ static {{ {u} }} }});"),
        9 => format!("new (class {{ constructor() {{ {u} }} }})();"),
        10 => format!("({{ get g() {{ {u} }} }}).g;"),
        _ => format!("new Function(`{u}`)();"),
    };
    // A block can stand in the script itself.
    if matches!(place, 1..=3) && r.one_in(2) {
        return code;
    }
    // Refused where it stands directly in a script or a body: in `eval`, so that the rest of the
    // script still runs.
    let code = code
        .cow_replace("\\", "\\\\")
        .cow_replace("'", "\\'")
        .into_owned();
    format!("try {{ eval('{code}'); }} catch (e) {{ L.push(e.name); }}")
}

/// `++` or `--` of a variable or a parameter whose conversion may throw, and what it holds after.
fn thrown_update(r: &mut Rng) -> String {
    let value = r.pick(&[
        "Symbol()",
        "{ valueOf() { throw new RangeError('v'); } }",
        "{ valueOf() { return 4; } }",
        "'5'",
        "1n",
        "2147483647",
    ]);
    let update = r.pick(&["u++", "++u", "u--", "--u"]);
    let update = if r.one_in(2) {
        format!("{update};")
    } else {
        format!("L.push(String({update}));")
    };
    let (parameter, declaration, argument) = if r.one_in(2) {
        ("u", String::new(), value)
    } else {
        ("", format!("let u = {value};"), "")
    };
    format!(
        "(function ({parameter}) {{ {declaration} try {{ {update} }} catch (e) {{ L.push(e.name); }} L.push(typeof u); }})({argument});"
    )
}

/// A class that reads its own name in its heritage, in a computed element name or in a static
/// element.
fn class_own_name(r: &mut Rng) -> String {
    let body = r.pick(&[
        "extends K {}",
        "{ [K.name]() {} }",
        "{ static [typeof K]() {} }",
        "{ get [K]() { return 1; } }",
        "{ [K] = 1; }",
        "{ static [K] = 1; }",
        "{ [(F.push(() => typeof K), 'm')]() {} }",
        "{ static x = L.push(typeof K); }",
        "{ static { L.push(typeof K); } }",
        "{ m() { return K; } }",
    ]);
    let class = if r.one_in(2) {
        format!("class K {body}")
    } else {
        format!("(class K {body});")
    };
    format!("try {{ (function () {{ {class} }})(); }} catch (e) {{ L.push(e.name); }}")
}

/// Parameter lists with expressions: the function then keeps its `var`s apart from its parameters.
const PARAMETER_EXPRESSIONS: &[&str] = &[
    "a = 1",
    "a, b = () => a",
    "b, a = () => typeof b",
    "{a} = {a: 1}",
    "[a, b = () => typeof v3] = []",
    "a = eval('var caf\u{e9} = 5'), b = () => typeof caf\u{e9}",
    "a, b = eval('var v3')",
    "caf\u{e9} = 1, a = () => typeof caf\u{e9}",
    "a = () => typeof arguments",
    "arguments = 1",
];

/// A function with parameter expressions: a function in a block, a `var` of an `eval`, and a
/// computed name of a class method that only an `eval` reads.
#[allow(clippy::many_single_char_names)]
fn with_parameter_expressions(
    r: &mut Rng,
    strict: bool,
    d: &str,
    q: &str,
    n: &str,
    k: usize,
    code: &str,
) -> String {
    let (mut params, form) = (r.pick(PARAMETER_EXPRESSIONS), r.below(5));
    // Strict code cannot bind `arguments`: the script would not parse.
    if strict && params == "arguments = 1" {
        params = "a = 1";
    }
    let body = format!(
        "G(); try {{ L.push(typeof {n}); }} catch (e) {{ L.push(e.name); }} {code} {{ function {d}() {{ return {k}; }} }} \
         try {{ eval('var {q}'); L.push(typeof {q}); }} catch (e) {{ L.push(e.name); }} \
         try {{ eval('var {q} = {k}'); F.push(() => {n}); }} catch (e) {{ L.push(e.name); }} \
         try {{ L.push(typeof (class {{ static [eval('typeof arguments')]() {{}} }}).object); }} catch (e) {{ L.push(e.name); }} \
         try {{ L.push(typeof {n}); }} catch (e) {{ L.push(e.name); }}"
    );
    let call = match form {
        0 => format!("(function ({params}) {{ {body} }})()"),
        1 => format!("(({params}) => {{ {body} }})()"),
        2 => format!("(function* ({params}) {{ {body} }})().next()"),
        3 => format!("({{ m({params}) {{ {body} }} }}).m()"),
        _ => format!("(function {d}({params}) {{ {body} }})({k})"),
    };
    format!("try {{ {call}; }} catch (e) {{ L.push(e.name); }} L.push(typeof {n});")
}

#[allow(clippy::many_single_char_names, clippy::too_many_lines)]
fn statement(r: &mut Rng, depth: usize, strict: bool, out: &mut String) {
    let k = r.below(100);
    // Strict code cannot bind or set `arguments`: the script would not parse.
    let allowed = |name| {
        if strict && name == "arguments" {
            "a"
        } else {
            name
        }
    };
    let n = allowed(r.pick(NAMES));
    let d = allowed(declared(r));
    // The name as it stands in the text of an `eval` in single quotes.
    let q = n.cow_replace("\\", "\\\\");
    let code = |r: &mut Rng, strict: bool| {
        let mut s = String::new();
        if depth > 0 {
            block(r, depth - 1, strict, &mut s);
        }
        s
    };
    let inner = |r: &mut Rng| code(r, strict);
    let kind = match r.below(38) {
        // Neither `with` nor `delete` of a name parses in strict code.
        18 | 24 if strict => 8,
        kind => kind,
    };
    let s = match kind {
        0 | 1 => format!("var {d} = {k};"),
        2 => format!("{{ let {d} = {k}; {} }}", inner(r)),
        3 => format!(
            "{{ const {d} = {k}; {} try {{ {n} = 1; }} catch (e) {{ L.push(e.name); }} }}",
            inner(r)
        ),
        4..=7 => format!("try {{ L.push(String({n})); }} catch (e) {{ L.push(e.name); }}"),
        8 => format!("L.push(typeof {n});"),
        9 | 10 => format!("try {{ {n} = {k}; }} catch (e) {{ L.push(e.name); }}"),
        11 => format!("F.push(() => {n});"),
        12 => format!("F.push(() => {{ {n} = {k}; return {d}; }});"),
        13 => format!(
            "function {d}({}) {{ G(); {} return {k}; }}",
            r.pick(&["", "a", "b, a", "a = b", "a, \u{e9} = () => a"]),
            inner(r)
        ),
        14 => format!("{{ function {d}() {{ G(); return {k}; }} {} }}", inner(r)),
        15 | 16 => format!(
            "try {{ (function ({}) {{ G(); {} }})({k}); }} catch (e) {{ L.push(e.name); }}",
            r.pick(&["", "a", "b, a = () => b", "{a, b} = {a: 1}", "caf\u{e9}"]),
            inner(r)
        ),
        17 => format!(
            "try {{ (function {d}() {{ 'use strict'; G(); {} try {{ {n} = 2 }} catch (e) {{ L.push(e.name); }} }})(); }} catch (e) {{ L.push(e.name); }}",
            code(r, true)
        ),
        18 => format!("with ({{ '{d}': {k}, b: 5 }}) {{ {} }}", inner(r)),
        19 | 20 => {
            let code = inner(r)
                .cow_replace("\n", " ")
                .cow_replace("\\", "\\\\")
                .cow_replace("'", "\\'")
                .into_owned();
            let call = r.pick(&["eval", "eval", "(0, eval)"]);
            format!(
                "try {{ {call}('{code} var {} = {k};'); }} catch (e) {{ L.push(e.name); }}",
                d.cow_replace("\\", "\\\\")
            )
        }
        21 => format!(
            "try {{ throw {k}; }} catch ({d}) {{ var {n}; {} }}",
            inner(r)
        ),
        22 => format!(
            "for (let {d} of [1, 2]) {{ F.push(() => {d}); {} }}",
            inner(r)
        ),
        23 => {
            let many: Vec<_> = (0..5 + r.below(12))
                .map(|i| format!("v{i} = {i}"))
                .collect();
            let how = r.pick(&["var", "let", "const"]);
            format!(
                "try {{ (function () {{ G(); {how} {}, {} = 77; {} L.push(v3, v4); F.push(() => v3 + v4); }})(); }} catch (e) {{ L.push(e.name); }}",
                many.join(", "),
                r.pick(&["a", "caf\u{e9}", "\u{4e2d}", "zz"]),
                inner(r)
            )
        }
        24 => format!("L.push(delete {n});"),
        25 => format!(
            "try {{ L.push(String(({{ m() {{ {} return eval('typeof {q}'); }} }}).m())); }} catch (e) {{ L.push(e.name); }}",
            inner(r)
        ),
        26 => format!(
            "try {{ L.push(String(new (class {{ f = eval('typeof {q}'); }})().f)); }} catch (e) {{ L.push(e.name); }}"
        ),
        27 => format!(
            "try {{ (class {{ static {{ {} F.push(eval('() => typeof {q}')); }} }}); }} catch (e) {{ L.push(e.name); }}",
            code(r, true)
        ),
        28 => format!(
            "try {{ (function {d}() {{ {}; G(); F.push(eval('() => typeof {q}')); }})(); }} catch (e) {{ L.push(e.name); }}",
            r.pick(&["'use strict'", ""])
        ),
        29 => format!(
            "try {{ ({{ [eval('typeof {q}')]() {{}} }}); L.push(Object.keys({{ set s(x) {{ eval('{q} = x'); }} }}).length); }} catch (e) {{ L.push(e.name); }}"
        ),
        // A block function and `arguments` after its parameter has changed, in strict code.
        30 => {
            let (before, after, arguments) = STRICT_PLACES[r.below(STRICT_PLACES.len())];
            let probe = if arguments {
                format!("a = {k}; L.push(String(arguments[0]));")
            } else {
                String::new()
            };
            format!(
                "try {{ {before}G(); {} {{ function g() {{}} }} L.push(typeof g); {probe}{after} }} catch (e) {{ L.push(e.name); }}",
                code(r, true)
            )
        }
        // The name of a function expression, written in strict code.
        31 => format!(
            "try {{ new (class {{ m() {{ (function {d}() {{ G(); {} try {{ {d} = {k}; }} catch (e) {{ L.push(e.name); }} }})(); }} }})().m(); }} catch (e) {{ L.push(e.name); }}",
            code(r, true)
        ),
        32 => placed_using(r, d),
        33 => {
            let code = code(r, strict);
            with_parameter_expressions(r, strict, d, &d.cow_replace("\\", "\\\\"), n, k, &code)
        }
        34 => thrown_update(r),
        35 => class_own_name(r),
        // A function made from a text: it sees the global scope alone, and is sloppy.
        36 => {
            let code = code(r, false)
                .cow_replace("\n", " ")
                .cow_replace("\\", "\\\\")
                .cow_replace("'", "\\'")
                .into_owned();
            let form = r.pick(&["function", "function*", "async function"]);
            format!(
                "try {{ L.push(typeof new ({form} () {{}}).constructor('G(); var g = () => {k}; {code} L.push(g());')().next); }} catch (e) {{ L.push(e.name); }}"
            )
        }
        _ => format!(
            "try {{ (class {d} {{ static x = {n}; static m() {{ {} }} }}).m(); }} catch (e) {{ L.push(e.name); }}",
            code(r, true)
        ),
    };
    out.push_str(&s);
    out.push('\n');
}

/// The end of every program: calls what it collected, and gives all results.
const RESULTS: &str = "L.join('|');";

fn program_case(r: &mut Rng, strict: bool) -> String {
    let mut s = String::from(
        "var L = [], F = [], C = 0; function G() { if (++C > 150) throw new RangeError('G'); }\n",
    );
    block(r, 3, strict, &mut s);
    block(r, 3, strict, &mut s);
    s.push_str("for (var i = 0; i < F.length && i < 60; i++) { try { L.push(String(F[i]())); } catch (e) { L.push(e.name); } }\nL.join('|');");
    s
}

/// A module with `using` declarations at its top, exported, and in blocks and functions.
fn module_case(r: &mut Rng) -> String {
    let mut s = String::from("const F = [], L = [];\n");
    for i in 0..=r.below(3) {
        let d = format!("m{i}");
        // Now and then directly at the top of the module, or exported, which refuses the whole module.
        let code = if r.one_in(10) {
            let export = r.pick(&["", "export "]);
            let decl = r.pick(&["using", "await using"]);
            format!("{export}{decl} {d} = null;")
        } else {
            placed_using(r, &d)
        };
        s.push_str(&code);
        s.push('\n');
    }
    s
}

#[derive(Clone, Copy)]
enum Kind {
    /// One expression in some context. It is only parsed: the grammar is what it tries.
    Expression,
    /// A program about names (bindings, `eval`, `with`, closures, classes). It is run.
    Program,
    /// The same programs, each run twice with and twice without `Context::set_late_functions`: both
    /// give the same. The second time the functions are parsed already.
    Late,
    /// A module with `using` declarations. It is run.
    Module,
    /// The programs as the text of an indirect `eval` and as the body of a `Function`, each with and
    /// without late functions: both give the same.
    LateString,
    /// The programs in strict code as modules, the same way.
    LateModule,
}

const KINDS: [Kind; 6] = [
    Kind::Expression,
    Kind::Program,
    Kind::Late,
    Kind::Module,
    Kind::LateString,
    Kind::LateModule,
];

impl Kind {
    fn script(self, seed: u64) -> String {
        let r = &mut Rng::new(seed);
        match self {
            Self::Expression => expression_case(r),
            Self::Program | Self::Late | Self::LateString => program_case(r, false),
            Self::Module => module_case(r),
            Self::LateModule => program_case(r, true)
                .cow_replace(RESULTS, "globalThis.results = L.join('|');")
                .into(),
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Expression => "expressions",
            Self::Program => "programs",
            Self::Late => "late",
            Self::Module => "modules",
            Self::LateString => "late-strings",
            Self::LateModule => "late-modules",
        }
    }
}

fn parse(source: &str) -> String {
    let interner = &mut Interner::default();
    match Parser::new(Source::from_bytes(source)).parse_script(&Scope::new_global(), interner) {
        Ok(script) => format!("parsed {}", script.to_interned_string(interner)),
        Err(e) => format!("syntax {e}"),
    }
}

fn run_module(source: &str, late: bool) -> String {
    let context = &mut Context::default();
    context.set_late_functions(late);
    context.runtime_limits_mut().set_loop_iteration_limit(5000);
    context.runtime_limits_mut().set_recursion_limit(80);
    let module = match Module::parse(Source::from_bytes(source), None, context) {
        Ok(module) => module,
        Err(e) => return format!("syntax {e}"),
    };
    let promise = module.load_link_evaluate(context);
    if let Err(e) = context.run_jobs() {
        return format!("threw {e}");
    }
    match promise.state() {
        PromiseState::Rejected(e) => format!("threw {}", e.display()),
        state => {
            let results = context.eval(Source::from_bytes("globalThis.results"));
            format!("ran {state:?} {}", results.expect("no error").display())
        }
    }
}

/// The program in a string that a script compiles, as an `eval` and as a function.
fn run_string(source: &str, late: bool) -> String {
    let body = source.cow_replace(RESULTS, "return L.join('|');");
    let eval = run(&format!("(0, eval)({source:?})"), late, 1);
    format!(
        "{eval} and {}",
        run(&format!("Function({body:?})()"), late, 1)
    )
}

/// What both ways give, or a panic if it is not the same.
fn same(now: String, late: &str) -> String {
    if now == late {
        now
    } else {
        format!("PANIC not the same with late functions: {late}, without: {now}")
    }
}

fn run(source: &str, late: bool, times: usize) -> String {
    let context = &mut Context::default();
    context.set_late_functions(late);
    context.runtime_limits_mut().set_loop_iteration_limit(5000);
    context.runtime_limits_mut().set_recursion_limit(80);
    let script = match Script::parse(Source::from_bytes(source), None, context) {
        Ok(script) => script,
        Err(e) => return format!("syntax {e}"),
    };
    evaluated(&script, context, times)
}

/// The same as `run(source, true, 2)`, in a context that has read the text twice before, so that what
/// it kept of it is used (`read-before`). Each reading has a realm of its own.
///
/// The later readings have other code before the program, on its first line and before that, and the last two
/// have it in a function and in one more function around that. So the code of its functions is that of the same
/// functions in another place (`same-text`), also with the same variables at another depth.
fn run_again(source: &str) -> String {
    // Only a long script is kept.
    let source = format!("{source}\n//{}", "-".repeat(1024));
    let context = &mut Context::default();
    context.runtime_limits_mut().set_loop_iteration_limit(5000);
    context.runtime_limits_mut().set_recursion_limit(80);
    let mut read = |source: &str| {
        let realm = context.create_realm().expect("a realm");
        realm.set_reader_group(std::num::NonZeroU64::MIN);
        context.enter_realm(realm);
        match Script::parse(Source::from_bytes(source), None, context) {
            Ok(script) => evaluated(&script, context, 2),
            Err(e) => format!("syntax {e}"),
        }
    };
    let first = read(&source);
    let moved = format!("\n\n  var Q = function () {{ return Q; }}; Q(); {source}");
    let inside = format!(
        "(function () {{ let P = 1, Q = () => {{ return P; }}; Q();\n {}\n }})()",
        source.cow_replace(RESULTS, "return L.join('|');")
    );
    let deeper = format!(
        "(function () {{ let P = 1, Q = () => {{ return P; }}; Q(); return {inside}; }})()"
    );
    for (now, is_the_same) in [
        (read(&source), true),
        (read(&source), true),
        // The place of a syntax error is another one.
        (read(&moved), !first.starts_with("syntax")),
        // The names of the program are not those of the global object here.
        (read(&inside), false),
        (read(&deeper), false),
    ] {
        // The same text is right or wrong in all of these places.
        let is_read = now.starts_with("syntax") == first.starts_with("syntax");
        if now.starts_with("PANIC") || !is_read || is_the_same && now != first {
            return format!("{now}, and first {first}");
        }
    }
    first
}

fn evaluated(script: &Script, context: &mut Context, times: usize) -> String {
    let mut all = Vec::new();
    for _ in 0..times {
        all.push(match script.evaluate(context) {
            Ok(value) => format!("ran {}", value.display()),
            // Some panics are caught inside the engine and come out as an error.
            Err(e) if matches!(e.as_engine(), Some(EngineError::Panic(_))) => {
                return format!("PANIC {e}");
            }
            Err(e) => format!("threw {e}"),
        });
    }
    all.join(" then ")
}

thread_local! {
    static PANIC: RefCell<String> = const { RefCell::new(String::new()) };
}

/// What one script gives, on one line: a result, an error or a panic.
fn outcome(kind: Kind, source: &str) -> String {
    catch_unwind(AssertUnwindSafe(|| match kind {
        Kind::Expression => parse(source),
        Kind::Program => run(source, false, 1),
        Kind::Late => {
            let (now, late) = (run(source, false, 2), run(source, true, 2));
            let again = run_again(source);
            if again == now {
                same(now, &late)
            } else {
                format!("PANIC not the same when read again: {again}, first: {now}")
            }
        }
        Kind::Module => run_module(source, true),
        Kind::LateString => same(run_string(source, false), &run_string(source, true)),
        Kind::LateModule => same(run_module(source, false), &run_module(source, true)),
    }))
    .unwrap_or_else(|_| format!("PANIC {}", PANIC.take()))
    .cow_replace("\n", "\\n")
    .into_owned()
}

/// Runs the scripts of the seeds `from..from + count` on `threads` threads, in order of the seeds.
fn outcomes(kind: Kind, from: u64, count: u64, threads: u64) -> Vec<(u64, String)> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|info| {
        PANIC.set(info.to_string());
    }));
    let all = std::thread::scope(|scope| {
        let parts: Vec<_> = (0..threads)
            .map(|part| {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        (from + part..from + count)
                            .step_by(usize::try_from(threads).expect("few threads"))
                            .map(|seed| (seed, outcome(kind, &kind.script(seed))))
                            .collect::<Vec<_>>()
                    })
                    .expect("a thread starts")
            })
            .collect();
        let mut all: Vec<_> = parts
            .into_iter()
            .flat_map(|part| part.join().expect("panics are caught"))
            .collect();
        all.sort_unstable_by_key(|(seed, _)| *seed);
        all
    });
    std::panic::set_hook(hook);
    all
}

/// The panics among the outcomes, one line each, at most 20 of them.
fn panics(kind: Kind, all: &[(u64, String)]) -> (usize, String) {
    let found = all.iter().filter(|(_, o)| o.starts_with("PANIC"));
    let mut text = String::new();
    for (seed, outcome) in found.clone().take(20) {
        writeln!(text, "{} {seed}: {outcome}", kind.name()).expect("writing to a string");
    }
    (found.count(), text)
}

#[test]
fn random_scripts_do_not_panic() {
    for kind in KINDS {
        let all = outcomes(kind, 0, 3000, 4);
        let (count, text) = panics(kind, &all);
        assert_eq!(count, 0, "{text}");
        // A generator that makes mostly nonsense would test nothing.
        let syntax = all.iter().filter(|(_, o)| o.starts_with("syntax")).count();
        assert!(
            syntax < all.len() * 3 / 4,
            "{}: {syntax} syntax errors",
            kind.name()
        );
    }
}

/// The long run, by hand. See `docs/random-scripts.md` for the variables.
#[test]
#[ignore = "started by hand"]
fn random_scripts_long() {
    let number = |name: &str, default: u64| {
        std::env::var(name).map_or(default, |v| v.parse().expect("a number"))
    };
    let from = number("RANDOM_FROM", 0);
    let count = number("RANDOM_COUNT", 100_000);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    let out = std::env::var_os("RANDOM_OUT").map(std::path::PathBuf::from);

    let mut failed = 0;
    for kind in KINDS {
        if let Ok(seed) = std::env::var("RANDOM_SHOW") {
            let source = kind.script(seed.parse().expect("a number"));
            println!(
                "== {}\n{source}\n-> {}",
                kind.name(),
                outcome(kind, &source)
            );
            continue;
        }
        // In pieces, so that a long run says where it is and keeps little in memory.
        let mut file = out.as_ref().map(|dir| {
            std::fs::File::create(dir.join(format!("{}.txt", kind.name()))).expect("RANDOM_OUT")
        });
        let mut done = 0;
        let mut panicked = 0;
        while done < count {
            let piece = (count - done).min(100_000);
            let all = outcomes(kind, from + done, piece, threads);
            if let Some(file) = &mut file {
                let mut lines = std::io::BufWriter::new(file);
                for (s, o) in &all {
                    std::io::Write::write_fmt(&mut lines, format_args!("{s} {o}\n"))
                        .expect("RANDOM_OUT");
                }
                std::io::Write::flush(&mut lines).expect("RANDOM_OUT");
            }
            let (found, text) = panics(kind, &all);
            print!("{text}");
            panicked += found;
            done += piece;
            println!("{}: {done} of {count}, {panicked} panics", kind.name());
        }
        failed += panicked;
    }
    assert_eq!(failed, 0, "scripts that panicked");
}
