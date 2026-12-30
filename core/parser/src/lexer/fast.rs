//! Reads names, punctuators, spaces and line feeds straight from the code units of an input that can show
//! them, in the way of the checker's scanner (`check.rs`). Everything else, and whatever here needs a second
//! thought, is left to the lexer, which reads it from the same place.
//!
//! This file belongs to the topic `fast-tokens` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use super::{InputElement, Lexer, Token, TokenKind, identifier::Identifier};
use crate::{check::is_part, source::ReadChar};
use boa_ast::Punctuator;
use boa_interner::Interner;

/// What comes next.
#[derive(Debug, Clone, Copy)]
enum Next {
    /// A name of this many units.
    Name(usize),
    /// A punctuator of this many units.
    Punctuator(Punctuator, usize),
    LineFeed,
    /// Not for this reader.
    Other,
}

fn part(unit: u16) -> bool {
    u8::try_from(unit).is_ok_and(is_part)
}

/// Looks at what starts at `text`, which does not start with a space.
#[inline]
fn scan(text: &[u16], module: bool) -> Next {
    use Punctuator as P;

    let at = |index: usize| {
        text.get(index)
            .map_or(0, |&unit| u8::try_from(unit).unwrap_or(0x80))
    };
    let (one, two) = (at(1), at(2));
    let (punctuator, length) = match at(0) {
        b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => {
            let length = 1 + text[1..]
                .iter()
                .position(|&unit| !part(unit))
                .unwrap_or(text.len() - 1);
            // The name can go on with an escape or a letter that is not ASCII.
            return match text.get(length) {
                Some(&unit) if unit == u16::from(b'\\') || unit >= 0x80 => Next::Other,
                _ => Next::Name(length),
            };
        }
        b'\n' => return Next::LineFeed,
        b'{' => (P::OpenBlock, 1),
        b'}' => (P::CloseBlock, 1),
        b'(' => (P::OpenParen, 1),
        b')' => (P::CloseParen, 1),
        b'[' => (P::OpenBracket, 1),
        b']' => (P::CloseBracket, 1),
        b';' => (P::Semicolon, 1),
        b',' => (P::Comma, 1),
        b':' => (P::Colon, 1),
        b'~' => (P::Neg, 1),
        b'.' => match (one, two) {
            (b'.', b'.') => (P::Spread, 3),
            // A number, or two dots, which are an error.
            (b'.' | b'0'..=b'9', _) => return Next::Other,
            _ => (P::Dot, 1),
        },
        b'?' => match (one, two) {
            (b'?', b'=') => (P::AssignCoalesce, 3),
            (b'?', _) => (P::Coalesce, 2),
            (b'.', two) if !two.is_ascii_digit() => (P::Optional, 2),
            _ => (P::Question, 1),
        },
        b'=' => match (one, two) {
            (b'=', b'=') => (P::StrictEq, 3),
            (b'=', _) => (P::Eq, 2),
            (b'>', _) => (P::Arrow, 2),
            _ => (P::Assign, 1),
        },
        b'!' => match (one, two) {
            (b'=', b'=') => (P::StrictNotEq, 3),
            (b'=', _) => (P::NotEq, 2),
            _ => (P::Not, 1),
        },
        b'+' => match one {
            b'+' => (P::Inc, 2),
            b'=' => (P::AssignAdd, 2),
            _ => (P::Add, 1),
        },
        b'-' => match one {
            b'-' => (P::Dec, 2),
            b'=' => (P::AssignSub, 2),
            _ => (P::Sub, 1),
        },
        b'*' => match (one, two) {
            (b'*', b'=') => (P::AssignPow, 3),
            (b'*', _) => (P::Exp, 2),
            (b'=', _) => (P::AssignMul, 2),
            _ => (P::Mul, 1),
        },
        b'%' if one == b'=' => (P::AssignMod, 2),
        b'%' => (P::Mod, 1),
        b'^' if one == b'=' => (P::AssignXor, 2),
        b'^' => (P::Xor, 1),
        b'&' => match (one, two) {
            (b'&', b'=') => (P::AssignBoolAnd, 3),
            (b'&', _) => (P::BoolAnd, 2),
            (b'=', _) => (P::AssignAnd, 2),
            _ => (P::And, 1),
        },
        b'|' => match (one, two) {
            (b'|', b'=') => (P::AssignBoolOr, 3),
            (b'|', _) => (P::BoolOr, 2),
            (b'=', _) => (P::AssignOr, 2),
            _ => (P::Or, 1),
        },
        // `<!--` is a comment in a script.
        b'<' if cfg!(feature = "annex-b") && !module && one == b'!' && two == b'-' => {
            return Next::Other;
        }
        b'<' => match (one, two) {
            (b'<', b'=') => (P::AssignLeftSh, 3),
            (b'<', _) => (P::LeftSh, 2),
            (b'=', _) => (P::LessThanOrEq, 2),
            _ => (P::LessThan, 1),
        },
        b'>' => match (one, two, at(3)) {
            (b'>', b'>', b'=') => (P::AssignURightSh, 4),
            (b'>', b'>', _) => (P::URightSh, 3),
            (b'>', b'=', _) => (P::AssignRightSh, 3),
            (b'>', _, _) => (P::RightSh, 2),
            (b'=', _, _) => (P::GreaterThanOrEq, 2),
            _ => (P::GreaterThan, 1),
        },
        _ => return Next::Other,
    };
    Next::Punctuator(punctuator, length)
}

impl<R: ReadChar> Lexer<R> {
    /// The next token if it is a simple one. Otherwise `None`: then at most spaces were read, and the lexer
    /// reads on.
    #[inline]
    pub(super) fn next_simple(&mut self, interner: &mut Interner) -> Option<Token> {
        // The first token can be a hashbang comment.
        if self.goal_symbol == InputElement::HashbangOrRegExp {
            return None;
        }
        let module = self.cursor.module();
        let ahead = self.cursor.ahead();
        let spaces = ahead
            .iter()
            .position(|&unit| !matches!(unit, 0x20 | 0x09 | 0x0B | 0x0C))
            .unwrap_or(ahead.len());
        let next = scan(&ahead[spaces..], module);
        self.cursor.pass(spaces);
        let start = self.cursor.pos_group();
        let kind = match next {
            Next::Name(length) => {
                let mut name = self.cursor.take_name_buffer();
                #[allow(clippy::cast_possible_truncation)]
                name.extend(
                    self.cursor.ahead()[..length]
                        .iter()
                        .map(|&unit| char::from(unit as u8)),
                );
                self.cursor.pass(length);
                let kind = Identifier::token_kind(&name, false, interner);
                self.cursor.return_name_buffer(name);
                kind
            }
            Next::Punctuator(punctuator, length) => {
                self.cursor.pass(length);
                TokenKind::Punctuator(punctuator)
            }
            Next::LineFeed => {
                self.cursor.pass_line_feed();
                TokenKind::LineTerminator
            }
            Next::Other => return None,
        };
        Some(Token::new_by_position_group(
            kind,
            start,
            self.cursor.pos_group(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::UTF16Input;
    use boa_ast::LinearPosition;

    /// Lexes `text` from an input that shows its units and from one that does not.
    fn both_read_the_same(text: &str, module: bool) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let (mut one, mut two) = (Interner::default(), Interner::default());
        let mut at_once = Lexer::new(UTF16Input::new(&units));
        let mut one_by_one = Lexer::from(text.as_bytes());
        at_once.set_module(module);
        one_by_one.set_module(module);
        for _ in 0..=units.len() {
            let fast = at_once.next_no_skip(&mut one);
            let slow = one_by_one.next_no_skip(&mut two);
            assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{text:?}");
            if !matches!(fast, Ok(Some(_))) {
                break;
            }
            // As the buffered lexer does after a line terminator, here after every token.
            let fast = at_once.skip_html_close(&mut one);
            let slow = one_by_one.skip_html_close(&mut two);
            assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{text:?}");
        }
        let start = LinearPosition::new(0);
        assert_eq!(
            at_once.take_source().get_code_points_from_pos(start),
            one_by_one.take_source().get_code_points_from_pos(start),
            "{text:?}"
        );
    }

    #[test]
    fn simple_tokens_are_the_same_for_every_input() {
        // Every row of up to four of the signs that punctuators and comments are made of.
        const SIGNS: &[u8] = b"<>=!+-*%^&|?.~/";
        let mut rows = vec![String::new()];
        let mut from = 0;
        for _ in 0..4 {
            let to = rows.len();
            for index in from..to {
                for &sign in SIGNS {
                    let row = format!("{}{}", rows[index], char::from(sign));
                    rows.push(row);
                }
            }
            from = to;
        }
        for row in &rows {
            for (before, after) in [("", ""), ("a ", "1"), ("\n", " b")] {
                both_read_the_same(&format!("{before}{row}{after}"), false);
            }
        }

        let pieces = [
            "a",
            "Z_9$",
            "_",
            "$",
            "if",
            "typeof",
            "null",
            "true",
            "false",
            "using",
            "{",
            "}",
            "(",
            ")",
            "[",
            "]",
            ";",
            ",",
            ":",
            ".",
            "...",
            "..",
            "/",
            "//c",
            "/*c*/",
            "/*\n*/",
            "'s'",
            "`t`",
            "1",
            ".5",
            "#p",
            "#",
            "@",
            "\\u0061",
            "a\\u0062",
            "a\\",
            "\u{e9}",
            "a\u{e9}",
            "a\u{a0}",
            "\u{feff}",
            "\u{2028}",
            "\u{1F600}",
            " ",
            "\t",
            "\u{b}",
            "\u{c}",
            "\n",
            "\r",
            "\r\n",
            "-->",
            "<!--",
            "?.5",
            "=>",
            ">>>=",
        ];
        for first in pieces {
            for second in pieces {
                for between in ["", " ", "\n ", "\t\r\n\t"] {
                    let text = format!("{first}{between}{second}");
                    both_read_the_same(&text, false);
                    both_read_the_same(&text, true);
                }
            }
        }
    }

    #[test]
    fn what_was_peeked_and_passed_is_forgotten() {
        // To see that `<!-<` is no comment, the lexer peeks behind its first `<`. `!` and `-` are then passed
        // while more than them is peeked, and the comment behind them has to be seen.
        both_read_the_same("<!-<!--c", false);
    }

    #[test]
    fn simple_tokens_do_not_go_through_the_other_lexers() {
        // The comparison above holds nothing if the fast reader takes nothing.
        let units: Vec<u16> = "  if a_1>>>=\n".encode_utf16().collect();
        let mut interner = Interner::default();
        let mut lexer = Lexer::new(UTF16Input::new(&units));
        for _ in 0..4 {
            assert!(lexer.next_simple(&mut interner).is_some());
        }
        assert!(lexer.next_simple(&mut interner).is_none());
    }
}
