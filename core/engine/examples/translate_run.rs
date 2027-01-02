//! TRIAL (issue 2678 of the browser): runs one script, with or without the translator. For measuring only.
//!
//! `translate_run FILE [pulley|native] [optimised] [anew] [print] [all] [after=N]`. Without `pulley` or `native` the translator is off.

use boa_engine::{Context, JsValue, NativeFunction, Source, js_string, translate};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let has = |word: &str| arguments.iter().any(|argument| argument == word);
    let text = std::fs::read(&arguments[0]).expect("a file");
    if has("pulley") || has("native") {
        translate::switch(Some(translate::Settings {
            after: arguments
                .iter()
                .find_map(|argument| argument.strip_prefix("after=")?.parse().ok())
                .unwrap_or(2),
            loops_only: !has("all"),
            native: has("native"),
            optimised: has("optimised"),
            print: has("print"),
            fault: if has("anew") { 99 } else { 0 },
            ..translate::Settings::default()
        }));
    }
    let mut context = Context::default();
    // As the browser sets them, roughly.
    context.runtime_limits_mut().set_recursion_limit(10_000);
    context.runtime_limits_mut().set_stack_size_limit(1_000_000);
    let print = NativeFunction::from_fn_ptr(|_, arguments, context| {
        for argument in arguments {
            println!("{}", argument.to_string(context)?.to_std_string_escaped());
        }
        Ok(JsValue::undefined())
    });
    context
        .register_global_builtin_callable(js_string!("print"), 1, print)
        .expect("a new name");
    let result = context.eval(Source::from_bytes(&text));
    if has("print") {
        eprintln!("{:#?}", translate::statistics());
    }
    translate::switch(None);
    if let Err(error) = result {
        println!("ERROR {error}");
        std::process::exit(1);
    }
}
