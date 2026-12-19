//! `Gc::from_ref` refuses a `T` with an alignment above 16 at compile time. The refusal can only
//! be seen by compiling something, so this test runs `rustc` on two small programs against
//! `boa_gc`: one with a value of alignment 16, which has to compile, and one of alignment 32,
//! which must not, with the message of the assertion in the output.
//!
//! Where the built `boa_gc` and the crates it depends on are is asked of Cargo, through the JSON
//! messages of `cargo build`. The test does not look into the target directory itself: how that
//! directory is arranged is Cargo's own business, and it differs between versions of Cargo.
//!
//! This file belongs to the topic `gc-from-ref` of the Preckster fork of Boa (see `PRECK.md`).

#![cfg(all(not(miri), target_pointer_width = "64"))]

// The dependencies of `boa_gc` are only linked here, not used.
use boa_gc as _;
use boa_macros as _;
#[cfg(feature = "crossbeam-channel")]
use crossbeam_channel as _;
use hashbrown as _;

use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    str::Chars,
    sync::OnceLock,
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

/// What `rustc` has to be told to compile a program against `boa_gc`.
#[derive(Debug, PartialEq)]
struct Built {
    /// The `boa_gc` library.
    rlib: PathBuf,
    /// The directories of the crates that `boa_gc` depends on, each one once.
    dependencies: Vec<PathBuf>,
}

/// Reads a JSON string whose opening quotation mark has been read already, up to and including
/// the closing one.
fn json_string(chars: &mut Chars<'_>) -> String {
    let mut string = String::new();
    loop {
        match chars.next().expect("the end of a JSON string") {
            '"' => return string,
            '\\' => match chars.next().expect("the character after a backslash") {
                'b' => string.push('\u{8}'),
                'f' => string.push('\u{c}'),
                'n' => string.push('\n'),
                'r' => string.push('\r'),
                't' => string.push('\t'),
                'u' => {
                    let digits: String = chars.by_ref().take(4).collect();
                    let character = u32::from_str_radix(&digits, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .expect("four hexadecimal digits of one character after \\u");
                    string.push(character);
                }
                // A quotation mark, a backslash or a slash.
                character => string.push(character),
            },
            character => string.push(character),
        }
    }
}

/// The value of `"filenames"` in one of Cargo's JSON messages; empty if the message has none.
fn filenames(message: &str) -> Vec<PathBuf> {
    const KEY: &str = "\"filenames\":[";
    let Some(start) = message.find(KEY) else {
        return Vec::new();
    };
    let mut chars = message[start + KEY.len()..].chars();
    let mut names = Vec::new();
    loop {
        match chars.next() {
            Some('"') => names.push(PathBuf::from(json_string(&mut chars))),
            Some(',') => {}
            Some(']') => return names,
            other => panic!("{other:?} between the file names of the message {message}"),
        }
    }
}

/// Reads the output of `cargo build --message-format=json`: one message on each line, and one of
/// the kind `compiler-artifact` for each crate that the build needed, with the files made for it.
fn built_from(messages: &str) -> Built {
    let mut rlib = None;
    let mut dependencies = Vec::new();
    for message in messages
        .lines()
        .filter(|message| message.contains("\"reason\":\"compiler-artifact\""))
    {
        let names = filenames(message);
        if message.contains("\"name\":\"boa_gc\"") {
            rlib = names.into_iter().find(|name| {
                name.extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("rlib"))
            });
        } else {
            for name in &names {
                let directory = name
                    .parent()
                    .expect("the directory of a file")
                    .to_path_buf();
                if !dependencies.contains(&directory) {
                    dependencies.push(directory);
                }
            }
        }
    }
    Built {
        rlib: rlib
            .unwrap_or_else(|| panic!("no rlib of boa_gc in the messages of Cargo:\n{messages}")),
        dependencies,
    }
}

/// Has Cargo build `boa_gc` and say where it and its dependencies are; once for all tests.
///
/// The profile is `test`, the one `cargo test` builds the library with before it starts this
/// test, so in that case Cargo finds everything built and compiles nothing.
fn built() -> &'static Built {
    static BUILT: OnceLock<Built> = OnceLock::new();
    BUILT.get_or_init(|| {
        let output = Command::new(env!("CARGO"))
            .args(["build", "--locked", "--profile", "test"])
            .args(["--package", "boa_gc", "--lib", "--message-format=json"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo runs");
        assert!(
            output.status.success(),
            "cargo could not build boa_gc:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        built_from(&String::from_utf8_lossy(&output.stdout))
    })
}

fn compile(name: &str, align: usize) -> Output {
    let built = built();

    let dir = std::env::temp_dir().join(format!("boa_gc_from_ref_{name}_{}", std::process::id()));
    fs::create_dir_all(&dir).expect("a temporary directory");
    let source = dir.join("main.rs");
    fs::write(&source, program(align)).expect("the source file");

    // `--emit=obj` generates code, which is when the compile-time assertion of a generic function
    // is evaluated; `--emit=metadata` would not.
    let mut rustc = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    rustc
        .arg("--edition=2024")
        .arg("--crate-type=bin")
        .arg("--emit=obj")
        .arg("--out-dir")
        .arg(&dir)
        .arg("--extern")
        .arg(format!("boa_gc={}", built.rlib.display()));
    for dependency in &built.dependencies {
        rustc
            .arg("-L")
            .arg(format!("dependency={}", dependency.display()));
    }
    let output = rustc.arg(&source).output().expect("rustc runs");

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

/// The messages of a build as Cargo 1.99.1 prints them: every crate's files are in `deps`.
/// Shortened: fields that are not read are left out, and so are most of the crates.
const MESSAGES_ONE_DIRECTORY: &str = r#"{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#quote@1.0.47","target":{"kind":["custom-build"],"crate_types":["bin"],"name":"build-script-build"},"features":["default","proc-macro"],"filenames":["/boa/target/debug/build/quote-cb66644ea05edbd9/build-script-build"],"executable":null,"fresh":true}
{"reason":"build-script-executed","package_id":"registry+https://github.com/rust-lang/crates.io-index#quote@1.0.47","linked_libs":[],"linked_paths":[],"cfgs":[],"env":[],"out_dir":"/boa/target/debug/build/quote-16720ff8b16631c2/out"}
{"reason":"compiler-artifact","package_id":"path+file:///boa/core/macros#boa_macros@0.22.0","target":{"kind":["proc-macro"],"crate_types":["proc-macro"],"name":"boa_macros"},"features":[],"filenames":["/boa/target/debug/deps/libboa_macros-3b74e1967ba91cb2.so"],"executable":null,"fresh":true}
{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#hashbrown@0.17.1","target":{"kind":["lib"],"crate_types":["lib"],"name":"hashbrown"},"features":["default"],"filenames":["/boa/target/debug/deps/libhashbrown-c0ee13fc07826579.rlib","/boa/target/debug/deps/libhashbrown-c0ee13fc07826579.rmeta"],"executable":null,"fresh":true}
{"reason":"compiler-message","package_id":"path+file:///boa/core/gc#boa_gc@0.22.0","target":{"kind":["lib"],"crate_types":["lib"],"name":"boa_gc"},"message":{"rendered":"warning: \"filenames\":[\"/nowhere/libboa_gc.rlib\"]","level":"warning"}}
{"reason":"compiler-artifact","package_id":"path+file:///boa/core/gc#boa_gc@0.22.0","target":{"kind":["lib"],"crate_types":["lib"],"name":"boa_gc"},"features":[],"filenames":["/boa/target/debug/libboa_gc.rlib","/boa/target/debug/deps/libboa_gc-fdc3f21e0bbade0f.rmeta"],"executable":null,"fresh":true}
{"reason":"build-finished","success":true}
"#;

/// The same build as Cargo 1.100.1 prints it: every crate has a directory of its own.
const MESSAGES_MANY_DIRECTORIES: &str = r#"{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#quote@1.0.47","target":{"kind":["custom-build"],"crate_types":["bin"],"name":"build-script-build"},"features":["default","proc-macro"],"filenames":["/boa/target/debug/build/quote/a87265b5078f5dd7/out/build_script_build-a87265b5078f5dd7"],"executable":null,"fresh":true}
{"reason":"build-script-executed","package_id":"registry+https://github.com/rust-lang/crates.io-index#quote@1.0.47","linked_libs":[],"linked_paths":[],"cfgs":[],"env":[],"out_dir":"/boa/target/debug/build/quote/482efd58b32baaf2/out"}
{"reason":"compiler-artifact","package_id":"path+file:///boa/core/macros#boa_macros@0.22.0","target":{"kind":["proc-macro"],"crate_types":["proc-macro"],"name":"boa_macros"},"features":[],"filenames":["/boa/target/debug/build/boa_macros/c00165fd3568fd40/out/libboa_macros-c00165fd3568fd40.so"],"executable":null,"fresh":true}
{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#hashbrown@0.17.1","target":{"kind":["lib"],"crate_types":["lib"],"name":"hashbrown"},"features":["default"],"filenames":["/boa/target/debug/build/hashbrown/2323617e79b2cfcd/out/libhashbrown-2323617e79b2cfcd.rlib","/boa/target/debug/build/hashbrown/2323617e79b2cfcd/out/libhashbrown-2323617e79b2cfcd.rmeta"],"executable":null,"fresh":true}
{"reason":"compiler-artifact","package_id":"path+file:///boa/core/gc#boa_gc@0.22.0","target":{"kind":["lib"],"crate_types":["lib"],"name":"boa_gc"},"features":[],"filenames":["/boa/target/debug/libboa_gc.rlib","/boa/target/debug/build/boa_gc/2ee61707572f1ece/out/libboa_gc-2ee61707572f1ece.rmeta"],"executable":null,"fresh":true}
{"reason":"build-finished","success":true}
"#;

#[test]
fn cargo_messages_with_one_directory_for_all_crates() {
    assert_eq!(
        built_from(MESSAGES_ONE_DIRECTORY),
        Built {
            rlib: "/boa/target/debug/libboa_gc.rlib".into(),
            dependencies: vec![
                "/boa/target/debug/build/quote-cb66644ea05edbd9".into(),
                "/boa/target/debug/deps".into(),
            ],
        }
    );
}

#[test]
fn cargo_messages_with_a_directory_for_each_crate() {
    assert_eq!(
        built_from(MESSAGES_MANY_DIRECTORIES),
        Built {
            rlib: "/boa/target/debug/libboa_gc.rlib".into(),
            dependencies: vec![
                "/boa/target/debug/build/quote/a87265b5078f5dd7/out".into(),
                "/boa/target/debug/build/boa_macros/c00165fd3568fd40/out".into(),
                "/boa/target/debug/build/hashbrown/2323617e79b2cfcd/out".into(),
            ],
        }
    );
}

#[test]
fn file_names_with_escaped_characters() {
    // A path of Windows, where every backslash is written twice, and one with a quotation mark,
    // a character given by its number and a character outside ASCII.
    let message = r#"{"reason":"compiler-artifact","filenames":["C:\\boa\\target\\debug\\libboa_gc.rlib","/a \"b\"/caf\u00e9/日本/libx.rlib"],"executable":null}"#;
    assert_eq!(
        filenames(message),
        [
            PathBuf::from(r"C:\boa\target\debug\libboa_gc.rlib"),
            PathBuf::from("/a \"b\"/café/日本/libx.rlib"),
        ]
    );
    assert_eq!(
        filenames(r#"{"reason":"build-finished","success":true}"#),
        Vec::<PathBuf>::new()
    );
}
