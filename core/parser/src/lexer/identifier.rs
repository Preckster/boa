//! This module implements lexing for identifiers (foo, myvar, etc.) used in ECMAScript.

use crate::lexer::{
    Cursor, Error, StringLiteral, Token, TokenKind, Tokenizer, token::ContainsEscapeSequence,
};
use crate::source::ReadChar;
use boa_ast::{Keyword, PositionGroup};
use boa_interner::Interner;
use icu_properties::props::{IdContinue, IdStart};
use icu_properties::{CodePointSetData, CodePointSetDataBorrowed};
/// Identifier lexing.
///
/// More information:
///  - [ECMAScript reference][spec]
///  - [MDN documentation][mdn]
///
/// [spec]: https://tc39.es/ecma262/#prod-Identifier
/// [mdn]: https://developer.mozilla.org/en-US/docs/Glossary/Identifier
#[derive(Debug, Clone, Copy)]
pub(crate) struct Identifier {
    init: char,
}

impl Identifier {
    /// Creates a new identifier/keyword lexer.
    pub(super) const fn new(init: char) -> Self {
        Self { init }
    }

    /// Checks if a character is `IdentifierStart` as per ECMAScript standards.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-names-and-keywords
    pub(crate) fn is_identifier_start(ch: u32) -> bool {
        const ID_START: CodePointSetDataBorrowed<'static> = CodePointSetData::new::<IdStart>();
        match u8::try_from(ch) {
            // Nearly every character of a script: no search in the table of Unicode.
            Ok(ch) if ch.is_ascii() => ch.is_ascii_alphabetic() || matches!(ch, b'$' | b'_'),
            _ => ID_START.contains32(ch),
        }
    }

    /// Checks if a character is `IdentifierPart` as per ECMAScript standards.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-names-and-keywords
    pub(crate) fn is_identifier_part(ch: u32) -> bool {
        const ID_CONTINUE: CodePointSetDataBorrowed<'static> =
            CodePointSetData::new::<IdContinue>();
        match u8::try_from(ch) {
            Ok(ch) if ch.is_ascii() => ch.is_ascii_alphanumeric() || matches!(ch, b'$' | b'_'),
            _ => {
                matches!(ch, 0x200C /* <ZWNJ> */ | 0x200D /* <ZWJ> */) || ID_CONTINUE.contains32(ch)
            }
        }
    }
}

impl<R> Tokenizer<R> for Identifier {
    fn lex(
        &mut self,
        cursor: &mut Cursor<R>,
        start_pos: PositionGroup,
        interner: &mut Interner,
    ) -> Result<Token, Error>
    where
        R: ReadChar,
    {
        let mut identifier_name = cursor.take_name_buffer();
        let contains_escaped_chars =
            Self::take_identifier_name(cursor, start_pos, self.init, &mut identifier_name)?;

        let token_kind = Self::token_kind(&identifier_name, contains_escaped_chars, interner);
        cursor.return_name_buffer(identifier_name);

        Ok(Token::new_by_position_group(
            token_kind,
            start_pos,
            cursor.pos_group(),
        ))
    }
}

impl Identifier {
    /// The token that the name `identifier_name` makes.
    #[inline]
    pub(super) fn token_kind(
        identifier_name: &str,
        contains_escaped_chars: bool,
        interner: &mut Interner,
    ) -> TokenKind {
        // `using` is a name almost everywhere. Only the parser knows where it starts a declaration.
        let keyword = identifier_name
            .parse::<Keyword>()
            .ok()
            .filter(|&keyword| keyword != Keyword::Using);
        match keyword {
            Some(keyword) => TokenKind::Keyword((keyword, contains_escaped_chars)),
            None if identifier_name == "true" => {
                TokenKind::BooleanLiteral((true, ContainsEscapeSequence(contains_escaped_chars)))
            }
            None if identifier_name == "false" => {
                TokenKind::BooleanLiteral((false, ContainsEscapeSequence(contains_escaped_chars)))
            }
            None if identifier_name == "null" => {
                TokenKind::NullLiteral(ContainsEscapeSequence(contains_escaped_chars))
            }
            None => TokenKind::IdentifierName((
                interner.get_or_intern(identifier_name),
                ContainsEscapeSequence(contains_escaped_chars),
            )),
        }
    }
}

impl Identifier {
    /// Reads the identifier that starts with `init` to its end and appends its name to `identifier_name`.
    ///
    /// Returns `true` if the name was written with an escape sequence.
    pub(super) fn take_identifier_name<R>(
        cursor: &mut Cursor<R>,
        start_pos: PositionGroup,
        init: char,
        identifier_name: &mut String,
    ) -> Result<bool, Error>
    where
        R: ReadChar,
    {
        let mut contains_escaped_chars = false;
        if init == '\\' && cursor.next_if(0x75 /* u */)? {
            let ch = StringLiteral::take_unicode_escape_sequence(cursor, start_pos.position())?;

            if Self::is_identifier_start(ch) {
                contains_escaped_chars = true;
                identifier_name.push(
                    char::try_from(ch)
                        .expect("all identifier starts must be convertible to strings"),
                );
            } else {
                return Err(Error::syntax("invalid identifier start", start_pos));
            }
        } else {
            // The caller guarantees that `init` is a valid identifier start
            identifier_name.push(init);
        }

        loop {
            // Nearly every name is ASCII to its end.
            let run = cursor.take_run(|unit| {
                u8::try_from(unit)
                    .is_ok_and(|unit| unit.is_ascii_alphanumeric() || matches!(unit, b'$' | b'_'))
            });
            #[allow(clippy::cast_possible_truncation)]
            identifier_name.extend(run.iter().map(|&unit| char::from(unit as u8)));

            let ch = match cursor.peek_char()? {
                Some(0x005C /* \ */) if cursor.peek_n(2)?[1] == Some(0x75) /* u */ => {
                    let pos = cursor.pos();
                    let _next = cursor.next_char();
                    let _next = cursor.next_char();
                    let ch = StringLiteral::take_unicode_escape_sequence(cursor, pos)?;

                    if Self::is_identifier_part(ch) {
                        contains_escaped_chars = true;
                        ch
                    } else {
                        return Err(Error::Syntax("invalid identifier part".into(), pos));
                    }
                }
                Some(ch) if Self::is_identifier_part(ch) => {
                    cursor.next_char()?;
                    ch
                },
                _ => break,
            };

            identifier_name.push(char::try_from(ch).expect("checked character value"));
        }

        Ok(contains_escaped_chars)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_strings_are_the_same_for_every_input() {
        use crate::{lexer::Lexer, source::UTF16Input};

        // `UTF16Input` gives runs of characters at once, `UTF8Input` gives one after the other.
        for name in [
            "a",
            "aZ09_$",
            "$",
            "_",
            "a\u{e9}b",
            "\u{e9}ab",
            "a\\u0062c",
            "a\\u{62}c",
            "\\u0061bc",
            "a\u{1D49C}b",
            "ab\u{200D}c",
            "'abc'",
            "\"it's\"",
            "'a\\'b'",
            "'a\\nb'",
            // The end of `\0` is found by a look at the character after it.
            "'\\0abc'",
            "'\\07abc'",
            "'a\u{2028}b'",
            "'\u{1F600}x'",
            "'a\nb'",
            "'a\r\nb'",
            "'\\\r\nb'",
            "'a",
        ] {
            for after in [
                "",
                " b",
                "+b",
                "\n",
                "\\",
                "\u{2028}b",
                "@",
                "\u{7f}",
                "\u{1F600}",
            ] {
                let text = format!("  {name}{after}");
                let units: Vec<u16> = text.encode_utf16().collect();
                let read = |token: Result<Option<Token>, Error>| format!("{token:?}");
                let (mut one, mut two) = (Interner::default(), Interner::default());
                let mut bytes = Lexer::from(text.as_bytes());
                let mut at_once = Lexer::new(UTF16Input::new(&units));
                for _ in 0..3 {
                    assert_eq!(
                        read(at_once.next(&mut one)),
                        read(bytes.next(&mut two)),
                        "{text:?}"
                    );
                }
                assert_eq!(
                    at_once
                        .take_source()
                        .get_code_points_from_pos(boa_ast::LinearPosition::new(0)),
                    bytes
                        .take_source()
                        .get_code_points_from_pos(boa_ast::LinearPosition::new(0)),
                    "{text:?}"
                );
            }
        }
    }

    #[test]
    fn the_ascii_answers_are_those_of_unicode() {
        let start = CodePointSetData::new::<IdStart>();
        let part = CodePointSetData::new::<IdContinue>();
        // Past ASCII too, to the end of what fits in a byte and one more.
        for ch in 0..=0x100 {
            let sign = ch == u32::from('$') || ch == u32::from('_');
            assert_eq!(
                Identifier::is_identifier_start(ch),
                sign || start.contains32(ch),
                "{ch:#x}"
            );
            assert_eq!(
                Identifier::is_identifier_part(ch),
                sign || part.contains32(ch),
                "{ch:#x}"
            );
        }
        for ch in [0x200C, 0x200D] {
            assert!(!Identifier::is_identifier_start(ch));
            assert!(Identifier::is_identifier_part(ch));
        }
    }
}
