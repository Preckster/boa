#![allow(clippy::redundant_clone)]

use std::hash::{BuildHasher, BuildHasherDefault, Hash};

use crate::{
    CodePoint, CommonJsStringBuilder, JsStr, JsString, JsStringKind, Latin1JsStringBuilder,
    StaticJsStrings, StaticString, Utf16JsStringBuilder,
};

use rustc_hash::FxHasher;

fn hash_value<T: Hash>(value: &T) -> u64 {
    BuildHasherDefault::<FxHasher>::default().hash_one(value)
}

const fn ascii_to_utf16<const LEN: usize>(ascii: &[u8; LEN]) -> [u16; LEN] {
    let mut array = [0; LEN];
    let mut i = 0;
    while i < LEN {
        array[i] = ascii[i] as u16;
        i += 1;
    }
    array
}

#[test]
fn empty() {
    let s = StaticJsStrings::EMPTY_STRING;
    assert_eq!(&s, &[]);
}

#[test]
fn refcount() {
    let x = JsString::from("Hello world");
    assert_eq!(x.refcount(), Some(1));

    {
        let y = x.clone();
        assert_eq!(x.refcount(), Some(2));
        assert_eq!(y.refcount(), Some(2));

        {
            let z = y.clone();
            assert_eq!(x.refcount(), Some(3));
            assert_eq!(y.refcount(), Some(3));
            assert_eq!(z.refcount(), Some(3));
        }

        assert_eq!(x.refcount(), Some(2));
        assert_eq!(y.refcount(), Some(2));
    }

    assert_eq!(x.refcount(), Some(1));
}

#[test]
fn static_refcount() {
    let x = StaticJsStrings::EMPTY_STRING;
    assert_eq!(x.refcount(), None);

    {
        let y = x.clone();
        assert_eq!(x.refcount(), None);
        assert_eq!(y.refcount(), None);
    };

    assert_eq!(x.refcount(), None);
}

#[test]
fn ptr_eq() {
    let x = JsString::from("Hello");
    let y = x.clone();

    assert!(!x.is_static());

    assert_eq!(x.ptr.addr(), y.ptr.addr());

    let z = JsString::from("Hello");
    assert_ne!(x.ptr.addr(), z.ptr.addr());
    assert_ne!(y.ptr.addr(), z.ptr.addr());
}

#[test]
fn static_ptr_eq() {
    let x = StaticJsStrings::EMPTY_STRING;
    let y = x.clone();

    assert!(x.is_static());

    assert_eq!(x.ptr.addr(), y.ptr.addr());

    let z = StaticJsStrings::EMPTY_STRING;
    assert_eq!(x.ptr.addr(), z.ptr.addr());
    assert_eq!(y.ptr.addr(), z.ptr.addr());
}

#[test]
fn as_str() {
    const HELLO: &[u16] = &ascii_to_utf16(b"Hello");
    let x = JsString::from(HELLO);

    assert_eq!(&x, HELLO);
}

#[test]
fn hash() {
    const HELLOWORLD: JsStr<'_> = JsStr::latin1("Hello World!".as_bytes());
    let x = JsString::from(HELLOWORLD);

    assert_eq!(x.as_str(), HELLOWORLD);

    assert!(HELLOWORLD.is_latin1());
    assert!(x.as_str().is_latin1());

    let s_hash = hash_value(&HELLOWORLD);
    let x_hash = hash_value(&x);

    assert_eq!(s_hash, x_hash);
}

#[test]
fn repeat() {
    for pattern in ["a", "abc", "é", "a✓b"] {
        for count in [0, 1, 2, 3, 7, 1000] {
            let repeated = JsString::from(pattern)
                .repeat(count)
                .expect("far below the limit");
            assert_eq!(
                repeated,
                JsString::from(pattern.repeat(count).as_str()),
                "{pattern} {count}"
            );
        }
    }
    assert!(
        JsString::from("ab")
            .repeat(JsString::MAX_LEN / 2 + 1)
            .is_none()
    );
    assert!(JsString::from("ab").repeat(usize::MAX).is_none());
}

#[test]
fn concat() {
    const Y: &[u16] = &ascii_to_utf16(b", ");
    const W: &[u16] = &ascii_to_utf16(b"!");

    let x = JsString::from("hello");
    let z = JsString::from("world");

    let xy = JsString::concat(x.as_str(), JsString::from(Y).as_str());
    assert_eq!(&xy, &ascii_to_utf16(b"hello, "));
    assert_eq!(xy.refcount(), Some(1));

    let xyz = JsString::concat(xy.as_str(), z.as_str());
    assert_eq!(&xyz, &ascii_to_utf16(b"hello, world"));
    assert_eq!(xyz.refcount(), Some(1));

    let xyzw = JsString::concat(xyz.as_str(), JsString::from(W).as_str());
    assert_eq!(&xyzw, &ascii_to_utf16(b"hello, world!"));
    assert_eq!(xyzw.refcount(), Some(1));
}

#[test]
fn trim_start_non_ascii_to_ascii() {
    let s = "\u{2029}abc";
    let x = JsString::from(s);

    let y = x.trim_start();

    assert_eq!(&y, s.trim_start());
}

#[test]
fn conversion_to_known_static_js_string() {
    const JS_STR_U8: &JsStr<'_> = &JsStr::latin1("length".as_bytes());
    const JS_STR_U16: &JsStr<'_> = &JsStr::utf16(&ascii_to_utf16(b"length"));

    assert!(JS_STR_U8.is_latin1());
    assert!(!JS_STR_U16.is_latin1());

    assert_eq!(JS_STR_U8, JS_STR_U8);
    assert_eq!(JS_STR_U16, JS_STR_U16);

    assert_eq!(JS_STR_U8, JS_STR_U16);
    assert_eq!(JS_STR_U16, JS_STR_U8);

    assert_eq!(hash_value(JS_STR_U8), hash_value(JS_STR_U16));

    let string = StaticJsStrings::get_string(JS_STR_U8);

    assert!(string.is_some());
    assert!(string.unwrap().as_str().is_latin1());

    let string = StaticJsStrings::get_string(JS_STR_U16);

    assert!(string.is_some());
    assert!(string.unwrap().as_str().is_latin1());
}

#[test]
fn to_std_string_escaped() {
    assert_eq!(
        JsString::from("Hello, \u{1D49E} world!").to_std_string_escaped(),
        "Hello, \u{1D49E} world!"
    );

    assert_eq!(
        JsString::from("Hello, world!").to_std_string_escaped(),
        "Hello, world!"
    );

    // 15 should not be escaped.
    let unpaired_surrogates: [u16; 3] = [0xDC58, 0xD83C, 0x0015];
    assert_eq!(
        JsString::from(&unpaired_surrogates).to_std_string_escaped(),
        "\\uDC58\\uD83C\u{15}"
    );
}

#[test]
fn from_static_js_string() {
    static STATIC_HELLO_WORLD: StaticString =
        StaticString::new(JsStr::latin1("hello world".as_bytes()));
    static STATIC_EMOJIS: StaticString = StaticString::new(JsStr::utf16(&[
        0xD83C, 0xDFB9, 0xD83C, 0xDFB6, 0xD83C, 0xDFB5,
    ])); // 🎹🎶🎵

    let latin1 = JsString::from_static(&STATIC_HELLO_WORLD);
    let utf16 = JsString::from_static(&STATIC_EMOJIS);

    // content compare
    assert_eq!(latin1, "hello world");
    assert_eq!(utf16, "🎹🎶🎵");

    // refcount check
    let clone = latin1.clone();

    assert_eq!(clone, latin1);

    let clone = utf16.clone();

    assert_eq!(clone, utf16);

    assert!(latin1.refcount().is_none());
    assert!(utf16.refcount().is_none());

    // `is_latin1` check
    assert!(latin1.as_str().is_latin1());
    assert!(!utf16.as_str().is_latin1());
}

#[test]
fn compare_static_and_dynamic_js_string() {
    static STATIC_HELLO_WORLD: StaticString =
        StaticString::new(JsStr::latin1("hello world".as_bytes()));
    static STATIC_EMOJIS: StaticString = StaticString::new(JsStr::utf16(&[
        0xD83C, 0xDFB9, 0xD83C, 0xDFB6, 0xD83C, 0xDFB5,
    ])); // 🎹🎶🎵

    let static_latin1 = JsString::from_static(&STATIC_HELLO_WORLD);
    let static_utf16 = JsString::from_static(&STATIC_EMOJIS);

    let dynamic_latin1 = JsString::from(JsStr::latin1("hello world".as_bytes()));
    let dynamic_utf16 = JsString::from(&[0xD83C, 0xDFB9, 0xD83C, 0xDFB6, 0xD83C, 0xDFB5]);

    // content compare
    assert_eq!(static_latin1, dynamic_latin1);
    assert_eq!(static_utf16, dynamic_utf16);

    // length check
    assert_eq!(static_latin1.len(), dynamic_latin1.len());
    assert_eq!(static_utf16.len(), dynamic_utf16.len());

    // `is_static` check
    assert!(static_latin1.is_static());
    assert!(static_utf16.is_static());
    assert!(!dynamic_latin1.is_static());
    assert!(!dynamic_utf16.is_static());
}

#[test]
#[allow(clippy::cast_possible_truncation)]
#[allow(clippy::undocumented_unsafe_blocks)]
fn js_string_builder() {
    let s = "2024年5月21日";
    let utf16 = s.encode_utf16().collect::<Vec<_>>();
    let s_utf16 = utf16.as_slice();
    let ascii = "Lorem ipsum dolor sit amet";
    let s_ascii = ascii.as_bytes();
    let latin1_as_utf8_literal = "Déjà vu";
    let s_latin1_literal: &[u8] = &[
        b'D', 0xE9, /* é */
        b'j', 0xE0, /* à */
        b' ', b'v', b'u',
    ];

    // latin1 builder -- test

    // push ascii
    let mut builder = Latin1JsStringBuilder::new();
    for &code in s_ascii {
        builder.push(code);
    }
    let s_builder = builder.build().unwrap_or_default();
    assert_eq!(s_builder, ascii);

    // push latin1
    let mut builder = Latin1JsStringBuilder::new();
    for &code in s_latin1_literal {
        builder.push(code);
    }
    let s_builder = unsafe { builder.build_as_latin1() };
    assert_eq!(
        s_builder.to_std_string().unwrap_or_default(),
        latin1_as_utf8_literal
    );

    // from_iter ascii
    let s_builder = s_ascii
        .iter()
        .copied()
        .collect::<Latin1JsStringBuilder>()
        .build()
        .unwrap_or_default();
    assert_eq!(s_builder.to_std_string().unwrap_or_default(), ascii);

    // from_iter latin1
    let s_builder = unsafe {
        s_latin1_literal
            .iter()
            .copied()
            .collect::<Latin1JsStringBuilder>()
            .build_as_latin1()
    };
    assert_eq!(
        s_builder.to_std_string().unwrap_or_default(),
        latin1_as_utf8_literal
    );

    // extend_from_slice ascii
    let mut builder = Latin1JsStringBuilder::new();
    builder.extend_from_slice(s_ascii);
    let s_builder = builder.build().unwrap_or_default();
    assert_eq!(s_builder.to_std_string().unwrap_or_default(), ascii);

    // extend_from_slice latin1
    let mut builder = Latin1JsStringBuilder::new();
    builder.extend_from_slice(s_latin1_literal);
    let s_builder = unsafe { builder.build_as_latin1() };
    assert_eq!(
        s_builder.to_std_string().unwrap_or_default(),
        latin1_as_utf8_literal
    );

    // build from utf16 encoded string
    let s_builder = s
        .as_bytes()
        .iter()
        .copied()
        .collect::<Latin1JsStringBuilder>()
        .build();
    assert_eq!(None, s_builder);

    let s_builder = s_utf16
        .iter()
        .copied()
        .map(|v| v as u8)
        .collect::<Latin1JsStringBuilder>()
        .build();
    assert_eq!(None, s_builder);

    // utf16 builder -- test

    // push
    let mut builder = Utf16JsStringBuilder::new();
    for &code in s_utf16 {
        builder.push(code);
    }
    let s_builder = builder.build();
    assert_eq!(s_builder.to_std_string().unwrap_or_default(), s);

    // from_iter
    let s_builder = s_utf16
        .iter()
        .copied()
        .collect::<Utf16JsStringBuilder>()
        .build();
    assert_eq!(s_builder.to_std_string().unwrap_or_default(), s);

    // extend_from_slice
    let mut builder = Utf16JsStringBuilder::new();
    builder.extend_from_slice(s_utf16);
    let s_builder = builder.build();
    assert_eq!(s_builder.to_std_string().unwrap_or_default(), s);
}

#[test]
fn clone_builder() {
    // latin1 builder -- test
    let origin = Latin1JsStringBuilder::from(&b"0123456789"[..]);
    let empty_origin = Latin1JsStringBuilder::new();

    // clone == origin
    let cloned = origin.clone();
    assert_eq!(origin, cloned);

    // clone_from == origin
    let mut cloned_from = Latin1JsStringBuilder::new();
    cloned_from.clone_from(&origin);
    assert_eq!(origin, cloned_from);

    // clone == origin(empty)
    let cloned = empty_origin.clone();
    assert_eq!(empty_origin, cloned);

    // clone_from == origin(empty)

    cloned_from.clone_from(&empty_origin);
    assert!(cloned_from.capacity() > 0); // Should not be reallocated so the capacity is preserved.
    assert_eq!(empty_origin, cloned_from);

    // clone_from(empty) == origin(empty)
    let mut cloned_from = Latin1JsStringBuilder::new();
    cloned_from.clone_from(&empty_origin);
    assert_eq!(cloned_from.capacity(), 0);
    assert_eq!(empty_origin, cloned_from);

    // utf16 builder -- test
    let s = "2024年5月21日";

    let origin = Utf16JsStringBuilder::from(s.encode_utf16().collect::<Vec<_>>().as_slice());
    let empty_origin = Utf16JsStringBuilder::new();
    // clone == origin
    let cloned = origin.clone();
    assert_eq!(origin, cloned);

    // clone_from == origin(empty)
    let mut cloned_from = Utf16JsStringBuilder::new();
    cloned_from.clone_from(&origin);

    assert_eq!(origin, cloned_from);
    // clone == origin(empty)
    let cloned = empty_origin.clone();
    assert_eq!(empty_origin, cloned);

    // clone_from == origin(empty)

    cloned_from.clone_from(&empty_origin);
    assert!(cloned_from.capacity() > 0); // should not be reallocated so the capacity is preserved.
    assert_eq!(empty_origin, cloned_from);

    // clone_from(empty) == origin(empty)
    let mut cloned_from = Utf16JsStringBuilder::new();
    cloned_from.clone_from(&empty_origin);
    assert_eq!(cloned_from.capacity(), 0);
    assert_eq!(empty_origin, cloned_from);
}

#[test]
fn common_js_string_builder() {
    let utf16 = "2024年5月21日".encode_utf16().collect::<Vec<_>>();
    let s_utf16 = utf16.as_slice();
    let s = "Lorem ipsum dolor sit amet";
    let js_str_utf16 = JsStr::utf16(s_utf16);
    let js_str_ascii = JsStr::latin1(s.as_bytes());
    let latin1_bytes = [
        b'D', 0xE9, /* é */
        b'j', 0xE0, /* à */
        b' ', b'v', b'u',
    ];
    let ch = '🎹';
    let mut builder = CommonJsStringBuilder::with_capacity(10);
    builder += ch;
    builder += s;
    builder += js_str_utf16;
    builder += js_str_ascii;
    builder += ch;
    assert_eq!(builder.len(), 5);
    let js_string = builder.build_from_utf16();
    assert_eq!(
        js_string,
        "🎹Lorem ipsum dolor sit amet2024年5月21日Lorem ipsum dolor sit amet🎹"
    );
    let mut builder = CommonJsStringBuilder::new();
    for b in latin1_bytes {
        builder += b;
    }
    builder += s_utf16;
    builder += ch;
    let js_string = builder.build();
    assert_eq!(
        js_string.to_std_string().unwrap_or_default(),
        "Déjà vu2024年5月21日🎹"
    );
}

// Topic `string-edges`: Miri stops at the arithmetic on the pointer of a builder without memory.
#[test]
fn a_builder_takes_an_empty_slice() {
    let mut latin1 = Latin1JsStringBuilder::new();
    latin1.extend_from_slice(&[]);
    assert!(latin1.is_empty());
    latin1.extend_from_slice(b"ab");
    latin1.extend_from_slice(&[]);
    assert_eq!(latin1.len(), 2);

    let mut utf16 = Utf16JsStringBuilder::new();
    utf16.extend_from_slice(&[]);
    assert!(utf16.is_empty());
    utf16 += &Utf16JsStringBuilder::new();
    assert!(utf16.is_empty());
}

#[test]
fn code_points_optimization() {
    // Test Latin1 optimization with extended Latin1 characters
    let latin1_str = JsStr::latin1(b"Caf\xe9 na\xefve"); // "Café naïve" in Latin1 encoding
    let latin1_points: Vec<CodePoint> = latin1_str.code_points().collect();
    let expected_latin1: Vec<CodePoint> = "Café naïve".chars().map(CodePoint::Unicode).collect();
    assert_eq!(latin1_points, expected_latin1);

    // Test UTF-16 behavior unchanged (including non-ASCII)
    let utf16_str = JsStr::utf16(&[
        0x0043, 0x0061, 0x0066, 0x00E9, // "Café"
        0x0020, // space
        0x006E, 0x0061, 0x00EF, 0x0076, 0x0065, // "naïve"
    ]);
    let utf16_points: Vec<CodePoint> = utf16_str.code_points().collect();
    assert_eq!(latin1_points, utf16_points); // Same result for same content
}

#[test]
fn slice() {
    let sliced = {
        let base_str = JsString::from("Hello World");
        assert_eq!(base_str.kind(), JsStringKind::Latin1Sequence);

        base_str.slice(1, 5)
    };
    assert_eq!(sliced, JsString::from("ello"));
    assert_eq!(sliced.kind(), JsStringKind::Slice);

    let sliced2 = sliced.slice(1, 3);
    drop(sliced);
    assert_eq!(sliced2, JsString::from("ll"));
    assert_eq!(sliced2.kind(), JsStringKind::Slice);

    let sliced3 = sliced2.slice(0, 2);
    drop(sliced2);
    assert_eq!(sliced3, JsString::from("ll"));
    assert_eq!(sliced3.kind(), JsStringKind::Slice);

    let sliced4 = sliced3.slice(0, 2);
    drop(sliced3);
    assert_eq!(sliced4, JsString::from("ll"));
    assert_eq!(sliced4.kind(), JsStringKind::Slice);

    let sliced4 = sliced4.slice(0, 2);
    assert_eq!(sliced4, JsString::from("ll"));
    assert_eq!(sliced4.kind(), JsStringKind::Slice);

    let sliced5 = sliced4.slice(1, 1);
    assert_eq!(sliced5, JsString::from(""));
    assert_eq!(sliced5.kind(), JsStringKind::Static);

    assert_eq!(sliced5.slice(4, 4), StaticJsStrings::EMPTY_STRING);
}

#[test]
fn split() {
    let base_str = JsString::from("Hello World");
    assert_eq!(base_str.kind(), JsStringKind::Latin1Sequence);

    let str1 = base_str.slice(0, 5);
    let str2 = base_str.slice(6, base_str.len());

    assert_eq!(str1, JsString::from("Hello"));
    assert_eq!(str2, JsString::from("World"));

    let str3 = str1.clone();
    drop(str1);
    assert_eq!(str3, JsString::from("Hello"));
    drop(base_str);
    assert_eq!(str3, JsString::from("Hello"));
}

#[test]
fn trim() {
    // Very basic test for trimming. The extensive testing is done by `boa_engine`.
    let base_str = JsString::from(" \u{000B} Hello World \t ");
    assert_eq!(base_str.trim(), JsString::from("Hello World"));
}

#[test]
fn starts_with_and_ends_with_basic() {
    let basic = JsString::from("abcdef");
    let start_needle = JsStr::latin1("abc".as_bytes());
    assert!(basic.starts_with(start_needle));
    assert!(!basic.ends_with(start_needle));

    let end_needle = JsStr::latin1("def".as_bytes());
    assert!(!basic.starts_with(end_needle));
    assert!(basic.ends_with(end_needle));
}

#[test]
#[allow(clippy::float_cmp)]
fn to_number() {
    // `Infinity`, `+Infinity` and `-Infinity` are the only spellings of the infinite
    // `StrUnsignedDecimalLiteral`. Every other casing, abbreviation or sign combination is not a
    // `StringNumericLiteral` and must be `NaN`.
    assert_eq!(JsString::from("Infinity").to_number(), f64::INFINITY);
    assert_eq!(JsString::from("+Infinity").to_number(), f64::INFINITY);
    assert_eq!(JsString::from("-Infinity").to_number(), f64::NEG_INFINITY);
    for invalid in [
        "inf",
        "INF",
        "Inf",
        "infinity",
        "+inf",
        "-inf",
        "+Inf",
        "-Inf",
        "+INF",
        "-INF",
        "+infinity",
        "-infinity",
        "+INFINITY",
        "-INFINITY",
        "+iNfInItY",
    ] {
        assert!(
            JsString::from(invalid).to_number().is_nan(),
            "`{invalid}` is not a `StringNumericLiteral`"
        );
    }

    // A `NonDecimalIntegerLiteral` is a bare sequence of digits, so a sign after the prefix is
    // invalid.
    assert_eq!(JsString::from("0x10").to_number(), 16.0);
    assert_eq!(JsString::from("0X10").to_number(), 16.0);
    assert_eq!(JsString::from("0b101").to_number(), 5.0);
    assert_eq!(JsString::from("0o17").to_number(), 15.0);
    // Wider than `u32`, so this takes the slow path.
    assert_eq!(JsString::from("0x1FFFFFFFF").to_number(), 8_589_934_591.0);
    for invalid in [
        "0x", "0b", "0o", "0x+1", "0x-1", "0x+0", "0b+1", "0b-1", "0o+7", "0o-7",
    ] {
        assert!(
            JsString::from(invalid).to_number().is_nan(),
            "`{invalid}` is not a `StringNumericLiteral`"
        );
    }

    // `StrWhiteSpace` around the literal is stripped before it is parsed.
    assert_eq!(JsString::from("").to_number(), 0.0);
    assert_eq!(JsString::from(" \t\n").to_number(), 0.0);
    assert_eq!(
        JsString::from(" \t-Infinity\n ").to_number(),
        f64::NEG_INFINITY
    );
    assert!(JsString::from(" -inf ").to_number().is_nan());
    assert!(JsString::from(" 0x+1 ").to_number().is_nan());

    // A decimal literal too large for `f64` is still a `StringNumericLiteral`; its
    // `StringNumericValue` rounds to an infinity and must not be rejected.
    assert_eq!(JsString::from("1e400").to_number(), f64::INFINITY);
    assert_eq!(JsString::from("-1e400").to_number(), f64::NEG_INFINITY);
    assert_eq!(JsString::from("1e999").to_number(), f64::INFINITY);
}

#[test]
fn index_of_from_a_position() {
    let wide = JsString::from("a\u{4e2d}a\u{4e2d}a");
    for (text, search, from, found) in [
        (&JsString::from("abcabc"), "abc", 0, Some(0)),
        (&JsString::from("abcabc"), "abc", 1, Some(3)),
        (&JsString::from("abcabc"), "abc", 3, Some(3)),
        (&JsString::from("abcabc"), "abc", 4, None),
        (&JsString::from("abcabc"), "c", 6, None),
        (&JsString::from("abcabc"), "c", 7, None),
        (&JsString::from("abcabc"), "", 6, Some(6)),
        (&JsString::from("abcabc"), "", 7, None),
        (&wide, "a", 1, Some(2)),
        (&wide, "\u{4e2d}a", 2, Some(3)),
    ] {
        let search = JsString::from(search);
        assert_eq!(text.index_of(search.as_str(), from), found);
    }
}

/// Against a comparison at every place, with both widths of units on both sides. Few different units, so that
/// there are many matches and near matches; lengths around the blocks of the search.
#[test]
fn index_of_finds_what_a_comparison_at_every_place_finds() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut below = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % n as u64).expect("less than `n`")
    };
    let mut found_some = 0;
    for round in 0..20_000 {
        // `0x161` ends with the byte of `a`.
        let units: &[u16] = if round % 2 == 0 {
            &[0x61, 0x61, 0x62]
        } else {
            &[0x61, 0x61, 0x62, 0x161, 0x4e2d]
        };
        let mut text = |length: usize| -> Vec<u16> {
            (0..length).map(|_| units[below(units.len())]).collect()
        };
        let (wide_text, wide_search) = (text(round % 131), text(1 + round % 7));
        let from = round % 40;
        let expected = (from..wide_text.len()).find(|&i| wide_text[i..].starts_with(&wide_search));
        found_some += usize::from(expected.is_some());

        let narrow = |units: &[u16]| -> Option<Vec<u8>> {
            units.iter().map(|&unit| u8::try_from(unit).ok()).collect()
        };
        let (narrow_text, narrow_search) = (narrow(&wide_text), narrow(&wide_search));
        let mut texts = vec![JsStr::utf16(&wide_text)];
        texts.extend(narrow_text.as_deref().map(JsStr::latin1));
        let mut searches = vec![JsStr::utf16(&wide_search)];
        searches.extend(narrow_search.as_deref().map(JsStr::latin1));
        for text in &texts {
            for search in &searches {
                assert_eq!(
                    text.index_of(*search, from),
                    expected,
                    "{wide_search:x?} in {wide_text:x?} from {from}"
                );
            }
        }
    }
    assert!(found_some > 5_000, "{found_some}");
}

/// Many places that nearly match, with the match at the start, in the middle, at the end and nowhere; and texts that
/// are longer than the one they are searched in.
#[test]
fn index_of_with_many_near_matches() {
    // Most of them start and end like every place of the text, and differ in the middle or just before the end.
    for (length, odd) in [
        (2, 1),
        (33, 16),
        (100, 50),
        (100, 98),
        (1000, 500),
        (1000, 998),
    ] {
        let mut search = vec![b'a'; length];
        search[odd] = b'b';
        for size in [0, 1, length - 1, length, length + 1, 5000] {
            for place in [
                None,
                Some(0),
                Some(1),
                Some(size / 2),
                size.checked_sub(length),
            ] {
                let mut text = vec![b'a'; size];
                if let Some(place) = place
                    && place + length <= size
                {
                    text[place..place + length].copy_from_slice(&search);
                }
                let expected = text.windows(length).position(|part| part == search);
                let wide: Vec<u16> = text.iter().copied().map(u16::from).collect();
                for text in [JsStr::latin1(&text), JsStr::utf16(&wide)] {
                    let found = text.index_of(JsStr::latin1(&search), 0);
                    assert_eq!(found, expected, "{length} ({odd}) in {size}, at {place:?}");
                }
            }
        }
    }
}

#[test]
fn slice_of_a_slice_keeps_the_owner() {
    let base = JsString::from("x".repeat(100));
    let mut sliced = base.clone();
    // Deep enough to overflow the stack if each slice kept the one before it.
    for _ in 0..1_000_000 {
        sliced = sliced.slice(0, sliced.len());
    }
    assert_eq!(sliced, base);
    // The base and the last slice hold the text, nothing else does.
    assert_eq!(base.refcount(), Some(2));
    drop(base);
    let inner = sliced.slice(10, 30).slice(5, 10);
    drop(sliced);
    assert_eq!(inner, JsString::from("xxxxx"));
}

#[test]
fn a_small_slice_of_a_long_text_is_a_copy() {
    for unit in ["a", "\u{4e2d}"] {
        // A short text is always shared.
        let short = JsString::from(unit.repeat(1024));
        let one = short.slice(3, 4);
        assert_eq!(one.kind(), JsStringKind::Slice);
        assert_eq!(short.refcount(), Some(2));

        // A longer one is shared by a slice of an eighth of it or more.
        let long = JsString::from(unit.repeat(8000));
        let shared = long.slice(1, 1001);
        assert_eq!(shared.kind(), JsStringKind::Slice);
        assert_eq!(long.refcount(), Some(2));
        let copied = long.slice(1, 1000);
        assert_ne!(copied.kind(), JsStringKind::Slice);
        assert_eq!(long.refcount(), Some(2));
        assert_eq!(copied, JsString::from(unit.repeat(999)));
        assert_eq!(long.slice(1, 1000).len(), 999);

        // The rule looks at the text that owns the characters, not at the slice
        // that is cut.
        let half = long.slice(0, 4000);
        let small = half.slice(0, 999);
        assert_ne!(small.kind(), JsStringKind::Slice);
        assert_eq!(long.refcount(), Some(3));
    }
}

#[test]
fn a_text_cut_piece_by_piece_lets_the_long_text_go() {
    let base = JsString::from("x".repeat(200_000));
    let mut rest = base.clone();
    for _ in 0..199_000 {
        rest = rest.slice(1, rest.len());
    }
    assert_eq!(rest.len(), 1000);
    assert_eq!(base.refcount(), Some(1));
}

// Topics `gc-growth` and `gc-young` of the Preckster fork of Boa: what `text_held` counts.
#[test]
fn texts_of_every_length_are_counted_until_they_are_freed() {
    let held = crate::text_held;
    let built = |len: usize| {
        let mut builder = Latin1JsStringBuilder::new();
        // More room than the text needs: the allocation shrinks when the string is made.
        builder.extend_from_slice(&vec![b'a'; len / 2]);
        builder.extend_from_slice(&vec![b'a'; len - len / 2]);
        builder.build().expect("Latin1 text")
    };
    let joined = |len: usize| {
        let half = vec![0x100_u16; len / 4];
        JsString::concat(JsStr::utf16(&half), JsStr::utf16(&half))
    };

    let makers: [&dyn Fn(usize) -> JsString; 2] = [&built, &joined];
    for len in [8, 190, 4096, 20_001, 1 << 20] {
        for make in makers {
            let before = held();
            let string = make(len);
            let made = held();
            // The text and the header in front of it.
            assert!(made - before > len - 4 && made - before < len + 100);

            // Another handle, and a slice that shares the text, keep it. The slice counts its own box.
            let slice = string.slice(1, len / 2);
            drop(string.clone());
            drop(string);
            let shared = held() - made;
            assert!(shared > 0 && shared < 200, "{shared} for a slice of {len}");
            let part = slice.slice(1, len / 4);
            drop(slice);
            assert!(held() >= made);
            drop(part);
            assert_eq!(held(), before, "{len}");
        }
    }

    // A text that is not allocated counts nothing.
    let before = held();
    let nothing = JsString::default();
    assert_eq!(held(), before);
    drop(nothing);
    assert_eq!(held(), before);
}

#[test]
fn text_of_an_allocated_string() {
    // The characters lie behind the header of the allocation. Miri checks that
    // the pointer that reads them reaches them.
    let latin1 = JsString::from("a text that is not static");
    assert_eq!(latin1.kind(), JsStringKind::Latin1Sequence);
    assert_eq!(
        latin1.as_str(),
        JsStr::latin1("a text that is not static".as_bytes())
    );
    assert_eq!(latin1.code_points().count(), 25);

    let units = ascii_to_utf16(b"\xFF text that is not static");
    let utf16 = JsString::from(&[0x100, units[0], units[1]][..]);
    assert_eq!(utf16.kind(), JsStringKind::Utf16Sequence);
    assert_eq!(utf16.as_str(), JsStr::utf16(&[0x100, 0xFF, 0x20]));
    assert_eq!(utf16.code_points().count(), 3);
}

// Topic `appended-text` of the Preckster fork of Boa: `JsString::append`.

/// Where the characters of a string lie.
fn start_of(text: &JsString) -> usize {
    match text.variant() {
        crate::JsStrVariant::Latin1(units) => units.as_ptr().addr(),
        crate::JsStrVariant::Utf16(units) => units.as_ptr().addr(),
    }
}

fn appended(text: &JsString, tail: &str) -> JsString {
    text.append(JsString::from(tail).as_str())
}

#[test]
fn append_gives_what_concat_gives() {
    let texts = [
        "",
        "a",
        "é",
        "中",
        &"b".repeat(1023),
        &"ü".repeat(1500),
        &"€".repeat(1100),
    ];
    for head in texts {
        for tail in texts {
            let (head, tail) = (JsString::from(head), JsString::from(tail));
            let mut made = head.append(tail.as_str());
            let mut wanted = JsString::concat(head.as_str(), tail.as_str());
            assert_eq!(made, wanted);
            // And on from there, in every encoding.
            for more in texts {
                let more = JsString::from(more);
                made = made.append(more.as_str());
                wanted = JsString::concat(wanted.as_str(), more.as_str());
                assert_eq!(made, wanted);
                assert_eq!(made.len(), wanted.len());
            }
        }
    }
}

#[test]
fn a_short_result_of_an_append_is_an_ordinary_string() {
    let short = appended(&JsString::from("a".repeat(1022)), "b");
    assert_eq!(short.kind(), JsStringKind::Latin1Sequence);
    let long = appended(&short, "c");
    assert_eq!(long.kind(), JsStringKind::Appended);
}

#[test]
fn appending_fills_the_room_and_changes_no_string() {
    for unit in ["a", "中"] {
        let base = appended(&JsString::from(unit.repeat(2000)), "1");
        // The second append takes room, the third writes into it.
        let second = appended(&base, "2");
        let third = appended(&second, "3");
        assert_eq!(start_of(&second), start_of(&third));

        // `second` no longer ends where the buffer is filled to: a copy.
        let other = appended(&second, "4");
        assert_ne!(start_of(&second), start_of(&other));

        // What is appended may be text of the same buffer.
        let own = third.append(third.as_str().get(0..100).expect("in range"));
        assert_eq!(start_of(&third), start_of(&own));
        assert_eq!(
            own,
            JsString::from(format!("{}123{}", unit.repeat(2000), unit.repeat(100)).as_str())
        );
        let twice = third.append(third.as_str());

        let text = unit.repeat(2000);
        for (made, end) in [
            (&base, "1"),
            (&second, "12"),
            (&third, "123"),
            (&other, "124"),
        ] {
            assert_eq!(*made, JsString::from(format!("{text}{end}").as_str()));
        }
        assert_eq!(
            twice,
            JsString::from(format!("{text}123{text}123").as_str())
        );
    }
}

#[test]
fn pieces_are_copied_a_bounded_number_of_times() {
    for piece in ["<tr><td>", "<tr>€<td"] {
        let piece = JsString::from(piece);
        let mut all = vec![JsString::default()];
        let mut moves = 0;
        for _ in 0..100_000 {
            let last = all.last().expect("not empty");
            let next = last.append(piece.as_str());
            if next.len() >= 1024 && start_of(&next) != start_of(last) {
                moves += 1;
            }
            all.push(next);
        }
        // The buffer doubles: far fewer moves than appends.
        assert!(moves < 20, "{moves}");
        for (count, text) in all.iter().enumerate().step_by(997) {
            assert_eq!(text.len(), count * 8);
            assert!(count == 0 || text.ends_with(piece.as_str()));
        }
        // All are held at once and then dropped: none holds another, so no
        // depth is walked.
        drop(all);
    }
}

#[test]
fn an_append_takes_room_in_advance_only_when_it_is_appended_to_again() {
    let len = 100_000;
    let flat = JsString::from("x".repeat(len));
    let held = crate::text_held;
    let since = |before: usize| held().wrapping_sub(before);

    let before = held();
    let base = appended(&flat, "y");
    assert!(since(before) < len + 200, "{}", since(before));

    // The first append to it: room for as much again.
    let before = held();
    let first = appended(&base, "1");
    assert!(since(before) > 2 * len, "{}", since(before));
    assert!(since(before) < 2 * len + 200, "{}", since(before));

    // Every further one to the same string is a plain copy.
    for _ in 0..3 {
        let before = held();
        let other = appended(&base, "2");
        assert!(since(before) < len + 200, "{}", since(before));
        drop(other);
    }
    drop(first);
}

#[test]
fn appended_texts_are_counted_until_they_are_freed() {
    let held = crate::text_held;
    let before = held();
    {
        let mut text = JsString::from("x".repeat(2000));
        let mut kept = Vec::new();
        for i in 0..2000 {
            text = appended(&text, if i < 1000 { "ab" } else { "中" });
            if i % 100 == 0 {
                kept.push(text.clone());
            }
        }
        assert!(held().wrapping_sub(before) >= 2 * text.len());
        drop(text);
        // What a kept string holds is counted while it is held.
        assert!(held().wrapping_sub(before) >= kept.iter().map(JsString::len).max().unwrap_or(0));
    }
    assert_eq!(held(), before);
}

#[test]
fn a_slice_of_an_appended_string_keeps_it() {
    let text = appended(&JsString::from("x".repeat(2000)), "tail");
    let slice = text.slice(1000, 2004);
    assert_eq!(slice.kind(), JsStringKind::Slice);
    assert_eq!(text.refcount(), Some(2));
    let longer = appended(&text, "more");
    drop((text, longer));
    assert_eq!(slice.slice(999, 1004), JsString::from("xtail"));
}
