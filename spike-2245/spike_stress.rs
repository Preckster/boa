//! SPIKE (#2245): runs one script with a collection at every allocation, to test frames that borrow.
//! `spike_stress none|full|young FILE`.
use boa_engine::{Context, JsValue, NativeFunction, Source, js_string};

fn main() {
    let mode = std::env::args().nth(1).expect("a mode");
    let path = std::env::args().nth(2).expect("a file");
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
    match mode.as_str() {
        "none" => {}
        "full" => {
            boa_gc::control::set_growth(false);
            boa_gc::control::set_threshold(0);
        }
        "young" => boa_gc::control::set_young(0),
        other => panic!("unknown mode {other}"),
    }
    let result = context.eval(Source::from_bytes(&text));
    context.run_jobs().expect("jobs run");
    match result {
        Ok(value) => println!(
            "result {}",
            value
                .to_string(&mut context)
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default()
        ),
        Err(error) => println!("error {error}"),
    }
    println!("collections {}", boa_gc::control::collections());
}
