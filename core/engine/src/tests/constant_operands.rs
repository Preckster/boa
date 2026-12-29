//! A whole number written as the right operand is held by the instruction (topic `constant-operands`).

use crate::{Context, JsValue, Script, Source, optimizer::OptimizerOptions};

/// Each case twice: with the number written there, and with the number in a variable, which takes the other
/// instruction. Both give the same value, or both throw the same kind of error.
#[test]
fn a_written_whole_number_gives_what_a_variable_gives() {
    let script = r#"
        var lefts = [
            "0", "1", "-1", "7", "2147483647", "-2147483648", "4294967295", "4294967296",
            "0.5", "-0", "NaN", "Infinity", "'5'", "'a'", "true", "null", "undefined",
            "({ valueOf: function () { return 9; } })",
            "({ toString: function () { return 'x'; } })",
            "5n", "Symbol()",
        ];
        var rights = [0, 1, 2, 5, 31, 32, 33, 127, 128, 32767, 65536, 2147483647];
        var ops = ["+", "-", "&", "<<", ">>", ">>>"];
        function outcome(body, a, b) {
            try {
                var value = new Function("a", "b", body)(a, b);
                return Object.is(value, -0) ? "-0" : typeof value + " " + String(value);
            } catch (error) {
                return "throws " + error.constructor.name;
            }
        }
        var wrong = [];
        for (var l of lefts) {
            var a = eval(l);
            for (var b of rights) {
                for (var op of ops) {
                    var written = outcome("return a " + op + " " + b + ";", a, b);
                    var held = outcome("return a " + op + " b;", a, b);
                    var assigned = outcome("a " + op + "= " + b + "; return a;", a, b);
                    if (written !== held || assigned !== held) {
                        wrong.push(l + " " + op + " " + b + ": " + written + ", " + assigned + ", " + held);
                    }
                }
            }
        }
        wrong.join("; ");
    "#;
    let mut context = Context::default();
    let wrong = context.eval(Source::from_bytes(script)).expect("runs");
    assert_eq!(wrong, JsValue::from(crate::js_string!("")));
}

/// The listing of the first function that `source` declares, and the value of the whole script.
fn listing(source: &str, options: OptimizerOptions) -> (String, JsValue) {
    let context = &mut Context::default();
    context.set_optimizer_options(options);
    // Otherwise a function is compiled at its first call.
    context.set_late_functions(false);
    let script = Script::parse(Source::from_bytes(source), None, context).expect("parses");
    let code = script.codeblock(context).expect("compiles");
    let function = code
        .constants
        .iter()
        .find_map(|constant| match constant {
            crate::vm::Constant::Function(function) => Some(function.to_string()),
            _ => None,
        })
        .expect("a function");
    (function, script.evaluate(context).expect("runs"))
}

fn count(listing: &str, opcode: &str) -> usize {
    listing
        .split_whitespace()
        .filter(|word| *word == opcode)
        .count()
}

const INT_OPCODES: [&str; 6] = [
    "AddInt",
    "SubInt",
    "BitAndInt",
    "ShiftLeftInt",
    "ShiftRightInt",
    "UnsignedShiftRightInt",
];

#[test]
fn a_written_whole_number_is_held_by_the_instruction() {
    let source = "function f(a) {
        a + 7; a - 7; a & 7; a << 7; a >> 7; a >>> 7;
        a += 7; a -= 7; a &= 7; a <<= 7; a >>= 7; a >>>= 7;
    }";
    let (listing, _) = listing(source, OptimizerOptions::empty());
    for opcode in INT_OPCODES {
        assert_eq!(count(&listing, opcode), 2, "{opcode}\n{listing}");
    }
}

/// Only the optimiser makes a negative number a written one.
#[test]
fn a_negative_number_keeps_its_sign() {
    let source = "
        function f(a) { return [a + -5, a - -5, a & -5, a << -5, a >> -5, a >>> -5].join(); }
        function g(a, b) { return [a + b, a - b, a & b, a << b, a >> b, a >>> b].join(); }
        [0, 3, -3, 1.5, 2147483647, '8'].filter(a => f(a) !== g(a, -5)).join()
    ";
    let (listing, wrong) = listing(source, OptimizerOptions::OPTIMIZE_ALL);
    for opcode in INT_OPCODES {
        assert_eq!(count(&listing, opcode), 1, "{opcode}\n{listing}");
    }
    assert_eq!(wrong, JsValue::from(crate::js_string!("")));
}
