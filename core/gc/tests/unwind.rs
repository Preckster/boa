//! A panic inside a collection ends the process: the collection cannot be left half done.
//!
//! This file belongs to the topic `gc-unwind-and-revival` of the Preckster fork of Boa (see
//! `PRECK.md`). Each test runs itself again in a process of its own, which has to end there.

// Dependencies of `boa_gc` that are only linked here, not used.
use boa_macros as _;
#[cfg(feature = "crossbeam-channel")]
use crossbeam_channel as _;
use hashbrown as _;

use boa_gc::{Ephemeron, Finalize, Gc, Trace, Tracer, control, force_collect};
use std::{io::Write, process::Command};

const CHILD: &str = "BOA_GC_UNWIND_CHILD";
const MESSAGE: &str = "a panic in the middle of a collection";

#[derive(Trace)]
// The derive's own `Drop` is left out, for the one below.
#[boa_gc(unsafe_no_drop)]
struct PanicsOnDrop(Gc<u32>);

impl Finalize for PanicsOnDrop {}

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("{MESSAGE}");
    }
}

#[derive(Trace)]
struct PanicsOnFinalize(Gc<u32>);

impl Finalize for PanicsOnFinalize {
    fn finalize(&self) {
        panic!("{MESSAGE}");
    }
}

struct PanicsOnTrace;

impl Finalize for PanicsOnTrace {}

// SAFETY: it holds no handle.
unsafe impl Trace for PanicsOnTrace {
    unsafe fn trace(&self, _tracer: &mut Tracer) {
        panic!("{MESSAGE}");
    }

    unsafe fn trace_non_roots(&self) {}

    fn run_finalizer(&self) {}
}

/// Runs `collect` in a process of its own, which has to end inside of it: the caller of the
/// collection never gets the panic.
fn ends_the_process(test: &str, collect: fn()) {
    if std::env::var_os(CHILD).is_some() {
        let caught = std::panic::catch_unwind(collect);
        // Reached only if the panic got out of the collection, or there was none.
        // Not `println!`, whose text the test harness would keep to itself.
        writeln!(
            std::io::stdout(),
            "the process went on: {}",
            caught.is_err()
        )
        .expect("writes to stdout");
        std::process::exit(0);
    }

    let output = Command::new(std::env::current_exe().expect("this test binary"))
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stdout}{stderr}");
    assert!(!stdout.contains("the process went on"), "{stdout}{stderr}");
    assert!(stderr.contains(MESSAGE), "{stdout}{stderr}");
}

#[test]
fn a_panic_in_the_drop_of_a_value() {
    ends_the_process("a_panic_in_the_drop_of_a_value", || {
        drop(Gc::new(PanicsOnDrop(Gc::new(1))));
        force_collect();
    });
}

#[test]
fn a_panic_in_the_drop_of_a_value_in_a_young_collection() {
    ends_the_process(
        "a_panic_in_the_drop_of_a_value_in_a_young_collection",
        || {
            drop(Gc::new(PanicsOnDrop(Gc::new(1))));
            control::set_young(0);
            drop(Gc::new(0_u8));
        },
    );
}

#[test]
fn a_panic_in_the_drop_of_the_value_of_an_ephemeron() {
    ends_the_process("a_panic_in_the_drop_of_the_value_of_an_ephemeron", || {
        let key = Gc::new(1_u32);
        let value = PanicsOnDrop(Gc::new(2));
        let _ephemeron = Ephemeron::new(&key, value);
        drop(key);
        force_collect();
    });
}

#[test]
fn a_panic_in_a_finalizer() {
    ends_the_process("a_panic_in_a_finalizer", || {
        drop(Gc::new(PanicsOnFinalize(Gc::new(1))));
        force_collect();
    });
}

#[test]
fn a_panic_in_trace() {
    ends_the_process("a_panic_in_trace", || {
        let _rooted = Gc::new(PanicsOnTrace);
        force_collect();
    });
}

#[test]
fn a_panic_in_a_drop_when_the_heap_ends() {
    ends_the_process("a_panic_in_a_drop_when_the_heap_ends", || {
        std::mem::forget(Gc::new(PanicsOnDrop(Gc::new(1))));
        // SAFETY: no handle of this thread is used after this.
        unsafe { control::shutdown() };
    });
}
