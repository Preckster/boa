//! The internal slots that an embedder reads to copy a value.

use boa_engine::builtins::array_buffer::ArrayBuffer;
use boa_engine::builtins::dataview::DataView;
use boa_engine::builtins::regexp::RegExp;
use boa_engine::builtins::typed_array::TypedArray;
use boa_engine::{Context, JsObject, Source};

fn object(context: &mut Context, source: &str) -> JsObject {
    context
        .eval(Source::from_bytes(source))
        .unwrap()
        .as_object()
        .unwrap()
}

#[test]
fn the_slots_of_a_regexp_do_not_ask_the_script() {
    let context = &mut Context::default();
    let regexp = object(
        context,
        "Object.defineProperty(RegExp.prototype, 'flags', { get() { return 'x' } }); /a\\//gv",
    );
    let regexp = regexp.downcast_ref::<RegExp>().unwrap();
    assert_eq!(regexp.original_source().to_std_string_escaped(), "a\\/");
    assert_eq!(regexp.original_flags().to_std_string_escaped(), "gv");
}

#[test]
fn buffers_and_views_tell_what_follows_the_length() {
    let context = &mut Context::default();
    let fixed = object(context, "new ArrayBuffer(4)");
    let resizable = object(
        context,
        "var b = new ArrayBuffer(4, { maxByteLength: 8 }); b",
    );
    let max = |o: &JsObject| o.downcast_ref::<ArrayBuffer>().unwrap().max_byte_length();
    assert_eq!(max(&fixed), None);
    assert_eq!(max(&resizable), Some(8));
    for (source, auto) in [
        ("new Uint8Array(b, 1)", true),
        ("new Uint8Array(b, 1, 2)", false),
    ] {
        let view = object(context, source);
        assert_eq!(
            view.downcast_ref::<TypedArray>().unwrap().is_auto_length(),
            auto
        );
    }
    for (source, auto) in [
        ("new DataView(b, 1)", true),
        ("new DataView(b, 1, 2)", false),
    ] {
        let view = object(context, source);
        let view = view.downcast_ref::<DataView>().unwrap();
        assert_eq!((view.byte_offset(), view.is_auto_length()), (1, auto));
    }
}
