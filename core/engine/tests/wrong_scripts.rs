//! Scripts that are wrong by the specification and that the parser of Boa 0.22.0 accepted
//! (issue 1194 of the browser), each rule with its right neighbours.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Script, Source};

/// Whether the script is taken. With `late`, functions are parsed when they are first called.
fn takes(script: &str, late: bool) -> bool {
    let context = &mut Context::default();
    context.set_late_functions(late);
    Script::parse(Source::from_bytes(script), None, context).is_ok()
}

/// Each script is refused before anything of it runs, also inside a function that is never called.
#[track_caller]
fn check_refused(scripts: &[&str]) {
    let accepted: Vec<_> = scripts
        .iter()
        .flat_map(|script| {
            [
                (*script).to_string(),
                format!("function never(){{\n{script}\n}}"),
            ]
        })
        .flat_map(|script| [(script.clone(), false), (script, true)])
        .filter(|(script, late)| takes(script, *late))
        .collect();
    assert!(
        accepted.is_empty(),
        "accepted (script, late): {accepted:#?}"
    );
}

#[test]
fn assignment_in_parentheses_or_compound_as_parameter() {
    check_refused(&[
        "((a=1))=>1",
        "async((a=1))=>1",
        "(a+=1)=>1",
        "({a}=1, (b))=>1",
        "([a+=1])=>1",
    ]);
}

#[test]
fn pattern_in_parentheses_in_a_for_head() {
    check_refused(&[
        "for(([a]) of b);",
        "for(([a])of b);",
        "for(({a}) of b);",
        "for(([a]) in b);",
        "for((([a])) of b);",
        "async function f(){for await(([a]) of b);}",
    ]);
}

#[test]
fn eval_and_arguments_in_strict_patterns() {
    check_refused(&[
        "'use strict';[eval]=[]",
        "'use strict';({a:eval}=1)",
        "'use strict';[...eval]=[]",
        "'use strict';({...arguments}=1)",
        "'use strict';({arguments}=1)",
        "'use strict';for([eval] of x);",
        "'use strict';for({a:arguments} in x);",
        "'use strict';[[eval]]=[]",
        "'use strict';({a:arguments})=>1",
        "class c{[[eval]=[]]=1}",
        "'use strict';({a:arguments}=1)",
    ]);
}

#[test]
fn reserved_name_with_its_own_use_strict() {
    check_refused(&[
        "function let(){'use strict'}",
        "a=async\nfunction let(){'use strict'}",
        "function static(){'use strict'}",
        "function yield(){'use strict'}",
        "async function let(){'use strict'}",
        "function* let(){'use strict'}",
        "function f(let){'use strict'}",
        "function f(static){'use strict'}",
        "function f(yield){'use strict'}",
        "x=function(let){'use strict'}",
        "x=async function(static){'use strict'}",
        "x=function*(package){'use strict'}",
        "async function* f(static){'use strict'}",
        "x=async function*(interface){'use strict'}",
        "(let)=>{'use strict'}",
        "(eval)=>{'use strict'}",
        "(yield)=>{'use strict'}",
        "(static)=>{'use strict'}",
        "(a,implements)=>{'use strict'}",
        "x={m(let){'use strict'}}",
        "x={set a(static){'use strict'}}",
        "x={*m(let){'use strict'}}",
        "x={async m(let){'use strict'}}",
        "x={async*m(let){'use strict'}}",
    ]);
}

#[test]
fn legacy_octal_beside_use_strict() {
    check_refused(&[
        "'use strict'\n010",
        "'use strict'\n09",
        "'use strict'//c\n010",
        "'use strict'\n'\\1'",
        "function f(){'use strict'\n010}",
        "function f(){'use strict'\n'\\01'}",
        "function f(){'use strict'\n'\\8'}",
        "function f(){'a'\n'use strict'\n010}",
        "x=()=>{'use strict'\n010}",
        "x={m(){'use strict'\n010}}",
    ]);
}

#[test]
fn legacy_octal_in_a_class() {
    check_refused(&[
        "'use strict';class c{010(){}}",
        "'use strict';class c{'\\1'(){}}",
        "'use strict';class c{static 010=1}",
        "'use strict';class c{09(){}}",
        "function f(){'use strict';x=class{010(){}}}",
        "'use strict';class c extends (010){}",
    ]);
}

#[test]
fn escaped_var_in_a_for_head() {
    check_refused(&[
        "for(v\\u0061r a;;);",
        "for(v\\u0061r a of b);",
        "for(v\\u0061r a in b);",
        "for(v\\u0061r [a] of b);",
    ]);
}

#[test]
fn let_at_the_start_of_a_for_of() {
    check_refused(&[
        "for(let.a of b);",
        "for(let.b of a);",
        "for(let().a of b);",
        "for(let.a of\nb);",
        "async function f(){for await(let.a of b);}",
    ]);
}

#[test]
fn yield_in_async_arrow_parameters_in_a_generator() {
    check_refused(&[
        "function*g(){async(a=yield)=>1}",
        "function*g(){async([a=yield])=>1}",
        "async function*g(){async(a=yield)=>1}",
    ]);
}

#[test]
fn await_as_a_name_in_a_static_field() {
    check_refused(&[
        "class c{static y=await}",
        "x=class{static y=await}",
        "async(x=class{static y=await})",
        "class c{static y=await+1}",
        "class c{static y={await}}",
        "class c{static y=(await)=>1}",
        "class c{static y=await=>1}",
        "class c{static #a=await}",
        "class c{static y=[await]}",
        "async function f(){class c{static y=await}}",
        "class c{static y=function(){}; static z=await}",
    ]);
}

#[test]
fn let_before_a_line_with_a_slash() {
    check_refused(&["let\n/a/.x", "let\n/a/"]);
}

#[test]
fn new_before_an_optional_chain() {
    check_refused(&["new a?.b", "new a?.()", "new a?.b()"]);
}

#[test]
fn right_neighbours_are_taken() {
    let refused: Vec<_> = [
        "(a=(b+=1))=>1",
        "for((a) of b);",
        "for(((a.b)) in b);",
        "for(([a]).x of b);",
        "'use strict';({eval:a}=1)",
        "'use strict';[eval.x]=[]",
        "'use strict';({a:eval.x}=1)",
        "'use strict';[a=arguments]=[]",
        "({a:eval}=1)",
        "[...arguments]=[]",
        "function let(){}",
        "function f(static){}",
        "(let)=>1",
        "function let(){function g(){'use strict'}}",
        "function f(a=eval){}",
        "'use strict'\nx=1",
        "function f(){'use strict'}\n010",
        "class c{}\n010",
        "x=class{};y='\\1'",
        "'\\0'\n'use strict'",
        "class c{'\\0'(){}}",
        "class c{010(){}}",
        "for(var a of b);",
        "for(let.a;;);",
        "for(let.a in b);",
        "for((let.a) of b);",
        "function*g(){async(a=1)=>{yield}}",
        "async(a=yield)=>1",
        "class c{static y=a.await}",
        "class c{static y={await:1}}",
        "class c{static y=function(){await}}",
        "class c{static y=function await(){}}",
        "class c{y=await}",
        "class c{static y=class{y=await}}",
        "class c{static y=x=>await}",
        "class c{static [await]=1}",
        "class c{static y=async()=>await 1}",
        "let/a/g",
        "let\n/=2",
        "let\n/a/g",
    ]
    .into_iter()
    .flat_map(|script| [(script, false), (script, true)])
    .filter(|(script, late)| !takes(script, *late))
    .collect();
    assert!(refused.is_empty(), "refused (script, late): {refused:#?}");
}
