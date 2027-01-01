//! TRIAL (#561): runs one script with the features of the browser (no `trace`). For measuring only.
use boa_engine::{Context, JsArgs, JsValue, NativeFunction, Source, hot_trial, js_string};

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let text = std::fs::read(path).expect("readable");
    let mut context = Context::default();
    // As the browser sets them, roughly: the kernels do not reach them.
    context.runtime_limits_mut().set_recursion_limit(10_000);
    context.runtime_limits_mut().set_stack_size_limit(1_000_000);
    let functions = [
        (
            js_string!("print"),
            NativeFunction::from_fn_ptr(|_, args, context| {
                for arg in args {
                    println!("{}", arg.to_string(context)?.to_std_string_escaped());
                }
                Ok(JsValue::undefined())
            }),
        ),
        (js_string!("hotNothing"), NativeFunction::from_fn_ptr(|_, _, _| Ok(JsValue::undefined()))),
        (
            js_string!("hotEnter"),
            NativeFunction::from_fn_ptr(|_, _, _| {
                hot_trial::enter();
                Ok(JsValue::undefined())
            }),
        ),
        (
            js_string!("hotOut"),
            NativeFunction::from_fn_ptr(|_, args, context| {
                hot_trial::out(args.get_or_undefined(0).to_i32(context)?);
                Ok(JsValue::undefined())
            }),
        ),
    ];
    for (name, function) in functions {
        context.register_global_builtin_callable(name, 1, function).expect("new name");
    }
    if let Err(error) = context.eval(Source::from_bytes(&text)) {
        println!("ERROR {error}");
        std::process::exit(1);
    }
}
