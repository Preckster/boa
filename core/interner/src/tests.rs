use crate::{COMMON_STRINGS_UTF8, COMMON_STRINGS_UTF16, Interner, LONGEST_KEPT, Sym};
use alloc::vec::Vec;
use boa_string::JsString;
use boa_macros::utf16;

#[track_caller]
fn sym_from_usize(index: usize) -> Sym {
    Sym::new(index).expect("Invalid NonZeroUsize")
}

#[test]
fn check_static_strings() {
    let mut interner = Interner::default();

    for (i, &str) in COMMON_STRINGS_UTF8.into_iter().enumerate() {
        assert_eq!(interner.get_or_intern(str), sym_from_usize(i + 1));
    }
}

#[test]
fn check_new_string() {
    let mut interner = Interner::default();

    assert!(interner.get_or_intern("my test string").get() > COMMON_STRINGS_UTF8.len());
}

#[test]
fn check_resolve() {
    let mut interner = Interner::default();

    let utf_8_strings = ["test string", "arguments", "hello"];
    let utf_8_strings = utf_8_strings.into_iter();
    let utf_16_strings = [utf16!("TEST STRING"), utf16!("ARGUMENTS"), utf16!("HELLO")];
    let utf_16_strings = utf_16_strings.into_iter();

    for (s8, s16) in utf_8_strings.zip(utf_16_strings) {
        let sym = interner.get_or_intern(s8);
        let resolved = interner.resolve(sym).unwrap();
        assert_eq!(Some(s8), resolved.utf8());
        let new_sym = interner.get_or_intern(s8);
        assert_eq!(sym, new_sym);

        let sym = interner.get_or_intern(s16);
        let resolved = interner.resolve(sym).unwrap();
        assert_eq!(s16, resolved.utf16());
        let new_sym = interner.get_or_intern(s16);
        assert_eq!(sym, new_sym);
    }
}

#[test]
fn check_static_resolve() {
    let mut interner = Interner::default();

    for (utf8, utf16) in COMMON_STRINGS_UTF8
        .into_iter()
        .copied()
        .zip(COMMON_STRINGS_UTF16.iter().copied())
        .chain([
            ("my test str", utf16!("my test str")),
            ("hello world", utf16!("hello world")),
            (";", utf16!(";")),
        ])
    {
        let sym = interner.get_or_intern_static(utf8, utf16);
        let resolved = interner.resolve(sym).unwrap();
        assert_eq!(Some(utf8), resolved.utf8());
        assert_eq!(utf16, resolved.utf16());

        let new_sym = interner.get_or_intern(utf8);

        assert_eq!(sym, new_sym);
    }
}

#[test]
fn check_unpaired_surrogates() {
    let mut interner = Interner::default();

    let unp = &[
        0xDC15u16, 0xDC19, 'h' as u16, 'e' as u16, 'l' as u16, 'l' as u16, 'o' as u16,
    ];
    let unp2 = &[
        0xDC01u16, 'w' as u16, 'o' as u16, 'r' as u16, 0xDCF4, 'l' as u16, 'd' as u16,
    ];

    let sym = interner.get_or_intern("abc");
    let sym2 = interner.get_or_intern("def");

    let sym3 = interner.get_or_intern(unp);
    let sym4 = interner.get_or_intern(utf16!("ghi"));
    let sym5 = interner.get_or_intern(unp2);

    let sym6 = interner.get_or_intern("jkl");

    assert_eq!(interner.resolve_expect(sym).utf8(), Some("abc"));
    assert_eq!(interner.resolve_expect(sym).utf16(), utf16!("abc"));

    assert_eq!(interner.resolve_expect(sym2).utf8(), Some("def"));
    assert_eq!(interner.resolve_expect(sym2).utf16(), utf16!("def"));

    assert!(interner.resolve_expect(sym3).utf8().is_none());
    assert_eq!(interner.resolve_expect(sym3).utf16(), unp);

    assert_eq!(interner.resolve_expect(sym4).utf8(), Some("ghi"));
    assert_eq!(interner.resolve_expect(sym4).utf16(), utf16!("ghi"));

    assert!(interner.resolve_expect(sym5).utf8().is_none());
    assert_eq!(interner.resolve_expect(sym5).utf16(), unp2);

    assert_eq!(interner.resolve_expect(sym6).utf8(), Some("jkl"));
    assert_eq!(interner.resolve_expect(sym6).utf16(), utf16!("jkl"));
}

#[test]
fn check_empty_interner() {
    let interner = Interner::default();

    let sym = sym_from_usize(123); // Choose an arbitrary symbol

    assert!(interner.resolve(sym).is_none());
}

#[test]
fn check_capacity() {
    let interner = Interner::with_capacity(100);

    let sym = sym_from_usize(123); // Choose an arbitrary symbol

    assert!(interner.resolve(sym).is_none());
}

#[test]
fn check_is_latin1() {
    static STATIC_STR: &str = "static_latin1";
    static STATIC_UTF16: &[u16] = &[
        's' as u16, 't' as u16, 'a' as u16, 't' as u16, 'i' as u16, 'c' as u16, '_' as u16,
        'l' as u16, 'a' as u16, 't' as u16, 'i' as u16, 'n' as u16, '1' as u16,
    ];

    let mut interner = Interner::default();

    // Common/static strings (e.g. keywords) are always Latin1.
    let common_sym = interner.get_or_intern("break");
    assert!(interner.is_latin1(common_sym));

    // Dynamic ASCII string.
    let ascii_sym = interner.get_or_intern("hello_world");
    assert!(interner.is_latin1(ascii_sym));

    // Dynamic non-ASCII but Latin1-encodable (U+0080..=U+00FF).
    let latin1_sym = interner.get_or_intern(&[0x00E9u16, 0x00FC, 0x00F1][..]);
    assert!(interner.is_latin1(latin1_sym));

    // Dynamic non-Latin1 (code unit > 0xFF).
    let non_latin1_sym = interner.get_or_intern(&[0x4E2Du16, 0x6587][..]);
    assert!(!interner.is_latin1(non_latin1_sym));

    // Boundary: U+00FF (last Latin1) and U+0100 (first non-Latin1).
    let boundary_sym = interner.get_or_intern(&[0x00FFu16][..]);
    assert!(interner.is_latin1(boundary_sym));
    let boundary_non_sym = interner.get_or_intern(&[0x0100u16][..]);
    assert!(!interner.is_latin1(boundary_non_sym));

    // get_or_intern_static also caches correctly.
    let static_sym = interner.get_or_intern_static(STATIC_STR, STATIC_UTF16);
    assert!(interner.is_latin1(static_sym));
}

#[test]
fn the_empty_string_is_the_common_one_after_a_string_without_utf8() {
    let mut interner = Interner::default();

    // An unpaired surrogate has no UTF-8 form: the interner keeps an empty one as a marker.
    let surrogate = interner.get_or_intern(&[0xD800u16][..]);

    let empty = &[0u16; 0][..];
    assert_eq!(interner.get(""), Some(Sym::EMPTY_STRING));
    assert_eq!(interner.get(empty), Some(Sym::EMPTY_STRING));
    assert_eq!(interner.get_or_intern(""), Sym::EMPTY_STRING);
    assert_eq!(interner.get(&[0xD800u16][..]), Some(surrogate));
    // A common string is found as one, whatever the script has added.
    assert_eq!(interner.get("break"), Some(Sym::BREAK));
}

#[test]
fn a_js_string_is_made_once_and_is_the_text() {
    let mut interner = Interner::default();
    let long = "x".repeat(LONGEST_KEPT + 1);
    let kept = "y".repeat(LONGEST_KEPT);
    let texts = ["caf\u{e9}", "\u{4e2d}", "a_name", "\u{1f600}", &kept];
    // Asked for in another order than made, so that places in the list stay empty for a while.
    let symbols = texts.map(|text| interner.get_or_intern(text));
    for (symbol, text) in symbols.into_iter().zip(texts).rev() {
        let first = interner.js_string(symbol);
        let second = interner.js_string(symbol);
        assert_eq!(first, JsString::from(text));
        assert_eq!(second, first);
        // The interner, `first` and `second` hold one string.
        assert_eq!(first.refcount(), Some(3));
    }

    // A long text is not kept.
    let symbol = interner.get_or_intern(long.as_str());
    assert_eq!(interner.js_string(symbol), long.as_str());
    assert_eq!(interner.js_string(symbol).refcount(), Some(1));

    // Half a surrogate pair has no UTF-8 form.
    let half = interner.get_or_intern(&[0x61u16, 0xD800][..]);
    assert_eq!(interner.js_string(half), [0x61u16, 0xD800][..]);
    assert_eq!(interner.js_string(Sym::EMPTY_STRING), "");
    assert_eq!(interner.js_string(Sym::BREAK), "break");
}

#[test]
fn both_forms_of_a_text_are_right() {
    // Around the end of ASCII and with other lengths than a multiple of eight.
    let texts = [
        "a",
        "\u{7f}",
        "\u{80}",
        "abcdefg\u{7f}h",
        "abcdefgh\u{80}",
        "abc\u{ff}",
        "\u{100}bc",
        "a\u{1f600}",
    ];
    for text in texts {
        let units: Vec<u16> = text.encode_utf16().collect();
        let (mut from_utf8, mut from_utf16) = (Interner::default(), Interner::default());
        let one = from_utf8.get_or_intern(text);
        let two = from_utf16.get_or_intern(units.as_slice());
        for (interner, symbol) in [(&from_utf8, one), (&from_utf16, two)] {
            let found = interner.resolve_expect(symbol);
            assert_eq!(found.utf8(), Some(text));
            assert_eq!(found.utf16(), units.as_slice());
        }
    }
}
