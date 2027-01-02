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
