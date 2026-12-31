//! A string that is built piece by piece with `+=` or `+` is not copied for each piece (topic `appended-text`, see
//! `PRECK.md`, and `JsString::append`).

use crate::{Context, JsString, JsValue, Source, js_string, string::TEST_MAX_LEN};

const PIECES: u32 = 20_000;

/// Runs `script`, which leaves an array `all` of the strings it made, one after each piece, and returns them.
fn strings(script: &str) -> Vec<JsString> {
    let mut context = Context::default();
    let script = format!("const all = []; const n = {PIECES}; {script}; all");
    let all = context
        .eval(Source::from_bytes(&script))
        .expect("the script runs")
        .as_object()
        .expect("an array");
    let len = all.length_of_array_like(&mut context).expect("a length");
    (0..len)
        .map(|i| {
            let value: JsValue = all.get(i, &mut context).expect("an element");
            value.as_string().expect("a string")
        })
        .collect()
}

/// How often the characters are somewhere else than those of the string before.
fn moves(all: &[JsString]) -> usize {
    let start = |text: &JsString| match text.variant() {
        crate::string::JsStrVariant::Latin1(units) => units.as_ptr().addr(),
        crate::string::JsStrVariant::Utf16(units) => units.as_ptr().addr(),
    };
    all.windows(2)
        .filter(|pair| pair[0].len() >= 1024 && start(&pair[0]) != start(&pair[1]))
        .count()
}

#[test]
fn every_way_of_adding_to_the_end_fills_the_room() {
    for (script, end) in [
        (
            "let s = ''; for (let i = 0; i < n; i++) { s += '<tr><td>'; all.push(s); }",
            "<tr><td>",
        ),
        (
            "var s = ''; for (var i = 0; i < n; i++) { s += '<tr><td>'; all.push(s); }",
            "<tr><td>",
        ),
        (
            "const o = { s: '' }; for (let i = 0; i < n; i++) { o.s += '<tr><td>'; all.push(o.s); }",
            "<tr><td>",
        ),
        (
            "let s = ''; for (let i = 0; i < n; i++) { s = s + '<tr>' + i; all.push(s); }",
            "<tr>19999",
        ),
        (
            "let s = ''; for (let i = 0; i < n; i++) { s += '<tr>\\u20ac<td'; all.push(s); }",
            "<tr>\u{20ac}<td",
        ),
        // A number after a string.
        (
            "let s = 'x'.repeat(2000); for (let i = 0; i < n; i++) { s += 7; all.push(s); }",
            "77",
        ),
    ] {
        let all = strings(script);
        assert_eq!(all.len(), PIECES as usize, "{script}");
        assert!(moves(&all) < 20, "{script}: {}", moves(&all));
        let last = all.last().expect("not empty");
        assert!(last.ends_with(JsString::from(end).as_str()), "{script}");
        assert!(last.starts_with(all[100].as_str()), "{script}");
    }
}

#[test]
fn the_longest_length_still_throws_at_the_plus() {
    const LIMIT: usize = 8000;
    for script in [
        "let s = ''; try { for (;;) s += 'abc'; } catch (e) { `${e.name} ${s.length}` }",
        "let s = ''; try { for (;;) s = s + 'ab' + 1; } catch (e) { `${e.name} ${s.length}` }",
    ] {
        TEST_MAX_LEN.set(LIMIT);
        let result = Context::default().eval(Source::from_bytes(script));
        TEST_MAX_LEN.set(JsString::MAX_LEN);
        let wanted = js_string!("RangeError 7998");
        assert_eq!(
            result.expect("the script runs").as_string(),
            Some(wanted),
            "{script}"
        );
    }
}
