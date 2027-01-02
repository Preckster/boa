//! The names of `Intl.DisplayNames`.
//!
//! ICU4X 2.1 has display names for languages, regions, scripts and variants only, without the
//! names of dialects (`en-GB`, "British English"), so the names are taken from CLDR's JSON files.
//! `names.bin` holds them; `tools/gen-display-names.py` makes it and says what is in it.

use icu_locale::Locale;

use crate::builtins::intl::locale::is_cldr_locale;

static DATA: &[u8] = include_bytes!("names.bin");

/// The index and the blocks of `names.bin`.
fn split() -> Option<(&'static str, &'static [u8])> {
    let (length, rest) = DATA.split_first_chunk::<4>()?;
    let (index, blocks) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
    Some((std::str::from_utf8(index).ok()?, blocks))
}

/// The rest of the line of `key` in lines of `key<TAB>rest`.
fn find<'a>(lines: &'a str, key: &str) -> Option<&'a str> {
    lines
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('\t'))
}

/// The name of the longest prefix of the locale `name` that the data has names for.
fn prefix_with_names(index: &str, name: &str) -> Option<String> {
    let mut name = name.to_owned();
    while find(index, &name).is_none() {
        name.truncate(name.rfind('-')?);
    }
    Some(name)
}

/// The longest prefix of the locale that is available (`BestAvailableLocale`): it is a locale of CLDR, and
/// the data has names for it or for a parent (`sr-RS` and `zh-CN` have those of `sr` and `zh`).
pub(super) fn best_available(locale: &Locale) -> Option<Locale> {
    let (index, _) = split()?;
    let mut name = locale.id.to_string();
    prefix_with_names(index, &name)?;
    loop {
        let prefix = name.parse::<Locale>().ok()?;
        if is_cldr_locale(&prefix.id) {
            return Some(prefix);
        }
        name.truncate(name.rfind('-')?);
    }
}

/// The names of a locale: its own block and those of its parents.
#[derive(Debug, Default)]
pub(super) struct Names {
    blocks: Vec<String>,
}

impl Names {
    /// The names of `locale`, which is one of the available ones.
    pub(super) fn of_locale(locale: &Locale) -> Self {
        let Some((index, blocks)) = split() else {
            return Self::default();
        };
        let mut name = prefix_with_names(index, &locale.id.to_string());
        let mut chain = Vec::new();
        while let Some(entry) = name.take().and_then(|name| find(index, &name)) {
            // A locale that stands for another one: `zh-TW` for `zh-Hant-TW`.
            if let Some(target) = entry.strip_prefix('=') {
                name = Some(target.to_owned());
                continue;
            }
            let mut fields = entry.split('\t');
            let parent = fields.next().unwrap_or_default();
            let mut number = || fields.next().and_then(|field| field.parse::<usize>().ok());
            let block = number()
                .zip(number())
                .and_then(|(start, length)| blocks.get(start..start + length))
                .and_then(|block| miniz_oxide::inflate::decompress_to_vec(block).ok())
                .and_then(|block| String::from_utf8(block).ok());
            chain.extend(block);
            name = (!parent.is_empty()).then(|| parent.to_owned());
        }
        Self { blocks: chain }
    }

    /// The name of `code` in the table `kind`, from the locale or a parent of it.
    pub(super) fn get(&self, kind: &str, code: &str) -> Option<&str> {
        let key = format!("{kind}:{code}");
        self.blocks.iter().find_map(|block| find(block, &key))
    }

    /// The name of `code` in the first of the tables `kinds` that has it.
    pub(super) fn first(&self, kinds: &[&str], code: &str) -> Option<&str> {
        kinds.iter().find_map(|kind| self.get(kind, code))
    }
}
