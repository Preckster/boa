//! TRIAL (issue 2678 of the browser): makes random programs that calculate, runs each one with and without the
//! translator, and compares everything that the two can show.
//!
//! `translate_compare run FIRST_SEED SECONDS [THREADS]`, `translate_compare show SEED`, `translate_compare one SEED`,
//! `translate_compare faults FIRST_SEED PROGRAMS MISTAKE`, `translate_compare scribble FIRST_SEED PROGRAMS [MISTAKE]`.
//! The exit code is 1 if two runs differed, and 3 if a module does not end.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use boa_engine::{Context, JsValue, NativeFunction, Source, js_string, translate};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: usize) -> usize {
        (self.next() % count as u64) as usize
    }

    fn one_in(&mut self, count: usize) -> bool {
        self.below(count) == 0
    }

    fn pick<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }
}

const NUMBERS: &[&str] = &[
    "0",
    "1",
    "2",
    "3",
    "7",
    "8",
    "15",
    "16",
    "31",
    "32",
    "33",
    "63",
    "64",
    "255",
    "256",
    "1023",
    "65535",
    "65536",
    "-1",
    "-2",
    "-7",
    "-8",
    "0x7fffffff",
    "0x80000000",
    "0xffffffff",
    "-0x80000000",
    "4294967296",
    "-4294967296",
    "9007199254740991",
    "9007199254740992",
    "-9007199254740992",
    "1e21",
    "0.5",
    "-0.5",
    "1.5",
    "-0",
    "0.1",
    "1e-7",
    "3.7",
    "-2.5",
    "1e300",
    "NaN",
    "Infinity",
    "-Infinity",
    "2654435769",
    "1779033703",
    "5",
    "10",
    "100",
    "1000",
];
const SMALL: &[&str] = &[
    "0", "1", "2", "3", "4", "5", "7", "8", "11", "13", "16", "24", "31",
];
const ARITH: &[&str] = &["+", "-", "*", "+", "-", "/", "%"];
const BITS: &[&str] = &["&", "|", "^", "<<", ">>", ">>>"];
const COMPARE: &[&str] = &["<", "<=", ">", ">=", "==", "!=", "===", "!=="];
const PROPERTIES: &[&str] = &["a", "b", "c", "d", "e"];
const ARRAYS: &[&str] = &["A", "B", "C", "this.list", "o.list", "D"];

struct Maker {
    random: Random,
    out: String,
    indent: usize,
    /// Variables that hold numbers now, and may be written.
    names: Vec<String>,
    /// Loop counters: only read.
    counters: Vec<String>,
    next: usize,
    loops: usize,
    function: usize,
    functions: usize,
}

impl Maker {
    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push(' ');
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn name(&mut self) -> String {
        let all = self.names.len() + self.counters.len();
        if all == 0 {
            return "1".into();
        }
        let at = self.random.below(all);
        self.names
            .iter()
            .chain(&self.counters)
            .nth(at)
            .cloned()
            .unwrap_or_default()
    }

    /// An index that is often inside of an array.
    fn index(&mut self, array: &str, depth: usize) -> String {
        match self.random.below(10) {
            0..3 => {
                let value = self.number(depth + 1);
                format!("({value}) & {}", self.random.pick(&["3", "7", "1"]))
            }
            3..5 if !self.counters.is_empty() => {
                let at = self.random.below(self.counters.len());
                self.counters[at].clone()
            }
            5 => {
                let value = self.number(depth + 1);
                format!("(({value}) >>> 0) % {array}.length")
            }
            6 => format!(
                "{array}.length - {}",
                self.random.pick(&["1", "2", "1", "0"])
            ),
            7 if !self.counters.is_empty() => {
                let at = self.random.below(self.counters.len());
                format!(
                    "{} {} {}",
                    self.counters[at],
                    self.random.pick(&["+", "-", ">>"]),
                    self.random.pick(SMALL)
                )
            }
            8 if self.random.one_in(4) => self.number(depth + 1),
            _ => self.random.pick(SMALL).into(),
        }
    }

    fn place(&mut self, depth: usize) -> String {
        match self.random.below(9) {
            0..2 => format!("this.{}", self.random.pick(PROPERTIES)),
            2 => format!("o.{}", self.random.pick(PROPERTIES)),
            3 => self.random.pick(&["g0", "g1", "h0", "h1", "k0"]).into(),
            4..7 => {
                let array = self.random.pick(ARRAYS);
                let index = self.index(array, depth);
                format!("{array}[{index}]")
            }
            _ if !self.names.is_empty() => {
                let at = self.random.below(self.names.len());
                self.names[at].clone()
            }
            _ => "g0".into(),
        }
    }

    fn number(&mut self, depth: usize) -> String {
        if depth > 4 {
            return if self.random.one_in(3) {
                self.random.pick(NUMBERS).into()
            } else {
                self.name()
            };
        }
        let d = depth + 1;
        match self.random.below(36) {
            0..6 => self.name(),
            6..8 => self.random.pick(NUMBERS).into(),
            8..13 => {
                let (a, b) = (self.number(d), self.number(d));
                format!("({a} {} {b})", self.random.pick(ARITH))
            }
            13..19 => {
                let (a, b) = (self.number(d), self.number(d));
                format!("({a} {} {b})", self.random.pick(BITS))
            }
            19..21 => {
                let a = self.number(d);
                format!(
                    "({a} {} {})",
                    self.random.pick(BITS),
                    self.random.pick(SMALL)
                )
            }
            21 => {
                let a = self.number(d);
                format!("{}({a})", self.random.pick(&["~", "-", "+", "~~", "- -"]))
            }
            22 => {
                let a = self.name();
                let (x, y) = (self.random.below(32), self.random.below(32));
                format!(
                    "({a} >>> {x} | {a} << {})",
                    if self.random.one_in(3) { y } else { 32 - x }
                )
            }
            23..26 => self.place(d),
            26 => {
                let (c, a, b) = (self.condition(d), self.number(d), self.number(d));
                format!("({c} ? {a} : {b})")
            }
            27 => {
                let a = self.number(d);
                let f = self
                    .random
                    .pick(&["floor", "ceil", "trunc", "abs", "sqrt", "clz32"]);
                format!("Math.{f}({a})")
            }
            28 => {
                let (a, b) = (self.number(d), self.number(d));
                format!(
                    "Math.{}({a}, {b})",
                    self.random.pick(&["min", "max", "imul"])
                )
            }
            29 => {
                let text = self.random.pick(&["S", "T", "t"]);
                let index = self.index(text, d);
                format!("{text}.charCodeAt({index})")
            }
            30 => format!(
                "{}.length",
                self.random
                    .pick(&["A", "B", "S", "T", "this.list", "o.list", "t"])
            ),
            31 if !self.names.is_empty() => {
                let at = self.random.below(self.names.len());
                let name = self.names[at].clone();
                self.random
                    .pick(&["(N++)", "(N--)", "(++N)", "(--N)"])
                    .replace('N', &name)
            }
            32 if !self.names.is_empty() => {
                let at = self.random.below(self.names.len());
                let (name, value) = (self.names[at].clone(), self.number(d));
                format!("({name} = {value})")
            }
            33 | 34
                if self.function + 1 < self.functions
                    && (self.loops == 0 || self.random.one_in(4)) =>
            {
                self.call(d)
            }
            35 => {
                let (a, b) = (self.number(d), self.number(d));
                format!("({a} {} {b})", self.random.pick(&["&&", "||"]))
            }
            _ => self.name(),
        }
    }

    fn call(&mut self, depth: usize) -> String {
        let other = self.function + 1 + self.random.below(self.functions - self.function - 1);
        let (a, b) = (self.number(depth + 1), self.number(depth + 1));
        let text = self.random.pick(&["S", "T", "t"]);
        let object = self.random.pick(&["o", "o", "o", "O", "P"]);
        match self.random.below(5) {
            0..3 => format!("this.f{other}({a}, {b}, {object}, {text})"),
            3 => format!("f{other}.call(o, {a}, {b}, {object}, {text})"),
            _ => format!("h({a}, {b})"),
        }
    }

    fn condition(&mut self, depth: usize) -> String {
        let d = depth + 1;
        match self.random.below(12) {
            0..7 => {
                let (a, b) = (self.number(d), self.number(d));
                format!("{a} {} {b}", self.random.pick(COMPARE))
            }
            7 if depth < 4 => {
                let (a, b) = (self.condition(d), self.condition(d));
                format!("({a} {} {b})", self.random.pick(&["&&", "||"]))
            }
            8 if depth < 4 => format!("!({})", self.condition(d)),
            9 => format!("{}.on", self.random.pick(&["this", "o"])),
            10 => {
                let value = self.place(d);
                let kind = self
                    .random
                    .pick(&["number", "undefined", "string", "boolean"]);
                format!(
                    "typeof {value} {} \"{kind}\"",
                    self.random.pick(&["===", "!==", "=="])
                )
            }
            _ => self.number(d),
        }
    }

    fn block(&mut self, depth: usize) {
        self.indent += 1;
        let names = self.names.len();
        for _ in 0..=self.random.below(4) {
            self.statement(depth + 1);
        }
        // What a block declares with `let` is gone.
        self.names.truncate(names);
        self.indent -= 1;
    }

    fn statement(&mut self, depth: usize) {
        match self.random.below(26) {
            0..3 => {
                let name = format!("v{}", self.next);
                self.next += 1;
                let value = self.number(1);
                let word = if depth == 0 && self.random.one_in(2) {
                    "var"
                } else {
                    "let"
                };
                self.line(&format!("{word} {name} = {value};"));
                self.names.push(name);
            }
            3..11 => {
                let (place, value) = (self.place(1), self.number(1));
                let op = self.random.pick(&[
                    "=", "=", "=", "+=", "-=", "^=", "|=", "*=", ">>>=", "<<=", "&=", "%=",
                ]);
                self.line(&format!("{place} {op} {value};"));
            }
            11 | 12 if depth < 4 => {
                let condition = self.condition(1);
                self.line(&format!("if ({condition}) {{"));
                self.block(depth);
                if self.random.one_in(2) {
                    self.line("} else {");
                    self.block(depth);
                }
                self.line("}");
            }
            13..17 if self.loops < 2 => self.a_loop(depth),
            17 if depth < 4 => {
                let value = self.number(2);
                let most = self.random.pick(&["3", "7"]);
                self.line(&format!("switch (({value}) & {most}) {{"));
                for case in 0..2 + self.random.below(5) {
                    self.line(&format!("case {case}:"));
                    self.line("{");
                    self.block(depth);
                    self.line("}");
                    if !self.random.one_in(4) {
                        self.line("break;");
                    }
                }
                if self.random.one_in(2) {
                    self.line("default:");
                    self.line("{");
                    self.block(depth);
                    self.line("}");
                }
                self.line("}");
            }
            18 if self.loops > 0 => {
                let condition = self.condition(2);
                let word = self.random.pick(&["break", "continue"]);
                self.line(&format!("if ({condition}) {word};"));
            }
            19 if depth > 0 && self.random.one_in(3) => {
                let value = self.number(2);
                self.line(&format!("return {value};"));
            }
            20 => {
                let value = self.number(1);
                let array = self.random.pick(&["A", "B", "this.list", "o.list"]);
                self.line(&format!("if ({array}.length < 40) {array}.push({value});"));
            }
            21 => {
                let condition = self.condition(1);
                let object = self.random.pick(&["this", "o"]);
                self.line(&format!("{object}.on = !!({condition});"));
            }
            22 => {
                // A property that is not there at first.
                let value = self.number(1);
                let name = self.random.pick(&["x", "y", "z"]);
                let object = self.random.pick(&["this", "o"]);
                self.line(&format!("{object}.{name} = {value};"));
            }
            24 | 25 if depth < 4 => self.edge(depth),
            _ => {
                let value = self.number(0);
                self.line(&format!("{value};"));
            }
        }
    }

    /// A comparison with a constant, and on both sides of it a question for the last value that gets there.
    fn edge(&mut self, depth: usize) {
        let name = format!("v{}", self.next);
        self.next += 1;
        let value = self.number(2);
        let mask = self.random.pick(&["7", "15"]);
        self.line(&format!("let {name} = ({value}) & {mask};"));
        let bound = 1 + self.random.below(6);
        let (op, yes, no) = match self.random.below(4) {
            0 => ("<", bound - 1, bound),
            1 => ("<=", bound, bound + 1),
            2 => (">", bound + 1, bound),
            _ => (">=", bound, bound - 1),
        };
        let place = self.random.pick(&["g0", "g1", "this.a", "o.b"]);
        self.names.push(name.clone());
        self.line(&format!("if ({name} {op} {bound}) {{"));
        self.line(&format!(" {place} = {name} === {yes} ? 3 : 4;"));
        self.block(depth);
        self.line("} else {");
        self.line(&format!(" {place} = {name} === {no} ? 5 : 6;"));
        self.block(depth);
        self.line("}");
    }

    fn a_loop(&mut self, depth: usize) {
        let name = format!("i{}", self.next);
        self.next += 1;
        self.loops += 1;
        let word = self.random.pick(&["var", "let", "let"]);
        let most = match self.random.below(6) {
            0 => format!(
                "{}.length",
                self.random
                    .pick(&["A", "B", "S", "t", "this.list", "o.list"])
            ),
            1 => format!("Math.min({}, 12)", self.name()),
            _ => self.random.pick(&["3", "8", "16", "5", "20"]).into(),
        };
        let by = self
            .random
            .pick(&["NAME++", "++NAME", "NAME += 2", "NAME += 1", "NAME += 4"]);
        // Arrays grow in loops, so the bound of a loop is never theirs alone.
        // With long arrays, loops in loops and calls in them would go on for hours otherwise.
        let limit = self.random.pick(&[
            "NAME < 12 && ",
            "NAME < 5 && ",
            "NAME < 12 && ",
            "NAME < 30 && ",
        ]);
        let kind = self.random.below(4);
        let limit = if most.ends_with("length") { limit } else { "" };
        let text = match kind {
            0 => format!("for ({word} NAME = {most}; NAME--;) {{"),
            _ => format!("for ({word} NAME = 0; {limit}NAME < {most}; {by}) {{"),
        };
        self.line(&text.replace("NAME", &name));
        if kind == 0 {
            self.line(&format!(" if (!({name} > -1 && {name} < 60)) break;"));
        }
        self.counters.push(name);
        self.block(depth);
        self.counters.pop();
        self.line("}");
        self.loops -= 1;
    }

    fn function(&mut self) {
        let number = self.function;
        self.names = vec!["p".into(), "q".into()];
        self.counters.clear();
        let strict = if self.random.one_in(3) {
            " \"use strict\";"
        } else {
            ""
        };
        self.line(&format!("function f{number}(p, q, o, t) {{{strict}"));
        self.indent = 1;
        for _ in 0..2 + self.random.below(7) {
            self.statement(0);
        }
        if !self.random.one_in(6) {
            let value = if self.random.one_in(5) {
                self.random
                    .pick(&[
                        "this",
                        "o",
                        "\"text\"",
                        "true",
                        "null",
                        "undefined",
                        "o.list",
                    ])
                    .to_owned()
            } else {
                self.number(1)
            };
            self.line(&format!("return {value};"));
        }
        self.indent = 0;
        self.line("}");
    }

    fn list(&mut self) -> String {
        // Long enough for every index that is written in a program, in one of three.
        let count = if self.random.one_in(3) {
            32 + self.random.below(34)
        } else {
            self.random.below(12)
        };
        let kind = self.random.below(8);
        let mut values = Vec::new();
        for _ in 0..count {
            values.push(match kind {
                0..4 => self.random.pick(SMALL).to_owned(),
                4 | 5 => self.random.pick(NUMBERS).to_owned(),
                6 => format!("{}", self.random.next() as u32),
                _ => self
                    .random
                    .pick(&[
                        "1",
                        "2",
                        "3.5",
                        "undefined",
                        "true",
                        "\"7\"",
                        "null",
                        "",
                        "5",
                        "6",
                    ])
                    .to_owned(),
            });
        }
        format!("[{}]", values.join(", "))
    }

    fn object(&mut self) -> String {
        let mut out = String::new();
        for name in PROPERTIES {
            if self.random.one_in(12) {
                continue;
            }
            let value = match self.random.below(16) {
                0 => self
                    .random
                    .pick(&["undefined", "true", "\"3\"", "null"])
                    .to_owned(),
                1..4 => self.random.pick(NUMBERS).to_owned(),
                _ => self.random.pick(SMALL).to_owned(),
            };
            let _ = write!(out, "{name}: {value}, ");
        }
        let list = self.list();
        format!(
            "{{ {out}on: {}, list: {list} }}",
            self.random.pick(&["true", "false", "true", "0"])
        )
    }

    fn program(seed: u64) -> String {
        let mut random = Random(seed);
        random.next();
        let functions = 1 + random.below(4);
        let mut maker = Self {
            random,
            out: String::new(),
            indent: 0,
            names: Vec::new(),
            counters: Vec::new(),
            next: 0,
            loops: 0,
            function: 0,
            functions,
        };
        let (a, b, c) = (maker.list(), maker.list(), maker.list());
        let (x, y) = (maker.random.pick(NUMBERS), maker.random.pick(SMALL));
        maker.line(&format!(
            "var A = {a}, B = {b}, g0 = {x}; let C = {c}, g1 = {y}; const k0 = {x};"
        ));
        let same = maker.random.pick(&[
            "A",
            "[1, 2, 3]",
            "[4, 5, 6, 7, 8, 9, 1, 2, 3]",
            "[0.5, 1.5, 2]",
        ]);
        maker.line(&format!(
            "var D = {same}, S = \"hello, world\", T = \"\\u00e9\\u20ac\\ud83d\\ude00z\";"
        ));
        maker.line("function show(v, d) {");
        maker.line(
            " if (typeof v === \"number\") return v === 0 && 1 / v < 0 ? \"-0\" : String(v);",
        );
        maker.line(" if (typeof v === \"string\") return JSON.stringify(v);");
        maker.line(" if (typeof v === \"function\") return \"f\";");
        maker.line(" if (v === null || typeof v !== \"object\") return String(v);");
        maker.line(" if (d > 3) return \"..\";");
        maker.line(" var out = Array.isArray(v) ? v.length + \"[\" : \"{\";");
        maker.line(" for (var k in v) out += k + \":\" + show(v[k], d + 1) + \",\";");
        maker.line(" return out + \"]\";");
        maker.line("}");
        let (z, w) = (maker.random.pick(NUMBERS), maker.random.pick(SMALL));
        let closure = maker.random.one_in(2);
        if closure {
            maker.line(&format!(
                "var all = (function () {{ var h0 = {z}; let h1 = {w};"
            ));
        } else {
            maker.line(&format!(
                "var h0 = {z}; let h1 = {w}; var all = (function () {{"
            ));
        }
        maker.names = vec!["x".into(), "y".into()];
        let g = maker
            .number(2)
            .replace("this.", "O.")
            .replace("o.", "O.")
            .replace("t.", "S.");
        maker.line(&format!("function h(x, y) {{ h0 = x + {w}; return {g}; }}"));
        for function in 0..functions {
            maker.function = function;
            maker.function();
        }
        let names: Vec<String> = (0..functions).map(|i| format!("f{i}: f{i}")).collect();
        maker.line(&format!(
            "return {{ {}, state: function () {{ return show([h0, h1], 0); }} }}; }})();",
            names.join(", ")
        ));
        let (o, p) = (maker.object(), maker.object());
        maker.line(&format!("var O = {o}, P = {p};"));
        for i in 0..functions {
            let on = if maker.random.one_in(2) {
                "O"
            } else {
                "Object.prototype"
            };
            maker.line(&format!(
                "Object.defineProperty({on}, \"f{i}\", {{ value: all.f{i}, writable: true, configurable: true }});"
            ));
            maker.line(&format!(
                "if (!P.f{i}) Object.defineProperty(P, \"f{i}\", {{ value: all.f{i}, configurable: true }});"
            ));
        }
        for _ in 0..maker.random.below(3) {
            let text = maker.random.pick(&[
                "Object.freeze(P);",
                "Object.defineProperty(P, \"a\", { get: function () { return 5; }, set: function (v) { g1 = v; } });",
                "Object.defineProperty(O, \"b\", { value: 3, writable: false });",
                "Object.setPrototypeOf(P, O);",
                "Object.preventExtensions(O);",
                "P.list = O.list;",
                "Object.defineProperty(Object.prototype, \"x\", { set: function (v) { g1 = v; }, configurable: true });",
                "Object.prototype.y = 4;",
                "Object.freeze(A);",
                "Object.preventExtensions(B);",
                "A.length = 5;",
                "Array.prototype[20] = 7;",
                "delete P.c;",
                "O.list = A;",
                "Math.floor = function (x) { g1 = 1; return x; };",
                "B[3] = -0;",
                "P = O;",
            ]);
            maker.line(&format!("try {{ {text} }} catch (e) {{}}"));
        }
        maker.line("function go(f, self, p, q, o, t) {");
        maker.line(" var r;");
        maker.line(
            " try { r = show(f.call(self, p, q, o, t), 0); } catch (e) { r = e.name + e.message; }",
        );
        maker.line(" print(r); print(show([A, B, C, D, g0, g1, O, P], 0) + all.state());");
        maker.line("}");
        for round in 0..3 {
            for i in 0..functions {
                for _ in 0..1 + maker.random.below(3) {
                    let pool: &[&str] = if round == 0 { SMALL } else { NUMBERS };
                    let (p, q) = (maker.random.pick(pool), maker.random.pick(pool));
                    let p = if maker.random.one_in(25) {
                        maker
                            .random
                            .pick(&["undefined", "true", "\"4\"", "null", "{}"])
                    } else {
                        p
                    };
                    let (this, o) = maker
                        .random
                        .pick(&["O, P", "O, P", "O, P", "P, O", "O, O"])
                        .split_once(", ")
                        .unwrap_or(("O", "P"));
                    let t = maker.random.pick(&["S", "S", "T", "\"\"", "\"x\" + S"]);
                    maker.line(&format!("go(all.f{i}, {this}, {p}, {q}, {o}, {t});"));
                }
            }
        }
        maker.out
    }
}

thread_local! {
    static PRINTED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The scripts that run now: when each one has to be at its end, and how it is stopped.
/// For a run with the translator also its seed, because a module does not look at the flag.
static RUNNING: Mutex<Vec<(Instant, Arc<AtomicBool>, Option<u64>)>> = Mutex::new(Vec::new());

/// Stops the scripts that take too long.
fn watch() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let now = Instant::now();
            for (end, flag, seed) in RUNNING.lock().expect("no thread has panicked").iter() {
                if now > *end {
                    flag.store(true, Ordering::SeqCst);
                }
                // A module goes on all the same, and its thread would never come back to say so.
                if let Some(seed) = seed
                    && now > *end + GRACE
                {
                    println!("WRONG {seed}: it does not end");
                    std::process::exit(3);
                }
            }
        }
    });
}

/// What the interpreter alone may take. A program that takes longer is not compared.
const PLAIN: Duration = Duration::from_secs(2);
/// After this the program does not end with the translator, which is a difference.
const TRANSLATED: Duration = Duration::from_secs(120);
/// What the interpreter gets to hear the flag. After that it is a module that runs without an end.
const GRACE: Duration = Duration::from_secs(10);

struct Ran {
    printed: String,
    statistics: translate::Statistics,
    stopped: bool,
}

fn run(seed: u64, text: &str, settings: Option<translate::Settings>) -> Ran {
    let mut stopped = false;
    PRINTED.take();
    translate::switch(settings);
    {
        let mut context = Context::default();
        // Nonsense can make a loop endless.
        if settings.is_some_and(|settings| settings.scribble != 0) {
            context
                .runtime_limits_mut()
                .set_loop_iteration_limit(1_000_000);
        }
        let print = NativeFunction::from_fn_ptr(|_, arguments, context| {
            for argument in arguments {
                let text = argument.to_string(context)?.to_std_string_escaped();
                PRINTED.with_borrow_mut(|all| {
                    all.push_str(&text);
                    all.push('\n');
                });
            }
            Ok(JsValue::undefined())
        });
        context
            .register_global_builtin_callable(js_string!("print"), 1, print)
            .expect("a new name");
        let flag = context.interrupt_flag();
        let most = if settings.is_some() {
            TRANSLATED
        } else {
            PLAIN
        };
        let end = Instant::now() + most;
        RUNNING
            .lock()
            .expect("no thread has panicked")
            .push((end, flag.clone(), settings.map(|_| seed)));
        let result = context.eval(Source::from_bytes(text));
        RUNNING
            .lock()
            .expect("no thread has panicked")
            .retain(|(_, other, _)| !Arc::ptr_eq(other, &flag));
        stopped |= Instant::now() > end;
        if let Err(error) = result {
            PRINTED.with_borrow_mut(|all| {
                let _ = writeln!(all, "ERROR {error}");
            });
        }
    }
    let statistics = translate::statistics();
    translate::switch(None);
    Ran {
        printed: PRINTED.take(),
        statistics,
        stopped,
    }
}

fn settings(seed: u64) -> translate::Settings {
    translate::Settings {
        after: 1 + (seed % 3) as u32,
        loops_only: false,
        // As the browser would run them: Pulley, without optimisations.
        check: seed.is_multiple_of(32),
        fault: FAULT.load(Ordering::Relaxed),
        ..translate::Settings::default()
    }
}

static FAULT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[derive(Default)]
struct Sum {
    programs: u64,
    wrong: Vec<(u64, String)>,
    translations: u64,
    runs: u64,
    given_back: u64,
    quick: u64,
    unfit: u64,
    refused: u64,
    collections: u64,
    skipped: u64,
    reasons: BTreeMap<String, u64>,
}

/// Numbers and places out of a reason, so that the same ones count together.
fn short(reason: &str) -> String {
    let reason = reason.split_once(": ").map_or(reason, |(_, rest)| rest);
    let mut out = String::new();
    for letter in reason.chars().take(60) {
        if letter.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
        } else {
            out.push(letter);
        }
    }
    out
}

fn compare(seed: u64, sum: &mut Sum) {
    let text = Maker::program(seed);
    let began = Instant::now();
    let result = catch_unwind(AssertUnwindSafe(|| {
        let plain = run(seed, &text, None);
        (!plain.stopped).then(|| (plain.printed, run(seed, &text, Some(settings(seed)))))
    }));
    sum.programs += 1;
    if began.elapsed() > Duration::from_secs(20) {
        println!("SLOW {seed}: {:?}", began.elapsed());
    }
    let Ok(result) = result else {
        sum.wrong.push((seed, "a panic".into()));
        return;
    };
    let Some((plain, translated)) = result else {
        sum.skipped += 1;
        return;
    };
    if translated.stopped {
        sum.wrong.push((seed, "it does not end".into()));
    }
    let (translated, statistics) = (translated.printed, translated.statistics);
    if plain != translated {
        let line = plain
            .lines()
            .zip(translated.lines())
            .position(|(a, b)| a != b)
            .unwrap_or(usize::MAX);
        sum.wrong.push((seed, format!("line {line}")));
    }
    if statistics.not_clear > 0 {
        sum.wrong.push((seed, "the memory was not clear".into()));
    }
    if statistics.nonsense > 0 {
        sum.wrong.push((seed, "nonsense from the module".into()));
    }
    sum.collections += statistics.collections;
    sum.translations += statistics.translations;
    sum.runs += statistics.runs;
    sum.given_back += statistics.given_back;
    sum.quick += statistics.quick;
    sum.unfit += statistics.unfit;
    sum.refused += statistics.refused;
    for (reason, count) in statistics.reasons {
        // The translator's own faults: they are safe, but there should be none.
        let own = [
            "WRONG MODULE",
            "is not kept",
            "cannot become",
            "nowhere",
            "do not come to rest",
        ];
        if own.iter().any(|own| reason.contains(own)) {
            sum.wrong.push((seed, reason.clone()));
        }
        *sum.reasons.entry(short(&reason)).or_default() += count;
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize| arguments.get(at).and_then(|text| text.parse::<u64>().ok());
    let seed = number(1).expect("a seed");
    watch();
    match arguments[0].as_str() {
        "show" => print!("{}", Maker::program(seed)),
        "one" => {
            let text = Maker::program(seed);
            let mut settings = settings(seed);
            settings.print = true;
            let plain = run(seed, &text, None).printed;
            let Ran {
                printed: translated,
                statistics,
                ..
            } = run(seed, &text, Some(settings));
            println!("{statistics:#?}");
            for (i, (a, b)) in plain.lines().zip(translated.lines()).enumerate() {
                if a != b {
                    println!("line {i}\n  {a}\n  {b}");
                    std::process::exit(1);
                }
            }
            println!("the same, {} lines", plain.lines().count());
        }
        // `scribble FIRST_SEED PROGRAMS [MISTAKE]`: what the modules give back is changed at random. The results are wrong
        // then, but nothing may panic.
        "scribble" => {
            std::panic::set_hook(Box::new(|information| eprintln!("PANIC {information}")));
            FAULT.store(number(3).unwrap_or(0) as u32, Ordering::Relaxed);
            let (mut panics, mut runs, mut nonsense) = (0, 0, 0);
            for seed in seed..seed + number(2).expect("how many programs") {
                let text = Maker::program(seed);
                let mut settings = settings(seed);
                settings.scribble = seed | 1 << 40;
                match catch_unwind(AssertUnwindSafe(|| run(seed, &text, Some(settings)))) {
                    Ok(Ran { statistics, .. }) => {
                        runs += statistics.runs;
                        nonsense += statistics.nonsense;
                    }
                    Err(_) => panics += 1,
                }
            }
            println!("scribbled: runs {runs} refused as nonsense {nonsense} panics {panics}");
            std::process::exit(i32::from(panics > 0));
        }
        // `faults FIRST_SEED PROGRAMS MISTAKE`: builds in one of the mistakes and says in which program it is found.
        "faults" => {
            std::panic::set_hook(Box::new(|_| {}));
            let most = number(2).expect("how many programs at most");
            let fault = number(3).expect("which mistake") as u32;
            FAULT.store(fault, Ordering::Relaxed);
            let (next, done) = (AtomicU64::new(seed), AtomicU64::new(0));
            let found = Mutex::new(Vec::new());
            std::thread::scope(|scope| {
                for _ in 0..std::thread::available_parallelism().map_or(1, usize::from) {
                    let work = || {
                        let mut sum = Sum::default();
                        loop {
                            let seed = next.fetch_add(1, Ordering::Relaxed);
                            let is_found =
                                !found.lock().expect("no thread has panicked").is_empty();
                            if seed >= arguments[1].parse::<u64>().unwrap_or(0) + most || is_found {
                                break;
                            }
                            compare(seed, &mut sum);
                            done.fetch_add(1, Ordering::Relaxed);
                            if !sum.wrong.is_empty() {
                                found
                                    .lock()
                                    .expect("no thread has panicked")
                                    .append(&mut sum.wrong);
                            }
                        }
                    };
                    std::thread::Builder::new()
                        .stack_size(64 << 20)
                        .spawn_scoped(scope, work)
                        .expect("a thread");
                }
            });
            let done = done.into_inner();
            match found
                .into_inner()
                .expect("no thread has panicked")
                .iter()
                .min()
            {
                Some((seed, what)) => {
                    println!("mistake {fault}: found within {done} programs ({seed}: {what})")
                }
                None => println!("mistake {fault}: not found in {done} programs"),
            }
        }
        "run" => {
            let end = Instant::now() + Duration::from_secs(number(2).expect("seconds"));
            let threads = number(3).unwrap_or(1);
            let next = AtomicU64::new(seed);
            let all = Mutex::new(Sum::default());
            std::panic::set_hook(Box::new(|information| eprintln!("PANIC {information}")));
            std::thread::scope(|scope| {
                for _ in 0..threads {
                    let work = || {
                        let mut sum = Sum::default();
                        while Instant::now() < end {
                            let seed = next.fetch_add(1, Ordering::Relaxed);
                            let before = sum.wrong.len();
                            compare(seed, &mut sum);
                            for (seed, what) in &sum.wrong[before..] {
                                println!("WRONG {seed}: {what}");
                            }
                        }
                        let mut all = all.lock().expect("no thread has panicked");
                        all.programs += sum.programs;
                        all.wrong.extend(sum.wrong);
                        all.translations += sum.translations;
                        all.runs += sum.runs;
                        all.given_back += sum.given_back;
                        all.quick += sum.quick;
                        all.unfit += sum.unfit;
                        all.refused += sum.refused;
                        all.collections += sum.collections;
                        all.skipped += sum.skipped;
                        for (reason, count) in sum.reasons {
                            *all.reasons.entry(reason).or_default() += count;
                        }
                    };
                    std::thread::Builder::new()
                        .stack_size(64 << 20)
                        .spawn_scoped(scope, work)
                        .expect("a thread");
                }
            });
            let all = all.into_inner().expect("no thread has panicked");
            println!(
                "programs {} wrong {} translations {} runs {} given-back {} quick {} unfit {} refused {} collections {} too-long {}",
                all.programs,
                all.wrong.len(),
                all.translations,
                all.runs,
                all.given_back,
                all.quick,
                all.unfit,
                all.refused,
                all.collections,
                all.skipped
            );
            let mut reasons: Vec<_> = all.reasons.into_iter().collect();
            reasons.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
            for (reason, count) in reasons.iter().take(60) {
                println!("{count:>9} {reason}");
            }
            if !all.wrong.is_empty() {
                std::process::exit(1);
            }
        }
        _ => panic!("run, show, one, faults or scribble"),
    }
}
