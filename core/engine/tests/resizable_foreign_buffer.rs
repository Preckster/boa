//! A resizable `ArrayBuffer` over memory of the host (`JsArrayBuffer::from_foreign_resizable`),
//! with a collection at every allocation. The memory is freed by `release`, so that a use after it
//! is a use after a free.

#![allow(unused_crate_dependencies, clippy::cast_possible_truncation)]

use std::{cell::Cell, ptr::NonNull, rc::Rc};

use boa_engine::{
    Context, JsNativeError, JsResult, JsValue, Source, js_string,
    object::builtins::{JsArray, JsArrayBuffer},
    property::Attribute,
};

fn eval(script: &str, context: &mut Context) -> String {
    let value = context.eval(Source::from_bytes(script)).expect(script);
    value
        .to_string(context)
        .expect("a string")
        .to_std_string_escaped()
}

/// The name of the error that `script` throws.
fn thrown(script: &str, context: &mut Context) -> String {
    eval(
        &format!("try {{ {script}; 'none' }} catch (e) {{ e.constructor.name }}"),
        context,
    )
}

/// What a host does for a resizable buffer. The key is an array that holds the buffer, so that the
/// function, which holds nothing, finds it. It takes whole eights of bytes.
fn resize_in_eights(key: &JsValue, len: u64, context: &mut Context) -> JsResult<()> {
    if !len.is_multiple_of(8) {
        return Err(JsNativeError::range().with_message("eights").into());
    }
    let holder = key.as_object().expect("the holder");
    let buffer = holder.get(0, context)?.as_object().expect("the buffer");
    let buffer = JsArrayBuffer::from_object(buffer)?;
    // SAFETY: at most the maximum, which is inside the bytes of `resizable`.
    unsafe { buffer.set_foreign_len(len as usize, key) }
}

/// A resizable buffer over the first `len` of 32 bytes of the host, its key, and how often
/// `release`, which frees the bytes, was called. Script knows the buffer as `buffer`.
fn resizable(len: usize, context: &mut Context) -> (JsArrayBuffer, JsValue, Rc<Cell<u32>>) {
    boa_gc::control::set_threshold(0);
    boa_gc::control::set_growth(false);

    let memory = Box::into_raw(Box::new([0_u64; 4]));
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
    let holder = JsArray::new(context).expect("an array");
    let key = JsValue::from(holder.clone());
    // SAFETY: the 32 bytes, which are the maximum, live until `release`.
    let buffer = unsafe {
        JsArrayBuffer::from_foreign_resizable(
            start,
            len,
            32,
            release,
            resize_in_eights,
            key.clone(),
            context,
        )
    }
    .expect("a buffer");
    holder.push(buffer.clone(), context).expect("a new element");
    context
        .register_global_property(js_string!("buffer"), buffer.clone(), Attribute::all())
        .expect("a new global");
    (buffer, key, released)
}

#[test]
fn script_resizes_the_buffer_through_the_host() {
    let context = &mut Context::default();
    // No bytes yet: the pointer is used all the same, for what comes.
    let (_buffer, _, released) = resizable(0, context);
    assert_eq!(
        eval(
            "[buffer.resizable, buffer.byteLength, buffer.maxByteLength].join()",
            context
        ),
        "true,0,32"
    );
    eval("var bytes = new Uint8Array(buffer)", context);
    assert_eq!(eval("buffer.resize(16); bytes.length", context), "16");
    eval("bytes[15] = 7", context);
    assert_eq!(eval("buffer.resize(24); bytes[15]", context), "7");
    // The host's error, the maximum, and the key.
    assert_eq!(thrown("buffer.resize(25)", context), "RangeError");
    assert_eq!(thrown("buffer.resize(40)", context), "RangeError");
    assert_eq!(thrown("buffer.transfer()", context), "TypeError");
    assert_eq!(
        thrown("buffer.transferToFixedLength()", context),
        "TypeError"
    );
    assert_eq!(eval("buffer.byteLength", context), "24");
    // A copy owns its bytes.
    assert_eq!(eval("new Uint8Array(buffer.slice())[15]", context), "7");
    assert_eq!(released.get(), 0);
}

#[test]
fn the_host_gives_the_buffer_its_length() {
    let context = &mut Context::default();
    let (buffer, key, released) = resizable(8, context);
    eval("var bytes = new Uint8Array(buffer)", context);

    // SAFETY (all of this test): at most the maximum, which is inside the bytes.
    unsafe { buffer.set_foreign_len(32, &key) }.expect("the maximum");
    assert_eq!(
        eval("[buffer.byteLength, bytes.length].join()", context),
        "32,32"
    );
    // SAFETY: as above.
    let over = unsafe { buffer.set_foreign_len(33, &key) };
    assert!(over.is_err());
    // SAFETY: as above.
    let another_key = unsafe { buffer.set_foreign_len(16, &JsValue::undefined()) };
    assert!(another_key.is_err());
    assert_eq!(eval("bytes.length", context), "32");

    buffer.discard(&key).expect("the key");
    assert_eq!(released.get(), 1);
    assert_eq!(
        eval("[buffer.byteLength, bytes.length].join()", context),
        "0,0"
    );
    // SAFETY: as above.
    let detached = unsafe { buffer.set_foreign_len(8, &key) };
    assert!(detached.is_err());
    assert_eq!(thrown("buffer.resize(8)", context), "TypeError");
}
