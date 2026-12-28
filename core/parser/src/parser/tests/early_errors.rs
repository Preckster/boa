//! Scripts that are wrong and that the parser accepted, and their right neighbours (issue 729 of the
//! browser). Node gives the same answer for each, read as a script.

use crate::{Parser, Source};
use boa_ast::scope::Scope;
use boa_interner::Interner;

const WRONG: &[&str] = &[
    // The grammar has no comma here; node takes it all the same.
    "class a{set b(c,){}}",
    "x={set b(c,){}}",
    "class a{set #b(c,){}}",
    "async function f(){class a{b=await 1}}",
    "async function f(){class a{b=()=>await 1}}",
    "async function f(){class a{static b=await 1}}",
    "async function f(){class a{#b=await 1}}",
    "async function f(){class a{static #b=await 1}}",
    "async function f(){class a{accessor=await 1}}",
    "({a:b.c})=>1",
    "({a:b[c]})=>1",
    "([a.b])=>1",
    "([a[0]=1])=>1",
    "({...a.b})=>1",
    "([...a.b])=>1",
    "({a:(b)})=>1",
    "([(a)])=>1",
    "({a:(x=>1).b})=>1",
    "async({a:b.c})=>1",
    "async([a.b])=>1",
    "async(...[a.b])=>1",
    "x=({a:{b:c.d}})=>1",
    "x=({a:[c.d]})=>1",
    "({...a,}=1)",
    "({...a,})=>1",
    "for({...a,} of b);",
    "for([...a,] of b);",
    "[...a,]=1",
    "({...a,b}=1)",
    "[{...a,}]=1",
    "({x:{...a,}}=1)",
    "([...a,])=>1",
    "new a?.b",
    "new a?.()",
    "new a?.[b]",
    "new a.b?.c",
    "new new a?.b",
    "a?.b``",
    "a?.``",
    "a?.b.c``",
    "new.target?.a",
    "async function f(){for await(;;)break}",
    "async function f(){let a=null;for await(a;;)break}",
    "async function f(){for await(let a=null;;)break}",
    "async function f(){for await(var a;;)break}",
    "function f(){let a;let a}",
    "function f(){let a;var a}",
    "function f(){var a;let a}",
    "function f(){let a;{var a}}",
    "function f(){let a;function a(){}}",
    "function f(){class a{};var a}",
    "function f(){const a=1;var a}",
    "function f(a){let a}",
    "async function f(){let a;let a}",
    "function* f(){let a;var a}",
    "async function* f(){let a;var a}",
    "x=()=>{let a;let a}",
    "x=async()=>{let a;var a}",
    "x={m(){let a;let a}}",
    "x={get m(){let a;var a}}",
    "x={set m(b){let a;var a}}",
    "x={*m(){let a;var a}}",
    "x={async m(){let a;var a}}",
    "x={async*m(){let a;var a}}",
    "class c{m(){let a;var a}}",
    "class c{constructor(){let a;var a}}",
    "class c{static m(){let a;let a}}",
    "class c{#m(){let a;let a}}",
    "(function (a) { let b; var b })",
    "x=function*(){let a;let a}",
    "x=async function(){let a;let a}",
    "x=async function*(){let a;let a}",
    "function f(){a:function g(){}let g}",
    "let {};",
    "let [];",
    "var {};",
    "let [a];",
    "let {a};",
    "var a,[b];",
    "var [b],a;",
    "let a,{b};",
    "const [a];",
    "for(let [a];;);",
    "for(var [a];;);",
    "for(var {a}, b;;);",
    "if(a)var [b];",
    "let [a=1 b]=c",
    "let [a b]=c",
    "let [[a] b]=c",
    "let [{a} b]=c",
    "let {a b}=c",
    "let {a:b c}={}",
    "let {a=1 b}=c",
    "let {a:{b} c}=d",
    "let {a:[b] c}=d",
    "let {[a]:b c}=d",
    "var [a b]=c",
    "function f([a b]){}",
    "function f({a b}){}",
    "([a b])=>1",
    "catch_=0;try{}catch([a b]){}",
    "[a b]=c",
    "let {,}=c",
    "class a{[yield]=1}",
    "class a{[eval=1]=1}",
    "class a{[yield](){}}",
    "class a{static [yield](){}}",
    "class a{get [yield](){}}",
    "class a{set [yield](b){}}",
    "class a{*[yield](){}}",
    "class a{async [yield](){}}",
    "class a{async *[yield](){}}",
    "class a{static [yield]}",
    "class a{[arguments=1]}",
    "class a{[package]}",
    "class a{[delete b]}",
    "class a{[function(){with(x);}](){}}",
    "class a{set b(c,d){}}",
    "class a{m(b){let b}}",
    "class a{static m(b){let b}}",
    "class a{#m(b){let b}}",
    "class a{constructor(b){let b}}",
    "class a{set m(b){let b}}",
    "class a{get #b(c){}}",
    "class a{static get #b(c){}}",
    "class a{set b([c,c]){}}",
    "x={set b([c,c]){}}",
    "class a{#b;c(){delete((this?.a.#b))}}",
    "class a{#b;c(){delete this?.#b}}",
    "class a{#b;c(){delete this.a?.b.#b}}",
    "class a{'constructor'(){}constructor(){}}",
    "class a{'c\\u{6f}nstructor'(){}constructor(){}}",
    "class a{get 'constructor'(){}}",
    "class a{*'constructor'(){}}",
    "class a{async 'constructor'(){}}",
    "class a{async *'constructor'(){}}",
    "class a{set 'constructor'(b){}}",
];

const RIGHT: &[&str] = &[
    "async function f(){class a{b=await}}",
    "async function f(){class a{b=await(1)}}",
    "async function f(){class a{b=await[1]}}",
    "async function f(){class a{b=await+1}}",
    "async function f(){class a{b=await/1/g}}",
    "async function f(){class a{b=async()=>await 1}}",
    "async function f(){class a{b=async function(){await 1}}}",
    "async function f(){class a{b=()=>await}}",
    "async function f(){class a{b=(x=await)=>1}}",
    "async function f(){class a{b=function(){await}}}",
    "async function f(){class a{[await 1]=2}}",
    "async (a)=>1",
    "({a:b.c}=1)",
    "[a.b]=c",
    "({...a.b}=c)",
    "({a=1,...b})=>1",
    "({...a,})",
    "({a,}=1)",
    "[a,]=1",
    "new a()?.b",
    "new a?.3:0",
    "new (a?.b)",
    "new a[b?.c]",
    "new a?b:c",
    "(a?.b)``",
    "function f(){new.target?.a}",
    "async function f(){for await(const a of b);}",
    "async function f(){for await(a of b);}",
    "function f(){let a;{let a}}",
    "function f(){function a(){}function a(){}}",
    "function f(){var a;function a(){}}",
    "function f(a){var a}",
    "function f(){{function g(){}}let g}",
    "for(let [a] of b);",
    "for(var [a] in b);",
    "for(var {a} of b);",
    "let [a]\n=1",
    "let [a,,b]=c",
    "let [,a,]=c",
    "let [a,...b]=c",
    "let {a,}=c",
    "let {a,...b}=c",
    "let [a,,]=c",
    "class a{[010](){}}",
    "class a{[010]=1}",
    "class a{[eval](){}}",
    "class a{[arguments](){}}",
    "class a{yield(){}}",
    "class a{static(){}}",
    "class a{package=1}",
    "x={[yield](){}}",
    "function*g(){class a{[yield](){}}}",
    "async function f(){class a{[await 1](){}}}",
    "x={__proto__:1};class a{[b]=1;yield=2}",
    "{using [a]=null}",
    "class a{set b(c=1){}}",
    "class a{m(b){var b;{let b}}}",
    "class a{constructor(b){var b}}",
    "class a{get #b(){}set #b(c){}}",
    "class a{set b({c}){}}",
    "class a{#b;c(){delete this?.#b.a}}",
    "class a{#b;c(){delete this?.a}}",
    "class a{static 'constructor'(){}}",
    "class a{'constructor'(){}}",
    "class a{['constructor'](){}constructor(){}}",
];

fn parses(text: &str) -> bool {
    Parser::new(Source::from_bytes(text))
        .parse_script(&Scope::new_global(), &mut Interner::default())
        .is_ok()
}

#[test]
fn wrong_scripts_are_refused() {
    let taken: Vec<_> = WRONG.iter().filter(|text| parses(text)).collect();
    assert!(taken.is_empty(), "{taken:#?}");
}

#[test]
fn their_right_neighbours_are_taken() {
    let refused: Vec<_> = RIGHT.iter().filter(|text| !parses(text)).collect();
    assert!(refused.is_empty(), "{refused:#?}");
}

/// A function that waits until it is called would give its error then, and not before the script
/// runs, if the check took what the parser refuses.
#[cfg(feature = "annex-b")]
#[test]
fn the_check_refuses_them_too() {
    let taken: Vec<_> = WRONG
        .iter()
        .filter(|text| {
            let units: Vec<u16> = text.encode_utf16().collect();
            let goal = crate::check::Goal::Script { strict: false };
            crate::check::functions(&units, goal, 0).is_some()
        })
        .collect();
    assert!(taken.is_empty(), "{taken:#?}");
}

/// The body of `new Function` ends with its text: a `}` there opens nothing.
#[test]
fn a_function_body_is_the_whole_text() {
    let body = |text: &str| {
        Parser::new(Source::from_bytes(text))
            .parse_function_body(&mut Interner::default(), false, false)
            .is_ok()
    };
    for text in [
        "return 1 } x",
        "}",
        "return 1 }",
        "let a; let a",
        "let a; var a",
    ] {
        assert!(!body(text), "{text}");
    }
    for text in [
        "",
        "return 1",
        "{ return 1 }",
        "let a; { let a }",
        "var a; var a",
    ] {
        assert!(body(text), "{text}");
    }
}
