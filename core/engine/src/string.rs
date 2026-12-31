//! This module contains the [`js_string`][crate::js_string] macro and the
//! [`js_str`][crate::js_str] macro.
//!
//! The [`js_string`][crate::js_string] macro is used when you need to create a new [`JsString`],
//! and the [`js_str`][crate::js_str] macro is used for const conversions of string literals to [`JsStr`].

#[doc(inline)]
pub use boa_string::*;

use crate::{JsError, JsResult, error::JsNativeError};

/// The longest string that a script can make: [`JsString::MAX_LEN`].
#[cfg(not(test))]
pub(crate) const fn max_len() -> usize {
    JsString::MAX_LEN
}

#[cfg(test)]
thread_local! {
    /// A test lowers this, so that it needs no strings of gigabytes.
    pub(crate) static TEST_MAX_LEN: std::cell::Cell<usize> =
        const { std::cell::Cell::new(JsString::MAX_LEN) };
}

/// The longest string that a script can make: [`JsString::MAX_LEN`], or what
/// the test on this thread has set.
#[cfg(test)]
pub(crate) fn max_len() -> usize {
    TEST_MAX_LEN.get()
}

/// The start of `text` that is not longer than [`max_len`] code units.
pub(crate) fn cut(text: &str) -> &str {
    // A string never has more code units than it has bytes.
    if text.len() <= max_len() {
        return text;
    }
    let mut units = 0;
    let end = text.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > max_len()
    });
    end.map_or(text, |(end, _)| &text[..end])
}

/// The `RangeError` for a string longer than [`JsString::MAX_LEN`].
pub(crate) fn too_long() -> JsError {
    JsNativeError::range()
        .with_message("Invalid string length")
        .into()
}

/// Throws if a string of `len` code units is longer than [`JsString::MAX_LEN`].
pub(crate) fn check_len(len: usize) -> JsResult<()> {
    if len > max_len() {
        return Err(too_long());
    }
    Ok(())
}

/// [`JsString::concat_array`] for what a script makes: it throws instead of
/// making a string that is longer than [`JsString::MAX_LEN`].
pub(crate) fn concat(strings: &[JsStr<'_>]) -> JsResult<JsString> {
    check_len(
        strings
            .iter()
            .fold(0_usize, |sum, s| sum.saturating_add(s.len())),
    )?;
    Ok(JsString::concat_array(strings))
}

/// [`concat`] of a string and what follows it, for `+`: see [`JsString::append`].
pub(crate) fn add(head: &JsString, tail: JsStr<'_>) -> JsResult<JsString> {
    check_len(head.len().saturating_add(tail.len()))?;
    Ok(head.append(tail))
}

/// A string that is put together piece by piece, never longer than
/// [`JsString::MAX_LEN`]: what would make it longer throws before memory is
/// taken for it. It stays Latin-1 as long as all code units fit.
#[derive(Debug)]
pub(crate) enum StringBuf {
    Latin1(Vec<u8>),
    Utf16(Vec<u16>),
}

impl Default for StringBuf {
    fn default() -> Self {
        Self::Latin1(Vec::new())
    }
}

impl StringBuf {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self::Latin1(Vec::with_capacity(capacity.min(max_len())))
    }

    /// A buffer for a result of `len` code units, which throws if that is too
    /// long, before any memory is taken for it.
    pub(crate) fn of_len(len: u64) -> JsResult<Self> {
        let len = usize::try_from(len).unwrap_or(usize::MAX);
        check_len(len)?;
        Ok(Self::with_capacity(len))
    }

    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Latin1(v) => v.len(),
            Self::Utf16(v) => v.len(),
        }
    }

    fn check_more(&self, more: usize) -> JsResult<()> {
        check_len(self.len().saturating_add(more))
    }

    /// Turns the buffer into UTF-16.
    fn widen(&mut self, more: usize) -> &mut Vec<u16> {
        if let Self::Latin1(v) = self {
            let mut wide = Vec::with_capacity(v.capacity().max(v.len() + more));
            wide.extend(v.iter().copied().map(u16::from));
            *self = Self::Utf16(wide);
        }
        match self {
            Self::Utf16(v) => v,
            Self::Latin1(_) => unreachable!("widened above"),
        }
    }

    pub(crate) fn push(&mut self, unit: u16) -> JsResult<()> {
        self.check_more(1)?;
        match (self, u8::try_from(unit)) {
            (Self::Latin1(v), Ok(byte)) => v.push(byte),
            (this, _) => this.widen(1).push(unit),
        }
        Ok(())
    }

    pub(crate) fn push_units(&mut self, units: &[u16]) -> JsResult<()> {
        self.check_more(units.len())?;
        match self {
            Self::Latin1(v) if units.iter().all(|&u| u <= 0xFF) => {
                v.extend(units.iter().map(|&u| u as u8));
            }
            this => this.widen(units.len()).extend_from_slice(units),
        }
        Ok(())
    }

    pub(crate) fn push_str(&mut self, string: JsStr<'_>) -> JsResult<()> {
        match string.variant() {
            JsStrVariant::Latin1(bytes) => {
                self.check_more(bytes.len())?;
                match self {
                    Self::Latin1(v) => v.extend_from_slice(bytes),
                    Self::Utf16(v) => v.extend(bytes.iter().copied().map(u16::from)),
                }
                Ok(())
            }
            JsStrVariant::Utf16(units) => self.push_units(units),
        }
    }

    /// Appends `count` code units: `string` again and again, the last one cut.
    pub(crate) fn push_repeated(&mut self, string: JsStr<'_>, count: usize) -> JsResult<()> {
        fn double<T: Copy>(v: &mut Vec<T>, start: usize, count: usize) {
            v.reserve(start + count - v.len());
            while v.len() - start < count {
                let filled = v.len() - start;
                v.extend_from_within(start..start + filled.min(count - filled));
            }
        }

        self.check_more(count)?;
        if count == 0 || string.is_empty() {
            return Ok(());
        }
        let start = self.len();
        let first = string.len().min(count);
        for unit in string.iter().take(first) {
            self.push(unit)?;
        }
        match self {
            Self::Latin1(v) => double(v, start, count),
            Self::Utf16(v) => double(v, start, count),
        }
        Ok(())
    }

    pub(crate) fn push_text(&mut self, text: &str) -> JsResult<()> {
        let mut buf = [0; 2];
        for c in text.chars() {
            self.push_units(c.encode_utf16(&mut buf))?;
        }
        Ok(())
    }

    pub(crate) fn push_char(&mut self, c: char) -> JsResult<()> {
        self.push_units(c.encode_utf16(&mut [0; 2]))
    }

    pub(crate) fn build(self) -> JsString {
        match self {
            Self::Latin1(v) => JsString::from(JsStr::latin1(&v)),
            Self::Utf16(v) => JsString::from(&v[..]),
        }
    }
}

/// Utility macro to create a [`JsString`].
///
/// # Examples
///
/// You can call the macro without arguments to create an empty `JsString`:
///
/// ```
/// use boa_engine::js_string;
///
/// let empty_str = js_string!();
/// assert!(empty_str.is_empty());
/// ```
///
///
/// You can create a `JsString` from a string literal, which completely skips the runtime
/// conversion from [`&str`] to <code>[&\[u16\]][slice]</code>:
///
/// ```
/// # use boa_engine::js_string;
/// let hw = js_string!("Hello, world!");
/// assert_eq!(&hw, "Hello, world!");
/// ```
///
/// Any `&[u16]` slice is a valid `JsString`, including unpaired surrogates:
///
/// ```
/// # use boa_engine::js_string;
/// let array = js_string!(&[0xD8AFu16, 0x00A0, 0xD8FF, 0x00F0]);
/// ```
///
/// You can also pass it any number of `&[u16]` as arguments to create a new `JsString` with
/// the concatenation of every slice:
///
/// ```
/// # use boa_engine::{js_string, js_str, JsStr};
/// const NAME: JsStr<'_> = js_str!("human! ");
/// let greeting = js_string!("Hello, ");
/// let msg = js_string!(&greeting, NAME, js_str!("Nice to meet you!"));
///
/// assert_eq!(&msg, "Hello, human! Nice to meet you!");
/// ```
#[macro_export]
#[allow(clippy::module_name_repetitions)]
macro_rules! js_string {
    () => {
        $crate::string::JsString::default()
    };
    ($s:literal) => {const {
        const LITERAL: $crate::string::StaticString = $crate::string::StaticString::new($crate::js_str!($s));
        $crate::string::JsString::from_static(&LITERAL)
    }};
    ($s:expr) => {
        $crate::string::JsString::from($s)
    };
    ( $x:expr, $y:expr ) => {
        $crate::string::JsString::concat($crate::string::JsStr::from($x), $crate::string::JsStr::from($y))
    };
    ( $( $s:expr ),+ ) => {
        $crate::string::JsString::concat_array(&[ $( $crate::string::JsStr::from($s) ),+ ])
    };
}

#[allow(clippy::redundant_clone)]
#[cfg(test)]
mod tests {
    use std::hash::{BuildHasher, BuildHasherDefault, Hash};

    use crate::{JsStr, string::StaticJsStrings};

    use super::JsString;
    use boa_macros::{js_str, utf16};
    use rustc_hash::FxHasher;

    fn hash_value<T: Hash>(value: &T) -> u64 {
        BuildHasherDefault::<FxHasher>::default().hash_one(value)
    }

    #[test]
    fn empty() {
        let s = js_string!();
        assert_eq!(&s, utf16!(""));
    }

    #[test]
    fn refcount() {
        let x = js_string!("Hello world");
        assert_eq!(x.refcount(), None);

        let x = js_string!("你好");
        assert_eq!(x.refcount(), None);

        let x = js_string!("Hello world".to_string());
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
        let x = js_string!();
        assert_eq!(x.refcount(), None);

        {
            let y = x.clone();
            assert_eq!(x.refcount(), None);
            assert_eq!(y.refcount(), None);
        };

        assert_eq!(x.refcount(), None);
    }

    #[test]
    fn as_str() {
        const HELLO: &[u16] = utf16!("Hello");
        let x = js_string!(HELLO);

        assert_eq!(&x, HELLO);
    }

    #[test]
    fn hash() {
        const HELLOWORLD: JsStr<'_> = js_str!("Hello World!");
        let x = js_string!(HELLOWORLD);

        assert_eq!(x.as_str(), HELLOWORLD);

        assert!(HELLOWORLD.is_latin1());
        assert!(x.as_str().is_latin1());

        let s_hash = hash_value(&HELLOWORLD);
        let x_hash = hash_value(&x);

        assert_eq!(s_hash, x_hash);
    }

    #[test]
    fn concat() {
        const Y: &[u16] = utf16!(", ");
        const W: &[u16] = utf16!("!");

        let x = js_string!("hello");
        let z = js_string!("world");

        let xy = js_string!(&x, &JsString::from(Y));
        assert_eq!(&xy, utf16!("hello, "));
        assert_eq!(xy.refcount(), Some(1));

        let xyz = js_string!(&xy, &z);
        assert_eq!(&xyz, utf16!("hello, world"));
        assert_eq!(xyz.refcount(), Some(1));

        let xyzw = js_string!(&xyz, &JsString::from(W));
        assert_eq!(&xyzw, utf16!("hello, world!"));
        assert_eq!(xyzw.refcount(), Some(1));
    }

    #[test]
    fn trim_start_non_ascii_to_ascii() {
        let s = "\u{2029}abc";
        let x = js_string!(s);

        let y = js_string!(x.trim_start());

        assert_eq!(&y, s.trim_start());
    }

    #[test]
    fn conversion_to_known_static_js_string() {
        const JS_STR_U8: &JsStr<'_> = &js_str!("length");
        const JS_STR_U16: &JsStr<'_> = &JsStr::utf16(utf16!("length"));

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
}

#[cfg(test)]
mod buffer_tests {
    use super::{JsString, StringBuf};

    #[test]
    fn a_result_that_is_too_long_gets_no_buffer() {
        assert!(StringBuf::of_len(JsString::MAX_LEN as u64 + 1).is_err());
        assert!(StringBuf::of_len(u64::MAX).is_err());
        assert!(StringBuf::of_len(3).is_ok());
    }

    #[test]
    fn a_wide_character_keeps_the_room_that_was_reserved() {
        let mut buffer = StringBuf::with_capacity(100);
        buffer.push(0x100).expect("far below the limit");
        let StringBuf::Utf16(units) = buffer else {
            panic!("not widened");
        };
        assert!(units.capacity() >= 100);
    }
}
