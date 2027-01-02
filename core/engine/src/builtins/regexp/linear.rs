//! A second matcher for simple patterns with nested repetitions, such as `(?:a+)+b`.
//!
//! `regress` backtracks: on a text that such a pattern does not match, its time doubles with each
//! character or two, and the script hangs. `regex-automata` takes time that grows with the length
//! of the text only. It has no back references, no look-around and other rules for some captures,
//! so only patterns for which both find the same are translated for it.
//!
//! The translation is that of j8 (`crates/j8builtins/src/dfa.rs` at `50de2d9509`), changed for
//! Boa: texts with any Latin-1 character, and only patterns that can hang.
//!
//! Its notice:
//!
//! ```text
//! BSD 3-Clause License
//!
//! Copyright (c) 2026, Jabberwocky238
//!
//! Redistribution and use in source and binary forms, with or without
//! modification, are permitted provided that the following conditions are met:
//!
//! 1. Redistributions of source code must retain the above copyright notice, this
//!    list of conditions and the following disclaimer.
//!
//! 2. Redistributions in binary form must reproduce the above copyright notice,
//!    this list of conditions and the following disclaimer in the documentation
//!    and/or other materials provided with the distribution.
//!
//! 3. Neither the name of the copyright holder nor the names of its
//!    contributors may be used to endorse or promote products derived from
//!    this software without specific prior written permission.
//!
//! THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
//! AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//! IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
//! DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
//! FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
//! DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
//! SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
//! CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
//! OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
//! OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//! ```

use std::fmt::Write;

use boa_parser::lexer::regex::RegExpFlags;
use regex_automata::{
    Anchored, Input,
    meta::{Config, Regex},
    util::syntax,
};

/// A longer text is left to `regress`, whose search can be stopped.
const INPUT_MAX: usize = 1 << 20;
/// A search here cannot be stopped, and its time can grow with the units to search times the size
/// of the automaton in bytes. A larger product is left to `regress`. With this one the slowest
/// pattern that was measured takes about half a second.
const WORK_MAX: u64 = 3 << 30;
/// Each capturing group adds to the time of a unit: this many count the automaton once more.
const GROUPS_PER_SIZE: usize = 32;
/// A larger automaton is not built, and no larger cache is kept for one.
const SIZE_MAX: usize = 1 << 18;
/// A larger count in `{n,m}` is not translated.
const REPEAT_MAX: u32 = 1000;

const DIGIT: &str = "0-9";
const WORD: &str = "0-9A-Za-z_";
/// What `\s` matches among the characters of Latin-1.
const SPACE: &str = "\\t\\n\\x0B\\x0C\\r \\xA0";

/// A pattern as `regex-automata` takes it.
#[derive(Debug)]
pub(super) struct Linear {
    regex: Regex,
    groups: usize,
    /// The bytes that the automaton takes, counted once more for each [`GROUPS_PER_SIZE`] groups.
    cost: usize,
}

impl Linear {
    /// The matcher for `pattern`, if it is one that can hang and that is matched the same way.
    pub(super) fn new(pattern: &str, flags: RegExpFlags) -> Option<Self> {
        if flags.contains(RegExpFlags::UNICODE_SETS) || !pattern.is_ascii() {
            return None;
        }
        let translated = Translation::new(pattern, flags)?;
        if !translated.nested {
            return None;
        }
        Self::build(&translated, flags)
    }

    fn build(translated: &Translation<'_>, flags: RegExpFlags) -> Option<Self> {
        let regex = Regex::builder()
            .configure(
                Config::new()
                    .utf8_empty(false)
                    .nfa_size_limit(Some(SIZE_MAX))
                    .onepass_size_limit(Some(SIZE_MAX))
                    .hybrid_cache_capacity(SIZE_MAX),
            )
            .syntax(
                syntax::Config::new()
                    .unicode(false)
                    .utf8(false)
                    .case_insensitive(flags.contains(RegExpFlags::IGNORE_CASE)),
            )
            .build(&translated.out)
            .ok()?;
        let cost = regex.memory_usage() * (1 + translated.groups / GROUPS_PER_SIZE);
        Some(Self {
            regex,
            groups: translated.groups,
            cost,
        })
    }

    /// If a search from `start` in a text of `len` units is short enough for this matcher.
    pub(super) fn takes(&self, len: usize, start: usize) -> bool {
        len <= INPUT_MAX && len.saturating_sub(start) as u64 * self.cost as u64 <= WORK_MAX
    }

    /// The first match from `start` in the Latin-1 `text`, or only one at `start` with `sticky`.
    /// `None` if the text is left to `regress`.
    #[allow(clippy::option_option)] // No answer, and the answer "no match".
    pub(super) fn find(
        &self,
        text: &[u8],
        start: usize,
        sticky: bool,
    ) -> Option<Option<regress::Match>> {
        if !self.takes(text.len(), start) {
            return None;
        }
        let anchored = if sticky { Anchored::Yes } else { Anchored::No };
        let input = Input::new(text).span(start..text.len()).anchored(anchored);
        let mut found = self.regex.create_captures();
        self.regex.search_captures(&input, &mut found);
        Some(found.get_match().map(|whole| {
            let captures = (1..=self.groups)
                .map(|i| found.get_group(i).map(|span| span.range()))
                .collect();
            regress::Match::unnamed(whole.range(), captures)
        }))
    }
}

/// What is known of a group that is not closed yet.
#[allow(clippy::struct_excessive_bools)]
struct Group {
    capturing: bool,
    /// It has a capturing group inside.
    captures: bool,
    /// It can be matched in more than one way: it has a `|` or a repetition of no fixed count.
    varies: bool,
    /// An alternative before the current one can match the empty string.
    empty_alternative: bool,
    /// All items of the current alternative before the last one can match the empty string.
    empty_before: bool,
    /// The last item can.
    empty_last: bool,
}

impl Group {
    fn new(capturing: bool) -> Self {
        Self {
            capturing,
            captures: false,
            varies: false,
            empty_alternative: false,
            empty_before: true,
            empty_last: true,
        }
    }

    fn item(&mut self, empty: bool) {
        self.empty_before &= self.empty_last;
        self.empty_last = empty;
    }

    fn alternative(&mut self) {
        self.empty_alternative |= self.empty_before && self.empty_last;
        self.empty_before = true;
        self.empty_last = true;
        self.varies = true;
    }

    fn can_be_empty(&self) -> bool {
        self.empty_alternative || (self.empty_before && self.empty_last)
    }
}

/// A class member: one character, or a set such as `\d`, which is written at once.
enum Member {
    One(u8),
    Set,
}

#[allow(clippy::struct_excessive_bools)] // Facts that do not depend on each other.
struct Translation<'p> {
    pattern: &'p [u8],
    at: usize,
    out: String,
    /// The pattern itself, and the groups that are open.
    open: Vec<Group>,
    groups: usize,
    /// The last item can be repeated.
    atom: bool,
    /// The last item is a group that varies.
    varied_group: bool,
    /// A group that varies is repeated: what can make `regress` hang.
    nested: bool,
    multiline: bool,
    dot_all: bool,
}

impl<'p> Translation<'p> {
    fn new(pattern: &'p str, flags: RegExpFlags) -> Option<Self> {
        let mut translation = Self {
            pattern: pattern.as_bytes(),
            at: 0,
            out: String::with_capacity(pattern.len() * 2),
            open: vec![Group::new(false)],
            groups: 0,
            atom: false,
            varied_group: false,
            nested: false,
            multiline: flags.contains(RegExpFlags::MULTILINE),
            dot_all: flags.contains(RegExpFlags::DOT_ALL),
        };
        translation.pattern()?;
        Some(translation)
    }

    fn peek(&self) -> Option<u8> {
        self.pattern.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    fn eat(&mut self, c: u8) -> bool {
        let hit = self.peek() == Some(c);
        if hit {
            self.at += 1;
        }
        hit
    }

    fn top(&mut self) -> Option<&mut Group> {
        self.open.last_mut()
    }

    fn literal(&mut self, c: u8) {
        // Writing to a `String` does not fail.
        let _ = write!(self.out, "\\x{{{c:02X}}}");
    }

    /// An item that matches one character.
    fn atom(&mut self) -> Option<()> {
        self.top()?.item(false);
        self.atom = true;
        self.varied_group = false;
        Some(())
    }

    /// An item that matches no character and cannot be repeated.
    fn assertion(&mut self) -> Option<()> {
        self.top()?.item(true);
        self.atom = false;
        Some(())
    }

    /// `None` for a pattern that is not translated.
    fn pattern(&mut self) -> Option<()> {
        while let Some(c) = self.next() {
            match c {
                b'(' => self.group()?,
                b')' => self.close()?,
                b'|' => {
                    self.out.push('|');
                    self.top()?.alternative();
                    self.atom = false;
                }
                b'*' | b'+' | b'?' => {
                    let most = if c == b'?' { Some(1) } else { None };
                    self.out.push(char::from(c));
                    self.repetition(u32::from(c == b'+'), most)?;
                }
                b'{' => self.braces()?,
                b'^' | b'$' if self.multiline => return None,
                b'^' | b'$' => {
                    self.out.push(char::from(c));
                    self.assertion()?;
                }
                b'.' => {
                    self.out
                        .push_str(if self.dot_all { "(?s:.)" } else { "[^\\n\\r]" });
                    self.atom()?;
                }
                b'[' => self.class()?,
                b'\\' => self.escape()?,
                _ => {
                    self.literal(c);
                    self.atom()?;
                }
            }
        }
        (self.open.len() == 1).then_some(())
    }

    fn group(&mut self) -> Option<()> {
        // Of the groups that start with `(?`, only `(?:`.
        let capturing = if self.eat(b'?') {
            if !self.eat(b':') {
                return None;
            }
            self.out.push_str("(?:");
            false
        } else {
            self.out.push('(');
            self.groups += 1;
            for group in &mut self.open {
                group.captures = true;
            }
            true
        };
        self.open.push(Group::new(capturing));
        self.atom = false;
        Some(())
    }

    fn close(&mut self) -> Option<()> {
        if self.open.len() < 2 {
            return None;
        }
        let group = self.open.pop()?;
        self.out.push(')');
        let repeated = match self.peek() {
            Some(b'*' | b'+' | b'?') => true,
            Some(b'{') => self
                .pattern
                .get(self.at + 1)
                .is_some_and(u8::is_ascii_digit),
            _ => false,
        };
        // A repeated group forgets its captures at each turn, and leaves out a turn that matched
        // the empty string. `regex-automata` does neither.
        if repeated && (group.capturing || group.captures || group.can_be_empty()) {
            return None;
        }
        let outer = self.top()?;
        outer.item(group.can_be_empty());
        outer.varies |= group.varies;
        self.atom = true;
        self.varied_group = group.varies;
        Some(())
    }

    /// The item before is repeated `least` to `most` times.
    fn repetition(&mut self, least: u32, most: Option<u32>) -> Option<()> {
        if !self.atom {
            return None;
        }
        self.atom = false;
        self.nested |= self.varied_group && most.is_none_or(|most| most > 1);
        let group = self.top()?;
        group.varies |= most != Some(least);
        if least == 0 {
            group.empty_last = true;
        }
        if self.eat(b'?') {
            self.out.push('?');
        }
        Some(())
    }

    fn number(&mut self) -> Option<u32> {
        let from = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        std::str::from_utf8(self.pattern.get(from..self.at)?)
            .ok()?
            .parse()
            .ok()
            .filter(|&n| n <= REPEAT_MAX)
    }

    /// `{n}`, `{n,}` or `{n,m}`. A `{` that starts none of them is not translated.
    fn braces(&mut self) -> Option<()> {
        let least = self.number()?;
        let most = if !self.eat(b',') {
            Some(least)
        } else if self.peek() == Some(b'}') {
            None
        } else {
            Some(self.number()?)
        };
        if !self.eat(b'}') || most.is_some_and(|most| most < least) {
            return None;
        }
        // Writing to a `String` does not fail.
        let _ = match most {
            Some(most) if most == least => write!(self.out, "{{{least}}}"),
            Some(most) => write!(self.out, "{{{least},{most}}}"),
            None => write!(self.out, "{{{least},}}"),
        };
        self.repetition(least, most)
    }

    /// The character of the escape that starts with `c`.
    fn character(&mut self, c: u8) -> Option<u8> {
        match c {
            b't' => Some(b'\t'),
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b'v' => Some(0x0B),
            b'f' => Some(0x0C),
            b'0' if !self.peek().is_some_and(|d| d.is_ascii_digit()) => Some(0),
            b'x' => self.hex(2),
            b'u' => self.hex(4),
            c if c.is_ascii_punctuation() => Some(c),
            _ => None,
        }
    }

    /// `n` hexadecimal digits of an ASCII character.
    fn hex(&mut self, n: usize) -> Option<u8> {
        let digits = self.pattern.get(self.at..self.at + n)?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let value = u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
        self.at += n;
        u8::try_from(value).ok().filter(u8::is_ascii)
    }

    fn escape(&mut self) -> Option<()> {
        let c = self.next()?;
        let (set, negated) = match c {
            b'd' => (DIGIT, false),
            b'D' => (DIGIT, true),
            b'w' => (WORD, false),
            b'W' => (WORD, true),
            b's' => (SPACE, false),
            b'S' => (SPACE, true),
            b'b' | b'B' => {
                self.out.push('\\');
                self.out.push(char::from(c));
                return self.assertion();
            }
            _ => {
                let c = self.character(c)?;
                self.literal(c);
                return self.atom();
            }
        };
        // Writing to a `String` does not fail.
        let _ = write!(self.out, "[{}{set}]", if negated { "^" } else { "" });
        self.atom()
    }

    fn member(&mut self) -> Option<Member> {
        match self.next()? {
            b'\\' => match self.next()? {
                c @ (b'd' | b'w' | b's') => {
                    self.out.push_str(match c {
                        b'd' => DIGIT,
                        b'w' => WORD,
                        _ => SPACE,
                    });
                    Some(Member::Set)
                }
                b'b' => Some(Member::One(0x08)),
                c => self.character(c).map(Member::One),
            },
            c => Some(Member::One(c)),
        }
    }

    fn class(&mut self) -> Option<()> {
        self.out.push('[');
        if self.eat(b'^') {
            self.out.push('^');
        }
        // `[]` and `[^]`.
        if self.peek() == Some(b']') {
            return None;
        }
        while !self.eat(b']') {
            let Member::One(low) = self.member()? else {
                if self.peek() == Some(b'-') && self.pattern.get(self.at + 1) != Some(&b']') {
                    return None;
                }
                continue;
            };
            self.literal(low);
            if self.peek() == Some(b'-')
                && self.pattern.get(self.at + 1).is_some_and(|&c| c != b']')
            {
                self.at += 1;
                self.out.push('-');
                let Member::One(high) = self.member()? else {
                    return None;
                };
                if high < low {
                    return None;
                }
                self.literal(high);
            }
        }
        self.out.push(']');
        self.atom()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(text: &str) -> RegExpFlags {
        let mut flags = RegExpFlags::empty();
        flags.set(RegExpFlags::IGNORE_CASE, text.contains('i'));
        flags.set(RegExpFlags::MULTILINE, text.contains('m'));
        flags.set(RegExpFlags::DOT_ALL, text.contains('s'));
        flags.set(RegExpFlags::UNICODE, text.contains('u'));
        flags
    }

    #[test]
    fn only_patterns_that_can_hang_are_taken() {
        for pattern in [
            "(?:a+)+b",
            "^(?:a+)+$",
            "(?:a|a)*b",
            "(?:a|aa)+$",
            r"^(?:\w+\s?)+$",
            r"^(?:[a-z0-9]+[-.]?)+@x$",
            "(?:(?:a+)b)*",
            "(?:(?:a+b))+",
            "(?:a?b){2,30}",
            "((?:a+)+)b",
        ] {
            assert!(
                Linear::new(pattern, RegExpFlags::empty()).is_some(),
                "{pattern}"
            );
        }
        for pattern in [
            // Nothing is nested.
            "abc",
            "a+b*",
            "(?:ab)+",
            "(?:a{3})+",
            "(a|b)c",
            "(?:a+)?",
            // Not matched the same way.
            "(a+)+b",
            "(?:(a)+)+",
            "(?:a*)*b",
            "(?:a+|)+",
            r"(?:a+)+\1",
            "(?=a)(?:a+)+",
            "(?<n>a)(?:a+)+",
            r"\p{L}(?:a+)+",
            "(?:a+)+[]",
            r"(?:a+)+\u{61}",
        ] {
            assert!(
                Linear::new(pattern, RegExpFlags::empty()).is_none(),
                "{pattern}"
            );
        }
        assert!(Linear::new("^(?:a+)+$", flags("m")).is_none());
    }

    #[test]
    fn many_groups_shorten_the_texts_that_are_taken() {
        let few = Linear::new(r"(?:\w+\s?)+!", flags("")).expect("taken");
        let pattern = format!(r"(?:\w+\s?)+{}!", "()".repeat(100));
        let many = Linear::new(&pattern, flags("")).expect("taken");
        assert!(few.takes(INPUT_MAX, 0));
        assert!(many.takes(50_000, 0));
        assert!(!many.takes(200_000, 0));
        // Only what is still to search counts.
        assert!(many.takes(200_000, 150_000));
    }

    /// A small generator of pseudo-random numbers (xorshift).
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }

        fn pick<'a>(&mut self, all: &[&'a str]) -> &'a str {
            all[self.below(all.len())]
        }

        fn pattern(&mut self, depth: usize, out: &mut String) {
            for alternative in 0..=self.below(6).saturating_sub(4) {
                if alternative > 0 {
                    out.push('|');
                }
                for _ in 0..self.below(4) {
                    if depth < 3 && self.below(4) == 0 {
                        out.push_str(self.pick(&["(?:", "("]));
                        self.pattern(depth + 1, out);
                        out.push(')');
                    } else {
                        out.push_str(self.pick(&[
                            "a", "b", "c", "A", "k", "s", "-", " ", "0", "_", ".", "^", "$", r"\d",
                            r"\D", r"\w", r"\W", r"\s", r"\S", r"\b", r"\B", r"\n", r"\.", r"\x41",
                            "[ab]", "[^ab]", r"[a-c\d]", r"[^\s\w]", "[Z-a]", "[-a]", r"[\b-b]",
                            "]", "}", "{",
                        ]));
                    }
                    if self.below(3) == 0 {
                        out.push_str(self.pick(&["*", "+", "?", "{2}", "{1,3}", "{0,}", "{0}"]));
                        if self.below(3) == 0 {
                            out.push('?');
                        }
                    }
                }
            }
        }
    }

    /// Every pattern that is translated, also one that cannot hang, against `regress`.
    #[test]
    fn random_patterns_match_as_with_regress() {
        let rounds: usize = std::env::var("BOA_LINEAR_ROUNDS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(20_000);
        let alphabet = *b"aabbccAKkSs-. 0_!]{}\n\r\t\x08\xA0\x85\xB5\xDF\xE9\xFF";
        let mut random = Random(0x2654_2654_2654_2654);
        let mut compared = 0;
        for _ in 0..rounds {
            let mut pattern = String::new();
            random.pattern(0, &mut pattern);
            let flag_text = random.pick(&["", "i", "s", "u", "iu", "m", "is"]);
            let Ok(regress) = regress::Regex::with_flags(&pattern, flag_text) else {
                continue;
            };
            let flags = flags(flag_text);
            let Some(mut translated) = Translation::new(&pattern, flags) else {
                continue;
            };
            // Translate it also if nothing is nested.
            translated.nested = true;
            let Some(linear) = Linear::build(&translated, flags) else {
                continue;
            };
            for _ in 0..8 {
                let text: Vec<u8> = (0..random.below(9))
                    .map(|_| alphabet[random.below(alphabet.len())])
                    .collect();
                let wide: Vec<u16> = text.iter().copied().map(u16::from).collect();
                let start = random.below(text.len() + 1);
                let sticky = random.below(4) == 0;
                let expected = regress
                    .find_from_ucs2(&wide, start)
                    .only_here(sticky)
                    .next()
                    .map(|m| (m.range, m.captures));
                let found = linear
                    .find(&text, start, sticky)
                    .expect("a short text")
                    .map(|m| (m.range, m.captures));
                assert_eq!(
                    found, expected,
                    "/{pattern}/{flag_text} on {text:?} from {start}, sticky: {sticky}"
                );
                compared += 1;
            }
        }
        assert!(compared > rounds, "only {compared} searches");
    }
}
