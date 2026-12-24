#[test]
fn compile_bytecode() {
    use boa_engine::{Context, Script, Source};
    use insta::glob;

    glob!("../scripts/", "**/*.js", |path| {
        let context = &mut Context::default();
        // The snapshots show the code of the functions too, not only that they wait for their first call.
        context.set_late_functions(false);
        let source = Source::from_filepath(path).expect("Could not load source");
        let script = Script::parse(source, None, context).unwrap();
        let output = script.codeblock(context).unwrap().to_string();
        insta::assert_snapshot!(output);
    });
}
