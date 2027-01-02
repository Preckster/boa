#![allow(unused_crate_dependencies)]
//! One group name in two alternatives of a regular expression.

use boa_engine::{Context, Source};

fn eval(code: &str) -> String {
    let context = &mut Context::default();
    context
        .eval(Source::from_bytes(code))
        .expect("the script runs")
        .to_string(context)
        .expect("a string")
        .to_std_string_escaped()
}

#[test]
fn the_group_that_took_part_is_told() {
    let code = r"
        const re = /(?<y>\d{4})-(?<m>\d\d)|(?<m>\d\d)\/(?<y>\d{4})/d;
        const a = re.exec('2027-01');
        const b = re.exec('01/2027');
        JSON.stringify([
            a.groups, Object.keys(a.groups), a.indices.groups.y,
            b.groups, Object.keys(b.groups), b.indices.groups.y,
        ]);
    ";
    assert_eq!(
        eval(code),
        r#"[{"y":"2027","m":"01"},["y","m"],[0,4],{"y":"2027","m":"01"},["y","m"],[3,7]]"#
    );
}

#[test]
fn back_references_and_replacements_follow_it() {
    let code = r"
        const re = /^(?:(?<q>')|(?<q>!))x\k<q>$/;
        JSON.stringify([
            re.test(`'x'`), re.test('!x!'), re.test(`'x!`),
            'ab'.replace(/(?<c>a)|(?<c>b)/g, '<$<c>>'),
        ]);
    ";
    assert_eq!(eval(code), r#"[true,true,false,"<a><b>"]"#);
}

#[test]
fn a_back_reference_is_not_empty_for_the_group_that_was_left_out() {
    // Nothing after the reference makes the match try again.
    let code = r"
        JSON.stringify([
            /(?:(?<x>a)|(?<x>b))\k<x>/.exec('bb'),
            /(?:(?:(?<x>a)|(?<x>b))\k<x>){2}/.exec('aabb'),
            /(?<=\k<x>(?:(?<x>a)|(?<x>b)))c/.test('bbc'),
            /(?<=\k<x>(?:(?<x>a)|(?<x>b)))c/.test('abc'),
        ]);
    ";
    assert_eq!(
        eval(code),
        r#"[["bb",null,"b"],["aabb",null,"b"],true,false]"#
    );
}

#[test]
fn a_name_stays_with_its_group_in_a_lookbehind() {
    // A lookbehind is matched from the right, so its groups are emitted from
    // the right too.
    let code = r"
        const a = /(?<=(?<y>\d{4})-(?<m>\d\d))X/d.exec('2027-01X');
        const b = /(?<=(?<a>.)(?:(?<b>.)|-)(?<=(?<c>.)(?<d>.)))(?<e>.)/.exec('123');
        JSON.stringify([
            a.groups, Object.keys(a.groups), a.indices.groups.m, a.slice(1), b.groups,
            '2027-01X'.replace(/(?<=(?<y>\d{4})-(?<m>\d\d))X/, ' $<y> $<m>'),
        ]);
    ";
    assert_eq!(
        eval(code),
        r#"[{"y":"2027","m":"01"},["y","m"],[5,7],["2027","01"],{"a":"1","b":"2","c":"1","d":"2","e":"3"},"2027-01 2027 01"]"#
    );
}

#[test]
fn one_name_in_two_groups_that_can_both_take_part_is_refused() {
    let code = r"
        const answer = (pattern) => {
            try { new RegExp(pattern); return 'taken'; } catch (e) { return e.name; }
        };
        JSON.stringify([
            // Two disjunctions after each other.
            '(?:(?<a>x)|b)(?:c|(?<a>y))',
            '(?:b|(?<a>x))(?:(?<a>y)|c)',
            '(?=(?<a>x)|b)(?:c|(?<a>y))',
            'z|(?:(?<a>x)|b)(?:c|(?<a>y))',
            // Two alternatives of one disjunction.
            '(?:(?<a>x)|b)|(?:c|(?<a>y))',
            '(?:(?:(?<a>x)|b)(?:c)|(?:d)(?:(?<a>y)))',
            '(?:(?<a>x)|(?:c)(?<a>y))(?:d|e)',
        ].map(answer));
    ";
    assert_eq!(
        eval(code),
        r#"["SyntaxError","SyntaxError","SyntaxError","SyntaxError","taken","taken","taken"]"#
    );
}
