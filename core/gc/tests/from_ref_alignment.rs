//! `Gc::from_ref` refuses a `T` with an alignment above 16 at compile time. The refusal can only
//! be seen by compiling something, so this test runs `rustc` on two small programs against the
//! `boa_gc` that Cargo has just built: one with a value of alignment 16, which has to compile, and
//! one of alignment 32, which must not, with the message of the assertion in the output.
//!
//! This file belongs to the topic `gc-from-ref` of the Preckster fork of Boa (see `PRECK.md`).

#![cfg(all(not(miri), target_pointer_width = "64"))]

// The dependencies of `boa_gc` are only linked here, not used.
use boa_gc as _;
use boa_macros as _;
use hashbrown as _;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const MESSAGE: &str = "Gc::from_ref: the alignment of T is above 16, so the position of the value in its allocation is not fixed";

fn program(align: usize) -> String {
    format!(
        r"
use boa_gc::{{Finalize, Gc, Trace, Tracer}};

#[repr(align({align}))]
struct Aligned(u8);

impl Finalize for Aligned {{
    fn finalize(&self) {{}}
}}

unsafe impl Trace for Aligned {{
    unsafe fn trace(&self, _tracer: &mut Tracer) {{}}
    unsafe fn trace_non_roots(&self) {{}}
    fn run_finalizer(&self) {{}}
}}

fn main() {{
    let gc = Gc::new(Aligned(0));
    // SAFETY: the reference comes from dereferencing `gc`.
    let again = unsafe {{ Gc::from_ref(&*gc) }};
    drop(again);
}}
"
    )
}

/// The directory of Cargo's dependencies (`target/<profile>/deps`) that this test runs from.
fn deps_dir() -> PathBuf {
    std::env::current_exe()
        .expect("the path of the test executable")
        .parent()
        .expect("the directory of the test executable")
        .to_path_buf()
}

/// The newest `libboa_gc-*.rlib` in `deps` that has `Gc::from_ref` in it.
///
/// A shared target directory can hold several builds of `boa_gc`, for example one made from a
/// branch without `from_ref`; only a build whose metadata has the message of the assertion is one
/// that this test is about.
fn boa_gc_rlib(deps: &Path) -> PathBuf {
    fs::read_dir(deps)
        .expect("the dependency directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("libboa_gc-")
                        && Path::new(name)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("rlib"))
                })
        })
        .filter(|path| {
            fs::read(path).is_ok_and(|bytes| {
                bytes
                    .windows(MESSAGE.len())
                    .any(|window| window == MESSAGE.as_bytes())
            })
        })
        .max_by_key(|path| fs::metadata(path).and_then(|m| m.modified()).ok())
        .expect("a libboa_gc-*.rlib with Gc::from_ref next to the test; cargo builds it for an integration test")
}

fn compile(name: &str, align: usize) -> Output {
    let deps = deps_dir();
    let rlib = boa_gc_rlib(&deps);

    let dir = std::env::temp_dir().join(format!("boa_gc_from_ref_{name}_{}", std::process::id()));
    fs::create_dir_all(&dir).expect("a temporary directory");
    let source = dir.join("main.rs");
    fs::write(&source, program(align)).expect("the source file");

    // `--emit=obj` generates code, which is when the compile-time assertion of a generic function
    // is evaluated; `--emit=metadata` would not.
    let output = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg("--edition=2024")
        .arg("--crate-type=bin")
        .arg("--emit=obj")
        .arg("--out-dir")
        .arg(&dir)
        .arg("--extern")
        .arg(format!("boa_gc={}", rlib.display()))
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .arg(&source)
        .output()
        .expect("rustc runs");

    fs::remove_dir_all(&dir).ok();
    output
}

#[test]
fn alignment_16_compiles() {
    let output = compile("ok", 16);
    assert!(
        output.status.success(),
        "alignment 16 must compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn alignment_above_16_does_not_compile() {
    for align in [32, 64] {
        let output = compile(&format!("fail{align}"), align);
        let stderr = String::from_utf8_lossy(&output.stderr);
        // Shown with `cargo test -p boa_gc --test from_ref_alignment -- --nocapture`.
        eprintln!("--- rustc output for alignment {align} ---\n{stderr}");
        assert!(
            !output.status.success(),
            "alignment {align} must not compile"
        );
        assert!(
            stderr.contains(MESSAGE),
            "the output does not have the message of the assertion:\n{stderr}"
        );
    }
}
