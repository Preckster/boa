//! Runs one script with the features of the browser (no `trace`). For measuring only.
use boa_engine::{Context, JsValue, NativeFunction, Source, js_string};

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let text = std::fs::read(path).expect("readable");
    let mut context = Context::default();
    context
        .register_global_builtin_callable(
            js_string!("print"),
            1,
            NativeFunction::from_fn_ptr(|_, args, context| {
                for arg in args {
                    println!("{}", arg.to_string(context)?.to_std_string_escaped());
                }
                Ok(JsValue::undefined())
            }),
        )
        .expect("new name");
    context
        .eval(Source::from_bytes("var console = { log: print };"))
        .expect("runs");
    context.eval(Source::from_bytes(&text)).expect("runs");
}
