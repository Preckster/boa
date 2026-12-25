//! A search that may only match where it begins (`Matches::only_here`, a change of the Boa fork).

use regress::Regex;

/// Where a search for `b+` in `abbab` begins, and what it finds with `only_here`.
const ROWS: [(usize, Option<std::ops::Range<usize>>); 6] = [
    (0, None),
    (1, Some(1..3)),
    (2, Some(2..3)),
    (3, None),
    (4, Some(4..5)),
    (5, None),
];

#[test]
fn only_here_tries_one_position() {
    // For the class, regress looks for a first byte before it tries a position; for `b+` it does not.
    for pattern in ["b+", "[bc]+"] {
        let regex = Regex::new(pattern).unwrap();
        for (start, expected) in ROWS {
            let here = regex.find_from("abbab", start).only_here(true).next();
            assert_eq!(
                here.map(|m| m.range()),
                expected,
                "UTF-8, {pattern}, {start}"
            );
            let here = regex.find_from_ascii("abbab", start).only_here(true).next();
            assert_eq!(
                here.map(|m| m.range()),
                expected,
                "ASCII, {pattern}, {start}"
            );
        }
        let later = regex.find_from("abbab", 3).only_here(false).next();
        assert_eq!(later.map(|m| m.range()), Some(4..5), "{pattern}");
    }
}

#[cfg(feature = "utf16")]
#[test]
fn only_here_tries_one_position_in_code_units() {
    let regex = Regex::new("b+").unwrap();
    let units: Vec<u16> = "abbab".encode_utf16().collect();
    for (start, expected) in ROWS {
        let here = regex.find_from_ucs2(&units, start).only_here(true).next();
        assert_eq!(here.map(|m| m.range()), expected, "UCS-2, {start}");
        let here = regex.find_from_utf16(&units, start).only_here(true).next();
        assert_eq!(here.map(|m| m.range()), expected, "UTF-16, {start}");
    }
}

#[test]
fn only_here_still_looks_behind_and_ahead() {
    let found = |pattern: &str, start| {
        let regex = Regex::new(pattern).unwrap();
        let found = regex.find_from("xab", start).only_here(true).next();
        found.map(|m| m.range())
    };
    assert_eq!(found("(?<=x)a(?=b)", 1), Some(1..2));
    assert_eq!(found("^a", 1), None);
    assert_eq!(found("", 3), Some(3..3));
}
