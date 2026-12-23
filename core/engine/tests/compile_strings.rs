//! What the host is told when script asks to compile a string, and what it can answer (the hooks
//! `ensure_can_compile_strings` and `get_code_for_eval`).
#![allow(unused_crate_dependencies)]

use std::{cell::RefCell, rc::Rc};

use boa_engine::{
    Context, JsNativeError, JsResult, JsString, JsValue, Source,
    context::{CompilationType, CompileStrings, ContextBuilder, HostHooks},
    js_string,
    object::JsObject,
    property::PropertyKey,
    realm::Realm,
};

#[derive(Default)]
struct Hooks {
    /// One line for each call of `ensure_can_compile_strings`.
    asked: RefCell<Vec<String>>,
    refuse: bool,
}

fn text(string: &JsString) -> String {
    string.to_std_string_escaped()
}

impl HostHooks for Hooks {
    fn ensure_can_compile_strings(
        &self,
        _realm: Realm,
        strings: &CompileStrings<'_>,
        _context: &mut Context,
    ) -> JsResult<()> {
        let kind = match strings.compilation_type {
            CompilationType::DirectEval => "direct",
            CompilationType::IndirectEval => "indirect",
            CompilationType::Function => "function",
        };
        let parameters: Vec<_> = strings.parameter_strings.iter().map(text).collect();
        let arguments: Vec<_> = strings
            .parameter_args
            .iter()
            .map(JsValue::type_of)
            .collect();
        self.asked.borrow_mut().push(format!(
            "{kind} {parameters:?} {arguments:?} {:?} {:?} {}",
            text(strings.body_string),
            text(strings.code_string),
            strings.body_arg.type_of(),
        ));
        if self.refuse {
            return Err(JsNativeError::eval().with_message("refused").into());
        }
        Ok(())
    }

    /// An object with a property `code` stands for that text.
    fn get_code_for_eval(&self, argument: &JsObject, context: &mut Context) -> Option<JsString> {
        argument
            .get(PropertyKey::from(js_string!("code")), context)
            .ok()?
            .as_string()
    }
}

fn run(refuse: bool, script: &str) -> (JsValue, Vec<String>) {
    let hooks = Rc::new(Hooks {
        refuse,
        ..Hooks::default()
    });
    let mut context = ContextBuilder::new()
        .host_hooks(hooks.clone())
        .build()
        .expect("a context");
    let value = context
        .eval(Source::from_bytes(script))
        .expect("the script runs");
    let asked = hooks.asked.borrow().clone();
    (value, asked)
}

fn asked(script: &str) -> Vec<String> {
    run(false, script).1
}

#[test]
fn eval_says_whether_it_is_direct() {
    assert_eq!(
        asked("eval('1'); (0, eval)('2'); eval(...['3'])"),
        [
            r#"direct [] [] "1" "1" string"#,
            r#"indirect [] [] "2" "2" string"#,
            r#"direct [] [] "3" "3" string"#,
        ]
    );
}

#[test]
fn a_constructor_gives_its_source_text_and_its_arguments() {
    assert_eq!(
        asked("Function('a', {toString() { return 'b' }}, 'return 1')"),
        [concat!(
            r#"function ["a", "b"] ["string", "object"] "return 1" "#,
            r#""function anonymous(a,b\n) {\nreturn 1\n}" string"#
        )]
    );
    assert_eq!(
        asked("Function()"),
        [r#"function [] [] "" "function anonymous(\n) {\n\n}" undefined"#]
    );
    assert_eq!(
        asked("new Function({toString() { return '' }})"),
        [r#"function [] [] "" "function anonymous(\n) {\n\n}" object"#]
    );
}

#[test]
fn each_kind_of_constructor_has_its_prefix() {
    let asked = asked(
        "const of = f => Object.getPrototypeOf(f).constructor;
         of(async function () {})();
         of(function* () {})();
         of(async function* () {})();",
    );
    for (line, prefix) in asked
        .iter()
        .zip(["async function", "function*", "async function*"])
    {
        assert!(
            line.contains(&format!(r#""{prefix} anonymous(\n) {{\n\n}}""#)),
            "{line}"
        );
    }
    assert_eq!(asked.len(), 3);
}

#[test]
fn a_refusal_is_thrown_and_nothing_runs() {
    let (value, asked) = run(
        true,
        "var ran = 0;
         const of = f => Object.getPrototypeOf(f).constructor;
         const tries = [
             () => eval('ran = 1'),
             () => (0, eval)('ran = 1'),
             () => eval({code: 'ran = 1'}),
             () => Function('ran = 1')(),
             () => of(async function () {})('ran = 1')(),
             () => of(function* () {})('ran = 1')().next(),
             () => of(async function* () {})('ran = 1')().next(),
         ];
         let refused = 0;
         for (const one of tries) {
             try { one() } catch (error) { refused += error instanceof EvalError }
         }
         `${refused} ${ran}`",
    );
    assert_eq!(value, JsValue::from(js_string!("7 0")));
    assert_eq!(asked.len(), 7);
}

#[test]
fn eval_compiles_the_code_of_an_object() {
    let (value, asked) = run(
        false,
        "const object = {code: '6 * 7'};
         const other = {};
         `${eval(object)} ${(0, eval)(object)} ${eval(other) === other} ${eval(5)}`",
    );
    assert_eq!(value, JsValue::from(js_string!("42 42 true 5")));
    assert_eq!(
        asked,
        [
            r#"direct [] [] "6 * 7" "6 * 7" object"#,
            r#"indirect [] [] "6 * 7" "6 * 7" object"#,
        ]
    );
}
