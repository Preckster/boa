//! A whole number written as the right operand is held by the instruction (topic `constant-operands`).

use crate::{Context, JsValue, Source};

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
