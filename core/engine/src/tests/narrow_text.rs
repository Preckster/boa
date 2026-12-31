//! A text whose code units all fit into one byte is kept with one byte each: `narrow-text`. No script can
//! tell the two forms apart.

use crate::{
    Context, Module, Source, bytecompiler::COPIED, script::Script, spanned_source_text::SourceText,
};
use boa_string::JsStrVariant;
use std::num::NonZeroU64;

/// The engine's text of `text`, as the lexer collects it.
fn kept(text: &[u16]) -> SourceText {
    let mut collected = boa_ast::SourceText::with_capacity(0);
    collected.collect_code_units(text);
    SourceText::new(collected)
}

#[test]
fn a_text_has_one_byte_for_each_code_unit_where_that_is_possible() {
    // Lengths and places around the ends of the blocks that are looked at together.
    for length in [0, 1, 63, 64, 65, 128, 200] {
        let narrow: Vec<u16> = (0..length).map(|at| 0xFF - (at % 0x80)).collect();
        let text = kept(&narrow);
        assert!(matches!(text.text().variant(), JsStrVariant::Latin1(_)));
        assert_eq!(*text.units(), *narrow);
        assert!(text.is(&narrow));
        assert_eq!(text.bytes() - kept(&[]).bytes(), narrow.len());
        for at in 0..narrow.len() {
            // Another low byte, and the same low byte with a high one.
            for change in [1, 0x100] {
                let mut other = narrow.clone();
                other[at] ^= change;
                assert!(!text.is(&other), "{length} {at} {change}");
            }
            let mut wide = narrow.clone();
            wide[at] = 0x100;
            let text = kept(&wide);
            assert!(matches!(text.text().variant(), JsStrVariant::Utf16(_)));
            assert_eq!(*text.units(), *wide);
            assert!(text.is(&wide) && !text.is(&narrow));
            assert_eq!(text.bytes() - kept(&[]).bytes(), 2 * wide.len());
        }
        let mut longer = narrow.clone();
        longer.push(0);
        assert!(!text.is(&longer));
    }
}

/// Characters of one byte only, of two bytes in the source, and of two code units.
const CHARACTERS: [&str; 5] = ["a", "\u{e9}\u{ff}", "\u{100}", "\u{2603}", "\u{1f600}"];

fn context() -> Context {
    let mut context = Context::default();
    context.set_late_functions(true);
    context
}

fn run(context: &mut Context, script: &str) -> String {
    context
        .eval(Source::from_bytes(script))
        .and_then(|value| value.to_string(context))
        .map_or_else(
            |error| error.to_string(),
            |value| value.to_std_string_escaped(),
        )
}

fn run_in_new_realm(context: &mut Context, script: &str) -> String {
    let realm = context.create_realm().unwrap();
    realm.set_reader_group(NonZeroU64::MIN);
    let outer = context.enter_realm(realm);
    let result = run(context, script);
    context.enter_realm(outer);
    result
}

#[test]
fn a_function_gives_its_text_and_runs_in_both_forms() {
    for characters in CHARACTERS {
        let function = format!(
            "function f(a) {{ /* {characters} */ return function g() {{ return a + '{characters}'; }}; }}"
        );
        // Long enough to be kept, so that the later realms read what was read before.
        let script = format!(
            "//{}\n{function}\n[f.toString(), f(1).toString(), f(1)(), \
             (class {{ m() {{ return '{characters}'; }} }}).toString()].join('|')",
            "-".repeat(1100)
        );
        let expected = format!(
            "{function}|function g() {{ return a + '{characters}'; }}|1{characters}|\
             class {{ m() {{ return '{characters}'; }} }}"
        );
        let mut context = context();
        for reading in 0..4 {
            assert_eq!(
                run_in_new_realm(&mut context, &script),
                expected,
                "{characters} {reading}"
            );
        }
    }
}

#[test]
fn a_function_takes_the_code_of_the_same_text_in_a_text_of_the_other_form() {
    let function = "function f(a) { return a + '\u{e9}'; }";
    let narrow = format!("{function} f(1)");
    let wide = format!("/* \u{100} */ {function} f(1)");
    for scripts in [[&narrow, &wide], [&wide, &narrow]] {
        let mut context = context();
        assert_eq!(run_in_new_realm(&mut context, scripts[0]), "1\u{e9}");
        let before = COPIED.get();
        assert_eq!(run_in_new_realm(&mut context, scripts[1]), "1\u{e9}");
        assert_eq!(COPIED.get() - before, 1, "{}", scripts[1]);
    }
}

#[test]
fn an_error_has_the_same_place_in_both_forms() {
    let place = |comment: &str, late: bool| {
        let mut context = Context::default();
        context.set_late_functions(late);
        let script = format!(
            "/* {comment} */ function f() {{\n  '\u{e9}\u{e9}'; missing(); }}\n\
             try {{ f(); }} catch (error) {{ error.stack }}"
        );
        run(&mut context, &script)
    };
    let narrow = place("\u{e9}", true);
    assert!(narrow.contains(":2:"), "{narrow}");
    assert_eq!(narrow, place("\u{100}", true));
    assert_eq!(narrow, place("\u{e9}", false));
}

#[test]
fn a_script_and_a_module_of_both_forms_are_read_late() {
    for characters in CHARACTERS {
        let mut context = context();
        let text = format!("function f() {{ return '{characters}'; }} f.toString() + f()");
        let script = Script::parse(Source::from_bytes(&text), None, &mut context).unwrap();
        let value = script.evaluate(&mut context).unwrap();
        assert_eq!(
            value
                .to_string(&mut context)
                .unwrap()
                .to_std_string_escaped(),
            format!("function f() {{ return '{characters}'; }}{characters}")
        );

        let text = format!(
            "export function f() {{ return '{characters}'; }} globalThis.said = f.toString() + f();"
        );
        let module = Module::parse(Source::from_bytes(&text), None, &mut context).unwrap();
        drop(module.load_link_evaluate(&mut context));
        context.run_jobs().unwrap();
        assert_eq!(
            run(&mut context, "said"),
            format!("function f() {{ return '{characters}'; }}{characters}")
        );
    }
}
