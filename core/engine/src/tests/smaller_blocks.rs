//! What a code block holds, and does not: `smaller-code-blocks`.
//!
//! This file belongs to the Preckster fork of Boa (see `PRECK.md`). It is not part of Boa 0.22.0.

use std::rc::Rc;

use crate::{
    Context, Script, Source,
    vm::{CodeBlock, Constant},
};
use boa_gc::Gc;

fn functions(code: &CodeBlock) -> Vec<Gc<CodeBlock>> {
    code.constants
        .iter()
        .filter_map(|constant| match constant {
            Constant::Function(code) => Some(code.clone()),
            _ => None,
        })
        .collect()
}

fn compiled(source: &str, late: bool) -> Gc<CodeBlock> {
    let context = &mut Context::default();
    context.set_late_functions(late);
    let script = Script::parse(Source::from_bytes(source), None, context).expect(source);
    script.codeblock(context).expect(source)
}

/// Names enough for a list that grew in steps to have room to spare.
const FIVE_CONSTANTS: &str = "function f(o) { return [o.a, 'b', 'c', 'd', 'e', 'f']; }";

#[test]
fn a_list_of_constants_is_as_long_as_what_is_in_it() {
    let script = compiled(FIVE_CONSTANTS, false);
    let function = &functions(&script)[0];
    assert!(function.constants.len() >= 5, "{function}");
    assert_eq!(function.constants.capacity(), function.constants.len());
}

#[test]
fn the_list_of_a_copy_is_as_long_as_what_is_in_it() {
    let context = &mut Context::default();
    context.set_late_functions(true);
    let copies = crate::bytecompiler::COPIED.get();
    // What was read once leaves a note; later readings in other realms take a copy.
    for _ in 0..4 {
        let realm = context.create_realm().expect("a realm");
        realm.set_reader_group(std::num::NonZeroU64::MIN);
        let outer = context.enter_realm(realm.clone());
        let script =
            Script::parse(Source::from_bytes(FIVE_CONSTANTS), None, context).expect(FIVE_CONSTANTS);
        let code = script.codeblock(context).expect(FIVE_CONSTANTS);
        let function = &functions(&code)[0];
        let late = function.late.as_deref().expect("it waits");
        let read = late.compiled(&realm, context).expect(FIVE_CONSTANTS);
        assert!(read.constants.len() >= 5);
        assert_eq!(read.constants.capacity(), read.constants.len());
        context.enter_realm(outer);
    }
    assert!(
        crate::bytecompiler::COPIED.get() > copies,
        "none was copied"
    );
}

#[test]
fn only_a_function_that_needs_it_keeps_the_rare_parts() {
    let script = compiled(
        "function plain(o) { return o.a; } function catches(o) { try { o(); } catch {} }
         function mapped(a) { return arguments; } function adds(a, b) { return a + b; }",
        false,
    );
    assert!(script.globals().is_some());
    let all = functions(&script);
    assert!(all[0].rare.is_none());
    assert_eq!(all[1].handlers().len(), 1);
    let rare = all[1].rare.as_ref().expect("it has a handler");
    assert_eq!(rare.handlers.capacity(), 1);
    assert_ne!(all[2].mapped_arguments(), []);
    assert!(all[3].operator_body().is_some());
}

#[test]
fn functions_that_were_not_read_share_their_empty_instructions() {
    let script = compiled(
        "function f() { return 1; } function g() { return 2; }",
        true,
    );
    let all = functions(&script);
    assert!(all.iter().all(|code| code.late.is_some()));
    assert!(all[0].bytecode.bytes.is_empty());
    assert!(Rc::ptr_eq(&all[0].bytecode.bytes, &all[1].bytecode.bytes));
}

#[test]
fn the_text_of_a_function_is_the_same_as_written() {
    let context = &mut Context::default();
    let found = context
        .eval(Source::from_bytes(
            "const a = 1; /* ü𝕏 */ function f ( x ) { return x /* y */ } f.toString()",
        ))
        .expect("it runs");
    assert_eq!(
        found.as_string().expect("a text").to_std_string_escaped(),
        "function f ( x ) { return x /* y */ }"
    );
}
