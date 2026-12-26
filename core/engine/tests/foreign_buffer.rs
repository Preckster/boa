//! An `ArrayBuffer` over memory of the host (`JsArrayBuffer::from_foreign`), with a collection at
//! every allocation. The memory is freed by `release`, so that a use after it is a use after a free.

#![allow(unused_crate_dependencies, clippy::cast_possible_truncation)]

use std::{cell::Cell, ptr::NonNull, rc::Rc};

use boa_engine::{
    Context, JsValue, Source, js_string, object::builtins::JsArrayBuffer, property::Attribute,
};

/// Sixteen bytes of the host: 0, 1, ... 15. `released` counts the calls of `release`, which frees
/// them.
fn host_buffer(
    offset: usize,
    len: usize,
    key: JsValue,
    context: &mut Context,
) -> (
    boa_engine::JsResult<JsArrayBuffer>,
    NonNull<u8>,
    Rc<Cell<u32>>,
) {
    let memory: Box<[u64; 2]> = Box::new([
        u64::from_le_bytes([0, 1, 2, 3, 4, 5, 6, 7]),
        u64::from_le_bytes([8, 9, 10, 11, 12, 13, 14, 15]),
    ]);
    let memory = Box::into_raw(memory);
    let start = NonNull::new(memory.cast::<u8>()).expect("a box");
    let released = Rc::new(Cell::new(0));
    let release = {
        let released = released.clone();
        move || {
            released.set(released.get() + 1);
            // SAFETY: the box of above, and `release` is called once.
            drop(unsafe { Box::from_raw(memory) });
        }
    };
    // SAFETY: `offset + len` is inside the sixteen bytes in every test, which live until `release`.
    let buffer =
        unsafe { JsArrayBuffer::from_foreign(start.add(offset), len, release, key, context) };
    (buffer, start, released)
}

fn collect_always() {
    boa_gc::control::set_threshold(0);
    boa_gc::control::set_growth(false);
}

fn expose(buffer: &JsArrayBuffer, context: &mut Context) {
    context
        .register_global_property(js_string!("buffer"), buffer.clone(), Attribute::all())
        .expect("a new global");
}

fn eval(script: &str, context: &mut Context) -> String {
    let value = context.eval(Source::from_bytes(script)).expect(script);
    value
        .to_string(context)
        .expect("a string")
        .to_std_string_escaped()
}

#[test]
fn script_reads_and_writes_the_bytes_of_the_host() {
    collect_always();
    let context = &mut Context::default();
    let (buffer, start, released) = host_buffer(8, 8, JsValue::undefined(), context);
    expose(&buffer.expect("a buffer"), context);

    assert_eq!(
        eval("new Uint8Array(buffer).join()", context),
        "8,9,10,11,12,13,14,15"
    );
    eval("new Uint8Array(buffer)[1] = 99", context);
    // SAFETY: not released, and the engine is not running.
    assert_eq!(unsafe { start.add(9).read() }, 99);
    // SAFETY: as above.
    unsafe { start.add(10).write(77) };
    assert_eq!(eval("new DataView(buffer).getUint8(2)", context), "77");
    assert_eq!(eval("buffer.resizable", context), "false");
    assert_eq!(released.get(), 0);
}

#[test]
fn a_discarded_buffer_is_empty_and_gives_the_bytes_back_once() {
    collect_always();
    let context = &mut Context::default();
    let (buffer, _, released) = host_buffer(0, 16, JsValue::undefined(), context);
    let buffer = buffer.expect("a buffer");
    expose(&buffer, context);
    eval(
        "var bytes = new Uint8Array(buffer); var view = new DataView(buffer)",
        context,
    );

    buffer.discard(&JsValue::undefined()).expect("no key");
    assert_eq!(released.get(), 1);
    assert_eq!(
        eval(
            "[buffer.byteLength, bytes.length, bytes[0], (bytes[0] = 1, bytes[0])].join()",
            context
        ),
        "0,0,,"
    );
    assert_eq!(
        eval(
            "try { view.getUint8(0) } catch (e) { e.constructor.name }",
            context
        ),
        "TypeError"
    );
    assert_eq!(
        eval(
            "try { buffer.slice() } catch (e) { e.constructor.name }",
            context
        ),
        "TypeError"
    );
    assert!(buffer.data().is_none());

    buffer
        .discard(&JsValue::undefined())
        .expect("stays detached");
    boa_gc::force_collect();
    assert_eq!(released.get(), 1);
}

#[test]
fn detach_gives_a_copy_and_releases() {
    collect_always();
    let context = &mut Context::default();
    let (buffer, _, released) = host_buffer(0, 4, JsValue::undefined(), context);
    let bytes = buffer
        .expect("a buffer")
        .detach(&JsValue::undefined())
        .expect("no key");
    assert_eq!(released.get(), 1);
    assert_eq!(bytes.as_slice(), &[0, 1, 2, 3]);
}

#[test]
fn a_copy_of_script_owns_its_bytes() {
    collect_always();
    let context = &mut Context::default();
    let (buffer, _, released) = host_buffer(0, 4, JsValue::undefined(), context);
    let buffer = buffer.expect("a buffer");
    expose(&buffer, context);
    eval("var copy = buffer.slice(1)", context);
    buffer.discard(&JsValue::undefined()).expect("no key");
    assert_eq!(released.get(), 1);
    assert_eq!(eval("new Uint8Array(copy).join()", context), "1,2,3");
}

#[test]
fn a_key_keeps_the_buffer_attached() {
    collect_always();
    let context = &mut Context::default();
    let key = JsValue::from(js_string!("the host's"));
    let (buffer, _, released) = host_buffer(0, 4, key.clone(), context);
    let buffer = buffer.expect("a buffer");
    assert!(buffer.discard(&JsValue::undefined()).is_err());
    assert!(buffer.detach(&JsValue::undefined()).is_err());
    assert_eq!(released.get(), 0);
    assert_eq!(buffer.byte_length(), 4);
    buffer.discard(&key).expect("the key");
    assert_eq!(released.get(), 1);
}

#[test]
fn a_collected_buffer_gives_the_bytes_back() {
    collect_always();
    let context = &mut Context::default();
    let (buffer, _, released) = host_buffer(0, 16, JsValue::undefined(), context);
    let buffer = buffer.expect("a buffer");
    expose(&buffer, context);
    eval("var view = new Uint32Array(buffer)", context);
    drop(buffer);
    eval("delete globalThis.buffer; buffer = undefined", context);

    // The view keeps the buffer, and the buffer the bytes.
    boa_gc::force_collect();
    assert_eq!(released.get(), 0);
    assert_eq!(eval("view[0]", context), "50462976");

    eval("view = undefined", context);
    boa_gc::force_collect();
    boa_gc::force_collect();
    assert_eq!(released.get(), 1);
}

/// An empty `Vec` or slice gives an address that is not aligned to 8 bytes.
#[test]
fn empty_memory_of_any_address_is_taken_and_given_back_once() {
    collect_always();
    let context = &mut Context::default();
    let empty: Vec<u8> = Vec::new();
    let start = NonNull::new(empty.as_ptr().cast_mut()).expect("not null");
    let released = Rc::new(Cell::new(0));
    let release = {
        let released = released.clone();
        move || released.set(released.get() + 1)
    };
    // SAFETY: there are no bytes.
    let buffer =
        unsafe { JsArrayBuffer::from_foreign(start, 0, release, JsValue::undefined(), context) }
            .expect("a buffer");
    expose(&buffer, context);

    assert_eq!(
        eval(
            "[buffer.byteLength, new Uint8Array(buffer).length, new Float64Array(buffer).length, \
             new DataView(buffer).byteLength, buffer.slice().byteLength].join()",
            context
        ),
        "0,0,0,0,0"
    );
    assert_eq!(released.get(), 0);
    buffer.discard(&JsValue::undefined()).expect("no key");
    assert_eq!(released.get(), 1);
}

#[test]
fn memory_that_is_not_aligned_is_refused_and_given_back() {
    let context = &mut Context::default();
    let (buffer, _, released) = host_buffer(1, 4, JsValue::undefined(), context);
    assert!(buffer.is_err());
    assert_eq!(released.get(), 1);
}
