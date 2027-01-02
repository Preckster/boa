//! What regular expressions keep from one use to the next.

use std::rc::Rc;

use boa_parser::lexer::regex::RegExpFlags;
use regress::Regex;
use rustc_hash::FxHashMap;

use super::linear::Linear;
use crate::{JsString, string::JsStrVariant};

/// What a pattern is matched with.
#[derive(Debug)]
pub(super) struct Matcher {
    pub(super) backtracking: Regex,
    /// For some patterns that `backtracking` can take without end.
    pub(super) linear: Option<Linear>,
}

/// The [`Regex`] of a pattern is made once, and the wide or narrow form of a long text once and not
/// for each match.
#[derive(Debug, Default)]
pub(crate) struct RegExpCache {
    matchers: FxHashMap<(JsString, u8), Rc<Matcher>>,
    /// The length of all patterns in `matchers`.
    pattern_units: usize,
    /// The last long text, and the same with 16 bits for each character. Until the end of the job.
    input: Option<(JsString, Rc<[u16]>)>,
    /// The last long text of 16 bits for each character, and the same with 8 if all of it fits.
    narrow_input: Option<(JsString, Option<Rc<[u8]>>)>,
}

impl RegExpCache {
    /// With so many patterns the next one starts over.
    const MATCHERS_MAX: usize = 256;
    /// A longer pattern is not kept.
    const PATTERN_MAX: usize = 1 << 14;
    /// When all patterns together would be longer, the next one starts over: a matcher is larger than its pattern.
    const PATTERN_UNITS_MAX: usize = 1 << 16;
    /// A shorter text is not kept, so that a use of one does not drop the long text of the loop around it.
    const INPUT_MIN: usize = 256;

    /// The matcher of a pattern, from `compile` if it is not known.
    pub(super) fn matcher<E>(
        &mut self,
        pattern: &JsString,
        flags: RegExpFlags,
        compile: impl FnOnce() -> Result<Regex, E>,
    ) -> Result<Rc<Matcher>, E> {
        // The other flags (g, y and d) say how a matcher is used, not what it matches.
        let flags = flags
            & (RegExpFlags::IGNORE_CASE
                | RegExpFlags::MULTILINE
                | RegExpFlags::DOT_ALL
                | RegExpFlags::UNICODE
                | RegExpFlags::UNICODE_SETS);
        let key = (pattern.clone(), flags.bits());
        if let Some(matcher) = self.matchers.get(&key) {
            return Ok(matcher.clone());
        }
        let backtracking = compile()?;
        let linear = pattern
            .to_std_string()
            .ok()
            .and_then(|pattern| Linear::new(&pattern, flags));
        let matcher = Rc::new(Matcher {
            backtracking,
            linear,
        });
        if pattern.len() <= Self::PATTERN_MAX {
            if self.matchers.len() >= Self::MATCHERS_MAX
                || self.pattern_units + pattern.len() > Self::PATTERN_UNITS_MAX
            {
                self.matchers.clear();
                self.pattern_units = 0;
            }
            self.pattern_units += pattern.len();
            // A copy: `pattern` can be a part of a long text, and would keep all of it.
            let key = (JsString::from(pattern.as_str()), flags.bits());
            self.matchers.insert(key, matcher.clone());
        }
        Ok(matcher)
    }

    /// `units`, which are the text of `input`, with 16 bits each.
    pub(super) fn wide(&mut self, input: &JsString, units: &[u8]) -> Rc<[u16]> {
        if let Some((known, wide)) = &self.input
            // The same place in memory: `known` keeps it, and the text of a string never changes.
            && known.as_str().as_latin1().is_some_and(|known| std::ptr::eq(known, units))
        {
            return wide.clone();
        }
        let wide: Rc<[u16]> = units.iter().copied().map(u16::from).collect();
        if units.len() >= Self::INPUT_MIN {
            self.input = Some((input.clone(), wide.clone()));
        }
        wide
    }

    /// `units`, which are the text of `input`, with 8 bits each, or `None` if one does not fit.
    pub(super) fn narrow(&mut self, input: &JsString, units: &[u16]) -> Option<Rc<[u8]>> {
        if let Some((known, narrow)) = &self.narrow_input
            && matches!(known.as_str().variant(), JsStrVariant::Utf16(known) if std::ptr::eq(known, units))
        {
            return narrow.clone();
        }
        let narrow = units
            .iter()
            .map(|&unit| u8::try_from(unit).ok())
            .collect::<Option<Vec<u8>>>()
            .map(Rc::from);
        if units.len() >= Self::INPUT_MIN {
            self.narrow_input = Some((input.clone(), narrow.clone()));
        }
        narrow
    }

    /// Lets go of the texts.
    pub(crate) fn clear_input(&mut self) {
        self.input = None;
        self.narrow_input = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Context, Source};

    fn wide(cache: &mut RegExpCache, text: &JsString) -> Rc<[u16]> {
        cache.wide(text, text.as_str().as_latin1().unwrap())
    }

    #[test]
    fn a_long_text_is_made_wide_once() {
        let mut cache = RegExpCache::default();
        let long = JsString::from("ab".repeat(200).as_str());
        let other = JsString::from("ac".repeat(200).as_str());
        let short = JsString::from("short");

        let first = wide(&mut cache, &long);
        assert_eq!(&*first, long.to_vec().as_slice());
        assert_eq!(&*wide(&mut cache, &short), short.to_vec().as_slice());
        assert!(Rc::ptr_eq(&first, &wide(&mut cache, &long)));

        assert_eq!(&*wide(&mut cache, &other), other.to_vec().as_slice());
        // A part that starts in the same place is another text.
        let part = other.get_expect(..300);
        assert_eq!(&*wide(&mut cache, &part), part.to_vec().as_slice());

        let last = wide(&mut cache, &long);
        cache.clear_input();
        assert_eq!(Rc::strong_count(&last), 1);
    }

    #[test]
    fn a_long_text_is_made_narrow_once() {
        let mut cache = RegExpCache::default();
        let mut narrow = |text: &JsString| {
            let JsStrVariant::Utf16(units) = text.as_str().variant() else {
                panic!("not a text of 16 bits");
            };
            cache.narrow(text, units)
        };
        let long = JsString::from(&[0x61u16, 0xFF].repeat(200)[..]);
        let wide = JsString::from(&[0x61u16, 0x100].repeat(200)[..]);

        let first = narrow(&long).expect("all fit");
        assert_eq!(&*first, [0x61u8, 0xFF].repeat(200).as_slice());
        assert!(Rc::ptr_eq(&first, &narrow(&long).expect("all fit")));
        assert_eq!(narrow(&wide), None);
        assert_eq!(narrow(&wide), None);

        let last = narrow(&long).expect("all fit");
        cache.clear_input();
        assert_eq!(Rc::strong_count(&last), 1);
    }

    #[test]
    fn the_text_is_let_go_at_the_end_of_a_job() {
        let context = &mut Context::default();
        context
            .eval(Source::from_bytes("/b/.exec('ab'.repeat(200))"))
            .unwrap();
        assert!(context.regexp_cache.input.is_some());
        context.clear_kept_objects();
        assert!(context.regexp_cache.input.is_none());
    }

    #[test]
    fn a_pattern_is_compiled_once_for_each_meaning() {
        let mut cache = RegExpCache::default();
        let mut compiled = 0;
        let mut get = |pattern: &str, flags| {
            cache
                .matcher(&JsString::from(pattern), flags, || {
                    compiled += 1;
                    Regex::new(pattern)
                })
                .unwrap()
        };
        let plain = get("a+", RegExpFlags::empty());
        assert!(Rc::ptr_eq(&plain, &get("a+", RegExpFlags::GLOBAL)));
        assert!(!Rc::ptr_eq(&plain, &get("a+", RegExpFlags::IGNORE_CASE)));
        assert!(!Rc::ptr_eq(&plain, &get("b+", RegExpFlags::empty())));
        assert_eq!(compiled, 3);

        // A very long pattern is not kept.
        let long = JsString::from("a".repeat(RegExpCache::PATTERN_MAX + 1).as_str());
        for _ in 0..2 {
            let kept = cache.matchers.len();
            cache
                .matcher(&long, RegExpFlags::empty(), || Regex::new("a"))
                .unwrap();
            assert_eq!(cache.matchers.len(), kept);
        }

        for i in 0..2 * RegExpCache::MATCHERS_MAX {
            cache
                .matcher(
                    &JsString::from(format!("a{i}").as_str()),
                    RegExpFlags::empty(),
                    || Regex::new("a"),
                )
                .unwrap();
            assert!(cache.matchers.len() <= RegExpCache::MATCHERS_MAX);
        }
    }

    #[test]
    fn long_patterns_together_are_limited() {
        let mut cache = RegExpCache::default();
        let most = RegExpCache::PATTERN_UNITS_MAX / RegExpCache::PATTERN_MAX;
        for i in 0..3 * most {
            let pattern = format!("{i:0>width$}", width = RegExpCache::PATTERN_MAX);
            cache
                .matcher(
                    &JsString::from(pattern.as_str()),
                    RegExpFlags::empty(),
                    || Regex::new("a"),
                )
                .unwrap();
            assert_eq!(cache.matchers.len(), i % most + 1);
            assert_eq!(
                cache.pattern_units,
                cache.matchers.len() * RegExpCache::PATTERN_MAX
            );
        }
    }

    #[test]
    fn a_pattern_does_not_keep_the_text_it_is_a_part_of() {
        let mut cache = RegExpCache::default();
        // Short enough that a part of it is not copied.
        let text = JsString::from("ab".repeat(500).as_str());
        let pattern = text.get_expect(..100);
        // The part refers to the text, or this test shows nothing.
        assert_eq!(text.refcount(), Some(2));
        let mut get = || {
            cache
                .matcher(&pattern, RegExpFlags::empty(), || Regex::new("a"))
                .unwrap()
        };
        assert!(Rc::ptr_eq(&get(), &get()));
        drop(pattern);
        assert_eq!(text.refcount(), Some(1));
    }
}
