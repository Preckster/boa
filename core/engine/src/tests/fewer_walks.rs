//! The walk that gives the scopes their indices rewrites the tree as the optimiser on its own walk
//! does (topic `fewer-walks`, see `PRECK.md`).

use crate::{Context, Script, Source, js_string, optimizer::Optimizer, vm::Constant};
use boa_ast::{Declaration, StatementListItem};
use boa_parser::Parser;

const SOURCES: &[&str] = &[
    "var x = 1; x ^ (7 ^ (5 | 0)); x / 2; (1, eval)('x'); (true && x.f)();",
    "if (false) { x(); } else { y(); } while (false) { z(); } for (; false;) {}",
    // A statement in the body of a function expression is left as it is, its expressions are not.
    "(function () { if (false) { x(1 + 2); } }); (() => { while (false) {} return 4 / 2; });",
    "function f(a = 1 + 2) { if (false) { a(); } return function () { if (true) { a(3 * 4); } }; }",
    "class A { m(a = 1 + 2) { if (false) { a(); } } static { if (false) { b(); } } x = 6 / 2; }",
    "(class { m() { if (false) { a(1 + 2); } } });",
    "let o = { [1 + 2]: 3 / 2, m() { if (false) {} } }; { let y = 2 ** 8; with (o) { y / 2; } }",
    "for (const k in { a: 1 + 1 }) { if (false) k(); } for (let v of [8 / 2]) switch (v) { case 2 + 2: if (false) v(); }",
];

#[test]
fn the_walk_for_the_indices_rewrites_like_the_optimiser() {
    for source in SOURCES {
        let context = &mut Context::default();
        let scope = context.realm().scope().clone();
        let parse = |context: &mut Context| {
            Parser::new(Source::from_bytes(source))
                .parse_script_without_indices(&scope, context.interner_mut())
                .expect(source)
                .0
        };

        let mut along = parse(context);
        along.index_scopes(&scope, &mut Optimizer::new(context));

        let mut separately = parse(context);
        separately.index_scopes(&scope, &mut ());
        context.optimize_statement_list(separately.statements_mut());

        assert_eq!(format!("{along:?}"), format!("{separately:?}"), "{source}");
        let mut untouched = parse(context);
        untouched.index_scopes(&scope, &mut ());
        assert_ne!(format!("{along:?}"), format!("{untouched:?}"), "{source}");
    }
}

#[test]
fn a_statement_inside_an_expression_is_not_taken_out() {
    for (source, eliminated) in [
        ("if (false) { x(); }", 1),
        ("function f() { if (false) { x(); } }", 1),
        ("(function () { if (false) { x(); } });", 0),
        ("(() => { while (false) {} });", 0),
    ] {
        let context = &mut Context::default();
        let scope = context.realm().scope().clone();
        let mut script = Parser::new(Source::from_bytes(source))
            .parse_script(&scope, context.interner_mut())
            .expect(source);
        let statistics = context.optimize_statement_list(script.statements_mut());
        assert_eq!(
            statistics.dead_code_elimination_count, eliminated,
            "{source}"
        );
    }
}

#[test]
fn a_halving_is_a_multiplication() {
    let context = &mut Context::default();
    let source = "var x = 1; x / 2;";
    let script = Script::parse(Source::from_bytes(source), None, context).expect(source);
    let code = script.codeblock(context).expect(source).to_string();
    assert!(code.contains("Mul") && !code.contains("Div"), "{code}");
}

/// Two names that nothing forces out of their registers but the rule of their scope.
#[test]
fn the_object_of_a_with_and_the_name_of_a_class_escape() {
    let context = &mut Context::default();
    let scope = context.realm().scope().clone();
    let source = "function f() { var a = {}; with (a) {} } function g() { class A {} }";
    let script = Parser::new(Source::from_bytes(source))
        .parse_script(&scope, context.interner_mut())
        .expect(source);
    let mut functions = script.statements().iter().map(|item| match item {
        StatementListItem::Declaration(declaration) => match declaration.as_ref() {
            Declaration::FunctionDeclaration(function) => function,
            _ => panic!("a function"),
        },
        StatementListItem::Statement(_) => panic!("a function"),
    });

    let f = functions.next().expect("f");
    let a = f
        .scopes()
        .function_scope()
        .get_binding_reference(&js_string!("a"))
        .expect("a");
    assert!(!a.local());

    let g = functions.next().expect("g");
    let Some(StatementListItem::Declaration(class)) = g.body().statements().first() else {
        panic!("a class");
    };
    let Declaration::ClassDeclaration(class) = class.as_ref() else {
        panic!("a class");
    };
    let name = class
        .name_scope()
        .get_binding_reference(&js_string!("A"))
        .expect("A");
    assert!(!name.local());
}

#[test]
fn a_default_value_of_a_late_function_is_rewritten() {
    let context = &mut Context::default();
    context.set_late_functions(true);
    let source = "var x = 0; function f(a = x + (1 + 2)) { return a; }";
    let script = Script::parse(Source::from_bytes(source), None, context).expect(source);
    let outer = script.codeblock(context).expect(source);
    let late = outer
        .constants
        .iter()
        .find_map(|constant| match constant {
            Constant::Function(code) => code.late.as_deref(),
            _ => None,
        })
        .expect("the function waits");
    let realm = context.realm().clone();
    let code = late.compiled(&realm, context).expect(source).to_string();
    // `x + 3`, and nothing adds 1 and 2.
    assert_eq!(code.matches("Add").count(), 1, "{code}");
}
