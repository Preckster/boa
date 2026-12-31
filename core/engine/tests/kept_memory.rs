//! What is kept of scripts that were read is bounded in bytes, so the bytes have to be about right:
//! `read-before`.
//!
//! This file belongs to the Preckster fork of Boa (see `PRECK.md`). It is not part of Boa 0.22.0.
#![allow(unused_crate_dependencies, missing_docs)]

use boa_engine::{Context, Source, forget_read_scripts, kept_script_bytes};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    fmt::Write as _,
    num::NonZeroU64,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Counted;

static HELD: AtomicUsize = AtomicUsize::new(0);

// SAFETY: all is done by the allocator of the system.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HELD.fetch_add(layout.size(), Ordering::Relaxed);
        // SAFETY: as the caller says.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: as the caller says.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counted = Counted;

/// A script with `count` functions that are all called.
fn script(kind: &str, number: usize, count: usize) -> String {
    let mut script = String::new();
    for n in 0..count {
        let name = format!("{kind}_{number}_{n}");
        let function = match kind {
            "small" => format!("function {name}() {{ return {n}; }}"),
            "names" => format!(
                "function {name}(first, second) {{
                    const object = {{ first, second, third_{n}: first.length, fourth: second.name }};
                    for (let index = 0; index < 2; index++) {{ object['x' + index] = () => {{ return index; }}; }}
                    try {{ object.missing.property_{n}; }} catch (error) {{ object.error = error.message; }}
                    return [object.first, object.second, object.third_{n}, object.x1()];
                }}"
            ),
            "shared" => format!(
                "function {name}(first) {{
                    const the_same_long_name_in_every_function = {{ another_long_name_that_all_of_them_use: first }};
                    return the_same_long_name_in_every_function.another_long_name_that_all_of_them_use
                        + the_same_long_name_in_every_function.a_third_name_that_is_long_and_not_there + {n};
                }}"
            ),
            "locals" => {
                // Only the scope has these names. It stays for the function that nobody calls. The interner of the
                // context keeps names of up to 128 units for ever, so shorter ones would not be freed here.
                let long = "_".repeat(120);
                let mut locals = String::new();
                for local in 0..12 {
                    writeln!(locals, "let {name}{long}{local} = first;").unwrap();
                }
                format!("function {name}(first) {{ {locals} return () => {{ return first; }}; }}")
            }
            "nested" => format!(
                "function {name}(a = {{ b: [1, 2, {n}], c: 'text' }}, d = () => {{ return a; }}) {{
                    return function (e = {{ f: [a, {n}] }}, g = (h) => {{ return h + e; }}) {{
                        return () => {{ return [a, d, e, g]; }};
                    }};
                }}"
            ),
            _ => format!("function {name}() {{ return '{}'; }}", "-".repeat(4 << 10)),
        };
        writeln!(script, "{function}\n{name}('first', 'second');").unwrap();
    }
    script
}

/// Reads a script so many times in a page, which then leaves.
fn read(context: &mut Context, script: &str, times: usize) {
    let realm = context.create_realm().unwrap();
    realm.set_reader_group(NonZeroU64::MIN);
    let outer = context.enter_realm(realm);
    for _ in 0..times {
        context.eval(Source::from_bytes(script)).unwrap();
    }
    context.enter_realm(outer);
}

/// One test, since the counts are those of the whole process.
#[test]
fn what_is_counted_is_what_is_held() {
    const LIMIT: usize = 32 << 20;
    let mut wrong = String::new();
    // With each kind how much may be counted for 100 bytes that are held.
    for (kind, count, most) in [
        ("small", 200, 145),
        ("names", 100, 120),
        ("shared", 200, 130),
        ("locals", 100, 130),
        // The trees of parameters are only estimated.
        ("nested", 100, 245),
        ("text", 50, 110),
    ] {
        let mut context = Context::default();
        context.set_late_functions(true);
        for number in 0..5 {
            read(&mut context, &script(kind, number, count), 1);
        }
        // What was read once leaves notes, and nothing else when its pages are gone.
        for _ in 0..3 {
            boa_gc::force_collect();
        }
        // In "names" the arrow functions of all scripts have one text, so that one is kept.
        let notes = kept_script_bytes();
        assert!(
            kind == "names" || notes <= 5 * (count + 1) * 128,
            "{kind}: {notes}"
        );
        for number in 0..5 {
            read(&mut context, &script(kind, number, count), 2);
        }
        context.run_jobs().unwrap();
        // The realms are gone, and all that was not kept.
        for _ in 0..3 {
            boa_gc::force_collect();
        }
        // The texts count from now on.
        context.tidy_read_scripts();
        let (held, counted) = (HELD.load(Ordering::Relaxed), kept_script_bytes());
        forget_read_scripts();
        context.tidy_read_scripts();
        assert_eq!(kept_script_bytes(), 0, "{kind}");
        for _ in 0..3 {
            boa_gc::force_collect();
        }
        let freed = held - HELD.load(Ordering::Relaxed);
        println!("{kind}: {counted} bytes counted, {freed} freed");
        // Never less than there is, and not so much more that the room is wasted. If a name counted with each
        // function that has it, all but "locals" and "text" would be over.
        if counted < freed || 100 * counted > most * freed {
            writeln!(wrong, "{kind}: {counted} bytes counted, {freed} freed").unwrap();
        }
    }
    assert!(wrong.is_empty(), "{wrong}");

    // Pages that come and go do not add up.
    let mut context = Context::default();
    context.set_late_functions(true);
    let mut most = 0;
    for number in 0..150 {
        read(&mut context, &script("text", number, 50), 2);
        boa_gc::force_collect();
        context.tidy_read_scripts();
        assert!(kept_script_bytes() <= LIMIT / 2, "{number}");
        most = most.max(kept_script_bytes());
    }
    assert!(most > LIMIT / 4, "{most}: the bound was not reached");

    // The context of another thread finds room beside it, though this one does nothing meanwhile.
    let here = kept_script_bytes();
    std::thread::spawn(move || {
        let mut other = Context::default();
        other.set_late_functions(true);
        let mut before = here;
        for number in 0..20 {
            read(&mut other, &script("names", number, 10), 2);
            other.tidy_read_scripts();
            assert!(kept_script_bytes() > before, "{number}");
            before = kept_script_bytes();
        }
    })
    .join()
    .unwrap();
    assert_eq!(kept_script_bytes(), here);

    // Another thread can ask for it, and contexts of other threads count too.
    std::thread::spawn(forget_read_scripts).join().unwrap();
    context.run_jobs().unwrap();
    assert_eq!(kept_script_bytes(), 0);
    std::thread::spawn(|| {
        let mut other = Context::default();
        other.set_late_functions(true);
        other
            .eval(Source::from_bytes(&script("small", 0, 10)))
            .unwrap();
        assert_ne!(kept_script_bytes(), 0);
    })
    .join()
    .unwrap();
    assert_eq!(kept_script_bytes(), 0);
}
