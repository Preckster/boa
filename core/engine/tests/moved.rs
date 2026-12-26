//! Collections while buffers are made, moved and dropped. 200 rounds of 1 `MiB`: new memory must give at least
//! two collections, moved memory of 20 `MiB` at most one.
#![allow(unused_crate_dependencies, clippy::print_stdout)]

use std::ptr::NonNull;

use boa_engine::{
    Context, JsValue, Source, js_string,
    object::builtins::{AlignedVec, JsArrayBuffer},
    property::Attribute,
};

const MIB: usize = 1 << 20;

fn count(name: &str, new_memory: bool, run: impl FnOnce(&mut Context)) {
    let mut context = Context::default();
    boa_gc::force_collect();
    let before = boa_gc::control::collections();
    run(&mut context);
    let collections = boa_gc::control::collections() - before;
    println!("COUNT {name}: {collections}");
    if new_memory {
        assert!((2..100).contains(&collections), "{name}: {collections}");
    } else {
        assert!(collections <= 1, "{name}: {collections}");
    }
}

fn foreign(len: usize, context: &mut Context) -> JsArrayBuffer {
    let memory = Box::into_raw(vec![7_u64; len / 8].into_boxed_slice());
    let start = NonNull::new(memory.cast::<u8>()).unwrap();
    // SAFETY: the memory lives until the release, which runs once.
    let release = move || drop(unsafe { Box::from_raw(memory) });
    // SAFETY: as above; nothing else uses the memory.
    unsafe { JsArrayBuffer::from_foreign(start, len, release, JsValue::undefined(), context) }
        .unwrap()
}

fn script(source: &str) -> impl FnOnce(&mut Context) {
    move |context| {
        context.eval(Source::from_bytes(source)).unwrap();
    }
}

fn with_foreign(source: &'static str) -> impl FnOnce(&mut Context) {
    move |context| {
        for _ in 0..200 {
            let buffer = foreign(MIB, context);
            context
                .register_global_property(js_string!("b"), buffer, Attribute::all())
                .unwrap();
            context.eval(Source::from_bytes(source)).unwrap();
        }
    }
}

macro_rules! cases {
    ($($name:ident $new:literal $run:expr;)+) => {
        $(#[test] fn $name() { count(stringify!($name), $new, $run); })+
    };
}

cases! {
    foreign_transfer true with_foreign("b = b.transfer(); 0");
    foreign_transfer_grows true with_foreign("b = b.transfer(2 << 20); 0");
    foreign_to_fixed true with_foreign("b = b.transferToFixedLength(); 0");
    foreign_slice true with_foreign("b = b.slice(); 0");
    foreign_detach_dropped true |context: &mut Context| {
        for _ in 0..200 {
            drop(foreign(MIB, context).detach(&JsValue::undefined()).unwrap());
        }
    };
    foreign_detach_kept_by_a_buffer true |context: &mut Context| {
        for _ in 0..200 {
            let block = foreign(MIB, context).detach(&JsValue::undefined()).unwrap();
            JsArrayBuffer::from_detached(block, context).unwrap();
        }
    };
    foreign_once_then_moved false |context: &mut Context| {
        let block = foreign(20 * MIB, context).detach(&JsValue::undefined()).unwrap();
        let mut buffer = JsArrayBuffer::from_detached(block, context).unwrap();
        for _ in 0..200 {
            let block = buffer.detach(&JsValue::undefined()).unwrap();
            buffer = JsArrayBuffer::from_detached(block, context).unwrap();
        }
    };
    new_then_moved_then_dropped true |context: &mut Context| {
        for _ in 0..200 {
            let block = JsArrayBuffer::new(MIB, context).unwrap().detach(&JsValue::undefined()).unwrap();
            JsArrayBuffer::from_detached(block, context).unwrap();
        }
    };
    embedder_block_then_moved true |context: &mut Context| {
        for _ in 0..200 {
            let block = AlignedVec::from_iter(64, std::iter::repeat_n(1_u8, MIB));
            let block = JsArrayBuffer::from_byte_block(block, context).unwrap().detach(&JsValue::undefined()).unwrap();
            JsArrayBuffer::from_detached(block, context).unwrap();
        }
    };
    script_new_then_moved true script("for (let i = 0; i < 200; i++) new ArrayBuffer(1 << 20).transfer()");
    script_grows true script("for (let i = 0; i < 200; i++) new ArrayBuffer(1 << 19).transfer(1 << 20)");
    script_shrinks_then_grows true script("for (let i = 0; i < 200; i++) new ArrayBuffer(8).transfer(0).transfer(1 << 20)");
    script_resizable_to_fixed true script("for (let i = 0; i < 200; i++) new ArrayBuffer(0, { maxByteLength: 1 << 20 }).transferToFixedLength(1 << 20)");
    script_resizable_moved true script("for (let i = 0; i < 200; i++) new ArrayBuffer(0, { maxByteLength: 1 << 20 }).transfer(1 << 20)");
    script_moves false script("let b = new ArrayBuffer(20 << 20); for (let i = 0; i < 200; i++) b = b.transferToFixedLength()");
}
