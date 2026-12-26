//! An `ArrayBuffer` over memory of the host (`JsArrayBuffer::from_foreign`), with a collection at
//! every allocation. The memory is freed by `release`, so that a use after it is a use after a free.

#![allow(unused_crate_dependencies, clippy::cast_possible_truncation)]

use std::{cell::Cell, ptr::NonNull, rc::Rc};

use boa_engine::{
    Context, JsNativeErrorKind, JsResult, JsValue, NativeFunction, Source,
    context::{ContextBuilder, HostHooks},
    js_string,
    object::builtins::JsArrayBuffer,
    property::Attribute,
};

/// Sixteen bytes of the host: 0, 1, ... 15. `released` counts the calls of `release`, which frees
/// them.
fn host_buffer(
    offset: usize,
    len: usize,
    key: JsValue,
    context: &mut Context,
) -> (JsResult<JsArrayBuffer>, NonNull<u8>, Rc<Cell<u32>>) {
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

/// `transfer` detaches, so script cannot do it to a buffer with a key.
#[test]
fn a_key_keeps_script_from_a_transfer() {
    collect_always();
    let context = &mut Context::default();
    let key = JsValue::from(js_string!("the host's"));
    let (buffer, _, released) = host_buffer(0, 16, key.clone(), context);
    let buffer = buffer.expect("a buffer");
    expose(&buffer, context);
    for script in [
        "buffer.transfer()",
        "buffer.transfer(2)",
        "buffer.transferToFixedLength()",
    ] {
        let thrown = format!("try {{ {script} }} catch (e) {{ e.constructor.name }}");
        assert_eq!(eval(&thrown, context), "TypeError", "{script}");
        assert_eq!(released.get(), 0, "{script}");
        assert_eq!(
            eval(
                "[buffer.detached, new Uint8Array(buffer).join()].join()",
                context
            ),
            "false,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15",
            "{script}"
        );
    }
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

#[test]
fn the_host_can_ask_for_a_detach_key() {
    let context = &mut Context::default();
    let key = JsValue::from(js_string!("the host's"));
    let (keyed, _, _) = host_buffer(0, 8, key.clone(), context);
    let keyed = keyed.expect("a buffer");
    let (plain, _, _) = host_buffer(0, 8, JsValue::undefined(), context);
    let owned = JsArrayBuffer::new(8, context).expect("a buffer");

    assert!(keyed.has_detach_key());
    assert!(!plain.expect("a buffer").has_detach_key());
    assert!(!owned.has_detach_key());
    keyed.discard(&key).expect("the key");
    assert!(!keyed.has_detach_key());
}

#[test]
fn a_buffer_of_the_host_does_not_become_resizable() {
    let context = &mut Context::default();
    let (buffer, _, _) = host_buffer(0, 8, JsValue::undefined(), context);
    expose(&buffer.expect("a buffer").with_max_byte_length(64), context);
    assert_eq!(eval("buffer.resizable", context), "false");
}

/// What `WebAssembly` does with its memory: code that script calls writes the bytes, and after the
/// memory grew, the old buffer is detached and a new one is made over the same bytes.
#[test]
fn code_that_script_calls_may_write_and_a_later_buffer_may_cover_the_bytes() {
    collect_always();
    let memory = Box::into_raw(Box::new([0_u64; 2]));
    let start = NonNull::new(memory.cast::<u8>()).expect("a box");
    {
        let context = &mut Context::default();
        // SAFETY: sixteen bytes that live to the end of the test, under one attached buffer.
        let make = |context: &mut Context| unsafe {
            JsArrayBuffer::from_foreign(start, 16, || {}, JsValue::undefined(), context)
                .expect("a buffer")
        };
        let write = NativeFunction::from_copy_closure(move |_, _, _| {
            // SAFETY: inside the sixteen bytes, and no borrow of the buffer is held.
            unsafe { start.write(42) };
            Ok(JsValue::undefined())
        });
        context
            .register_global_builtin_callable(js_string!("write"), 0, write)
            .expect("a new global");
        let first = make(context);
        expose(&first, context);
        assert_eq!(
            eval(
                "var old = new Uint8Array(buffer); [old[0], (write(), old[0])].join()",
                context
            ),
            "0,42"
        );

        first.discard(&JsValue::undefined()).expect("no key");
        let second = make(context);
        context
            .global_object()
            .set(js_string!("buffer"), second, true, context)
            .expect("writable");
        assert_eq!(
            eval(
                "[new Uint8Array(buffer)[0], old[0], old.length].join()",
                context
            ),
            "42,,0"
        );
    }
    // SAFETY: the box of above; the engine is gone.
    drop(unsafe { Box::from_raw(memory) });
}

/// `transfer` of script gives a buffer that owns its bytes, shorter or longer, and the bytes of the
/// host go back.
#[test]
fn a_transfer_of_script_copies_and_gives_the_bytes_back() {
    collect_always();
    for (script, expected) in [
        ("new Uint8Array(buffer.transfer()).join()", "0,1,2,3"),
        ("new Uint8Array(buffer.transfer(2)).join()", "0,1"),
        ("new Uint8Array(buffer.transfer(6)).join()", "0,1,2,3,0,0"),
    ] {
        let context = &mut Context::default();
        let (buffer, _, released) = host_buffer(0, 4, JsValue::undefined(), context);
        expose(&buffer.expect("a buffer"), context);
        assert_eq!(eval(script, context), expected, "{script}");
        assert_eq!(released.get(), 1, "{script}");
        assert_eq!(eval("buffer.detached", context), "true");
    }
}

/// Hooks of a host that sets no limit to the length of a buffer.
struct NoLimit;

impl HostHooks for NoLimit {
    fn max_buffer_size(&self, _: &mut Context) -> u64 {
        u64::MAX
    }
}

#[test]
fn a_transfer_that_cannot_be_done_leaves_the_bytes_of_the_host() {
    let context = &mut ContextBuilder::new()
        .host_hooks(Rc::new(NoLimit))
        .build()
        .expect("a context");
    let (buffer, _, released) = host_buffer(0, 4, JsValue::undefined(), context);
    expose(&buffer.expect("a buffer"), context);
    assert_eq!(
        eval(
            "try { buffer.transfer(2 ** 52) } catch (e) { e.constructor.name }",
            context
        ),
        "RangeError"
    );
    assert_eq!(released.get(), 0);
    assert_eq!(eval("new Uint8Array(buffer).join()", context), "0,1,2,3");
}

/// The `unmap` of the tests below: the host takes its bytes back.
fn unmap(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let buffer = context
        .global_object()
        .get(js_string!("hostBuffer"), context)?;
    let buffer = buffer.as_object().expect("an object").clone();
    JsArrayBuffer::from_object(buffer)?.discard(&JsValue::undefined())?;
    Ok(JsValue::undefined())
}

/// The host detaches from script that a built-in calls in the middle of its work. `release` frees
/// the memory, so a later use of it is a use after a free.
#[test]
fn a_built_in_whose_callback_detaches_reads_no_given_back_byte() {
    collect_always();
    let cases = [
        (
            "var t = new Uint8Array(hostBuffer); t.sort((a, b) => { unmap(); return b - a }); t.length",
            "0",
        ),
        (
            "new Uint8Array(hostBuffer).fill({ valueOf() { unmap(); return 7 } })",
            "TypeError",
        ),
        (
            "var t = new Uint8Array(hostBuffer); \
             t.set({ length: 8, get 0() { unmap(); return 1 }, 1: 2 }); t.length",
            "0",
        ),
        (
            "new DataView(hostBuffer).setFloat64(0, { valueOf() { unmap(); return 1 } })",
            "TypeError",
        ),
        (
            "Atomics.store(new Int32Array(hostBuffer), 0, { valueOf() { unmap(); return 1 } })",
            "TypeError",
        ),
        (
            "hostBuffer.constructor = { [Symbol.species]: function (n) { \
             unmap(); return new ArrayBuffer(n) } }; hostBuffer.slice(0, 8)",
            "TypeError",
        ),
        (
            "var t = new Uint8Array(hostBuffer); \
             t.constructor = { [Symbol.species]: function (n) { unmap(); return new Uint8Array(n) } }; \
             t.slice(0, 8)",
            "TypeError",
        ),
        (
            "new Uint8Array(hostBuffer).copyWithin({ valueOf() { unmap(); return 0 } }, 8)",
            "TypeError",
        ),
    ];
    for (script, expected) in cases {
        let context = &mut Context::default();
        let (buffer, _, released) = host_buffer(0, 16, JsValue::undefined(), context);
        context
            .register_global_property(
                js_string!("hostBuffer"),
                buffer.expect("a buffer"),
                Attribute::all(),
            )
            .expect("a new global");
        context
            .register_global_builtin_callable(
                js_string!("unmap"),
                0,
                NativeFunction::from_fn_ptr(unmap),
            )
            .expect("a new global");

        let out = match context.eval(Source::from_bytes(script)) {
            Ok(value) => value
                .to_string(context)
                .expect("a string")
                .to_std_string_escaped(),
            Err(error) => match error.try_native(context) {
                Ok(e) if matches!(e.kind(), JsNativeErrorKind::Type) => "TypeError".into(),
                _ => "another error".into(),
            },
        };
        assert_eq!(out, expected, "{script}");
        assert_eq!(released.get(), 1, "{script}");
    }
}
