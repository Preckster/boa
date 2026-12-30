//! Boa parser input source types.

use std::{
    fs::File,
    io::{self, BufReader, Read},
    path::Path,
};

pub use utf8::UTF8Input;
pub use utf16::UTF16Input;
pub(crate) use utf16::{is_high_surrogate, is_low_surrogate};

mod utf16;
mod utf8;

/// A source of ECMAScript code.
///
/// [`Source`]s can be created from plain [`str`]s, file [`Path`]s or more generally, any [`Read`]
/// instance.
#[derive(Debug)]
pub struct Source<'path, R> {
    pub(crate) reader: R,
    pub(crate) path: Option<&'path Path>,
}

impl<'bytes> Source<'static, UTF8Input<&'bytes [u8]>> {
    /// Creates a new `Source` from any type equivalent to a slice of bytes e.g. [`&str`][str],
    /// <code>[Vec]<[u8]></code>, <code>[Box]<[\[u8\]][slice]></code> or a plain slice
    /// <code>[&\[u8\]][slice]</code>.
    ///
    /// # Examples
    ///
    /// ```
    /// # use boa_parser::Source;
    /// let code = r#"var array = [5, 4, 3, 2, 1];"#;
    /// let source = Source::from_bytes(code);
    /// ```
    ///
    /// [slice]: std::slice
    pub fn from_bytes<T: AsRef<[u8]> + ?Sized>(source: &'bytes T) -> Self {
        Self {
            reader: UTF8Input::new(source.as_ref()),
            path: None,
        }
    }
}

impl<'input> Source<'static, UTF16Input<'input>> {
    /// Creates a new `Source` from a UTF-16 encoded slice e.g. <code>[&\[u16\]][slice]</code>.
    ///
    /// # Examples
    ///
    /// ```
    /// # use boa_parser::Source;
    /// let utf16: Vec<u16> =
    ///     "var array = [5, 4, 3, 2, 1];".encode_utf16().collect();
    /// let source = Source::from_utf16(&utf16);
    /// ```
    ///
    /// [slice]: std::slice
    #[must_use]
    pub fn from_utf16(input: &'input [u16]) -> Self {
        Self {
            reader: UTF16Input::new(input),
            path: None,
        }
    }
}

impl<'path> Source<'path, UTF8Input<BufReader<File>>> {
    /// Creates a new `Source` from a `Path` to a file.
    ///
    /// # Errors
    ///
    /// See [`File::open`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use boa_parser::Source;
    /// # use std::{fs::File, path::Path};
    /// # fn main() -> std::io::Result<()> {
    /// let path = Path::new("script.js");
    /// let source = Source::from_filepath(path)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn from_filepath(source: &'path Path) -> io::Result<Self> {
        let reader = File::open(source)?;
        Ok(Self {
            reader: UTF8Input::new(BufReader::new(reader)),
            path: Some(source),
        })
    }
}

impl<'path, R: Read> Source<'path, UTF8Input<R>> {
    /// Creates a new `Source` from a [`Read`] instance and an optional [`Path`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use boa_parser::Source;
    /// # use std::{fs::File, io::Read, path::Path};
    /// # fn main() -> std::io::Result<()> {
    /// let strictler = r#""use strict""#;
    ///
    /// let path = Path::new("no_strict.js");
    /// let file = File::open(path)?;
    /// let strict = strictler.as_bytes().chain(file);
    ///
    /// let source = Source::from_reader(strict, Some(path));
    /// #    Ok(())
    /// # }
    /// ```
    pub fn from_reader(reader: R, path: Option<&'path Path>) -> Self {
        Self {
            reader: UTF8Input::new(reader),
            path,
        }
    }
}

impl<'path, R> Source<'path, R> {
    /// Sets the path of this [`Source`].
    pub fn with_path(self, new_path: &Path) -> Source<'_, R> {
        Source {
            reader: self.reader,
            path: Some(new_path),
        }
    }

    /// Reads all of it, as UTF-16 code units.
    ///
    /// # Errors
    ///
    /// Any error of the reader.
    pub fn into_code_units(mut self) -> io::Result<Vec<u16>>
    where
        R: ReadChar,
    {
        let mut units = Vec::new();
        self.reader.read_rest(&mut units)?;
        Ok(units)
    }

    /// Returns the path (if any) of this source file.
    pub fn path(&self) -> Option<&'path Path> {
        self.path
    }
}

/// This trait is used to abstract over the different types of input readers.
pub trait ReadChar {
    /// Retrieves the next unicode code point. Returns `None` if the end of the input is reached.
    ///
    /// # Errors
    ///
    /// Returns an error if the next input in the input is not a valid unicode code point.
    fn next_char(&mut self) -> io::Result<Option<u32>>;

    /// How many UTF-16 code units are left, if this input knows. Only for the size of the memory that is taken
    /// for them.
    fn units_left(&self) -> Option<usize> {
        None
    }

    /// Takes the next `count` UTF-16 code units at once, or fewer. `None` if this input cannot: then
    /// nothing is taken, and [`Self::next_char`] has to read them.
    ///
    /// What is taken does not end between the halves of a surrogate pair, nor after a `\r`, which may be
    /// one line terminator together with what follows.
    fn take_units(&mut self, _count: usize) -> Option<&[u16]> {
        None
    }

    /// Takes the UTF-16 code units that come next, up to the first for which `wanted` is false. Takes
    /// nothing if this input cannot: then [`Self::next_char`] has to read them.
    ///
    /// `wanted` has to be false for the halves of surrogate pairs and for line terminators.
    fn take_run(&mut self, _wanted: impl Fn(u16) -> bool) -> &[u16]
    where
        Self: Sized,
    {
        &[]
    }

    /// The UTF-16 code units from `behind` units before the next one to the end, without taking them. Empty
    /// if this input cannot show them.
    fn units_ahead(&self, _behind: usize) -> &[u16] {
        &[]
    }

    /// Takes `count` code units that [`Self::units_ahead`] showed.
    fn advance(&mut self, _count: usize) {}

    /// Appends all that is left, as UTF-16 code units.
    ///
    /// # Errors
    ///
    /// Any error of the reader.
    fn read_rest(&mut self, units: &mut Vec<u16>) -> io::Result<()> {
        while let Some(point) = self.next_char()? {
            if let Ok(unit) = u16::try_from(point) {
                units.push(unit);
            } else if let Some(character) = char::from_u32(point) {
                units.extend_from_slice(character.encode_utf16(&mut [0; 2]));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn from_bytes() {
        let mut source = Source::from_bytes("'Hello' + 'World';");

        assert!(source.path.is_none());

        let mut content = String::new();
        while let Some(c) = source.reader.next_char().unwrap() {
            content.push(char::from_u32(c).unwrap());
        }

        assert_eq!(content, "'Hello' + 'World';");
    }

    #[test]
    fn from_filepath() {
        let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR"));
        let filepath = manifest_path.join("src/parser/tests/test.js");
        let mut source = Source::from_filepath(&filepath).unwrap();

        assert_eq!(source.path, Some(&*filepath));

        let mut content = String::new();
        while let Some(c) = source.reader.next_char().unwrap() {
            content.push(char::from_u32(c).unwrap());
        }

        assert_eq!(content, "\"Hello\" + \"World\";\n");
    }

    #[test]
    fn from_reader() {
        // Without path
        let mut source = Source::from_reader(Cursor::new("'Hello' + 'World';"), None);

        assert!(source.path.is_none());

        let mut content = String::new();
        while let Some(c) = source.reader.next_char().unwrap() {
            content.push(char::from_u32(c).unwrap());
        }

        assert_eq!(content, "'Hello' + 'World';");

        // With path
        let mut source =
            Source::from_reader(Cursor::new("'Hello' + 'World';"), Some("test.js".as_ref()));

        assert_eq!(source.path, Some("test.js".as_ref()));

        let mut content = String::new();
        while let Some(c) = source.reader.next_char().unwrap() {
            content.push(char::from_u32(c).unwrap());
        }

        assert_eq!(content, "'Hello' + 'World';");
    }

    /// Gives one byte in three reads, with an interruption before each.
    struct Slow<'a>(&'a [u8], bool);

    impl Read for Slow<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let count = buffer.len().min(1);
            self.0.read(&mut buffer[..count])
        }
    }

    fn step_by_step<R: ReadChar>(mut reader: R) -> Vec<u16> {
        let mut units = Vec::new();
        while let Some(point) = reader.next_char().unwrap() {
            if let Ok(unit) = u16::try_from(point) {
                units.push(unit);
            } else if let Some(character) = char::from_u32(point) {
                units.extend_from_slice(character.encode_utf16(&mut [0; 2]));
            }
        }
        units
    }

    #[test]
    fn code_units_at_once_are_those_of_single_steps() {
        let mut texts = vec![Vec::new(), b"\xEF\xBB\xBFvar a".to_vec()];
        // Characters of every width at every place around the ends of the blocks.
        for before in 0..=130 {
            for middle in ["", "\u{e9}", "\u{2028}", "\u{1F600}", "\u{1F600}\u{e9}"] {
                for after in [0, 1, 70] {
                    texts.push(
                        format!("{}{middle}{}", "a".repeat(before), "b".repeat(after)).into(),
                    );
                }
            }
        }
        for text in &texts {
            let expected: Vec<u16> = str::from_utf8(text).unwrap().encode_utf16().collect();
            assert_eq!(
                Source::from_bytes(text).into_code_units().unwrap(),
                expected
            );
            assert_eq!(step_by_step(UTF8Input::new(&text[..])), expected);
            let slow = Source::from_reader(Slow(text, false), None);
            assert_eq!(slow.into_code_units().unwrap(), expected);
            assert_eq!(step_by_step(UTF8Input::new(Slow(text, false))), expected);
            let units = Source::from_utf16(&expected);
            assert_eq!(units.into_code_units().unwrap(), expected);
        }
    }

    #[test]
    fn code_units_of_bytes_that_are_not_utf8() {
        for wrong in [
            &b"\x80"[..],
            b"\xC3",
            b"\xE2\x80",
            b"\xF0\x9F\x98",
            b"\xFF\xFF\xFF\xFF",
            b"\xED\xA0\x80",
            b"\xF7\xBF\xBF\xBF",
        ] {
            let text = [&[b'a'; 70][..], wrong, b"bc"].concat();
            assert_eq!(
                Source::from_bytes(&text).into_code_units().unwrap(),
                step_by_step(UTF8Input::new(&text[..])),
                "{wrong:x?}"
            );
        }
    }

    #[test]
    fn code_units_after_a_character_was_read() {
        let units: Vec<u16> = "\u{1F600}ab".encode_utf16().collect();
        let mut input = UTF16Input::new(&units);
        assert_eq!(input.next_char().unwrap(), Some(0x1F600));
        assert_eq!(input.units_left(), Some(2));
        assert_eq!(input.take_units(1), Some(&units[2..3]));
        let mut rest = Vec::new();
        input.read_rest(&mut rest).unwrap();
        assert_eq!(rest, units[3..]);
        assert_eq!(input.next_char().unwrap(), None);
        assert_eq!(input.take_units(1), Some(&[][..]));
    }
}
