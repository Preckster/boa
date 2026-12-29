//! A function that is parsed late, held against what the check said about it.
//!
//! This file belongs to the topic `late-parse` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use crate::{Parser, Source, check};
use boa_ast::{
    Declaration, StatementListItem,
    function::{FormalParameterList, FunctionBody, FunctionTable},
    scope::Scope,
};
use boa_interner::Interner;
use std::rc::Rc;

/// The body of the last function declaration in this list.
fn last_function(statements: &[StatementListItem]) -> &FunctionBody {
    let Some(StatementListItem::Declaration(declaration)) = statements.last() else {
        panic!("no declaration at the end");
    };
    let Declaration::FunctionDeclaration(function) = &**declaration else {
        panic!("no function at the end");
    };
    function.body()
}

/// Parses the script with `g` left out, and then `g`. With `names` false the table does not say which
/// names `g` takes from outside.
fn analyze_g(script: &str, names: bool) -> Result<(), &'static str> {
    let units: Vec<u16> = script.encode_utf16().collect();
    let checked = check::functions(&units, check::Goal::Script { strict: false }, 0)
        .expect("the check takes the script");
    let mut g = *checked.functions().last().expect("a function");
    let uses: Vec<_> = checked
        .names_from_outside(checked.functions().len() - 1)
        .cloned()
        .collect();
    let count = if names {
        u32::try_from(uses.len()).expect("few names")
    } else {
        0
    };
    g.names = (0, count);
    // Only `g` is in the table, so the function around it is parsed with the script.
    let table = FunctionTable::new([g].into(), (0..count).collect(), uses.into());

    let interner = &mut Interner::default();
    let mut parser = Parser::new(Source::from_utf16(&units));
    parser.set_functions(Rc::new(table));
    let script = parser
        .parse_script(&Scope::new_global(), interner)
        .expect("the script is right");
    let f = last_function(script.statements());
    let late = last_function(f.statement_list().statements())
        .late()
        .expect("g waits");

    let text = &units[g.open as usize..g.end as usize];
    let mut body = Parser::new(Source::from_utf16(text))
        .parse_late_body(late, interner)
        .expect("g is right");
    late.analyze_scope(&mut FormalParameterList::default(), &mut body, interner)
        .map(|_| ())
}

/// The code around a late function is compiled already. If the check had not named a variable that the
/// function uses, that code would keep it in a register, and the function would read something else.
#[test]
fn a_name_that_the_check_missed_is_an_error() {
    let uses_a = "function f() { let a = 1; function g() { return a; } }";
    assert_eq!(analyze_g(uses_a, true), Ok(()));
    assert!(analyze_g(uses_a, false).is_err());

    // Another function uses it too, so it is not in a register, and nothing is wrong.
    let shared = "function f() { let a = 1; (() => a)(); function g() { return a; } }";
    assert_eq!(analyze_g(shared, false), Ok(()));

    // Its own variables are nobody else's business.
    let own = "function f() { let a = 1; function g() { let a = 2; return a; } }";
    assert_eq!(analyze_g(own, false), Ok(()));
}
