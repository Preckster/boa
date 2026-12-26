//! Searches in long strings that the host can stop.

use std::cmp::{max, min};

use crate::{Context, JsResult, JsString};

/// How many code units a search compares, at most, before it looks at the flag of
/// [`Context::interrupt_flag`] again. One comparison is never divided.
const UNITS_BETWEEN_CHECKS: usize = 1 << 20;

/// `StringIndexOf ( string, searchValue, fromIndex )`, which ends with the error of a stopped script
/// if the host asks for it. `JsStr::index_of` can compare the whole of `search` at every position.
pub(super) fn index_of(
    string: &JsString,
    search: &JsString,
    from: usize,
    context: &Context,
) -> JsResult<Option<usize>> {
    let (text, search) = (string.as_str(), search.as_str());
    let left = text.len().saturating_sub(from);
    // Also every search for the empty string.
    if left.saturating_mul(search.len()) <= UNITS_BETWEEN_CHECKS {
        return Ok(text.index_of(search, from));
    }

    let positions = max(1, UNITS_BETWEEN_CHECKS / search.len());
    let mut from = from;
    while from + search.len() <= text.len() {
        context.check_interrupt()?;
        // The part that holds the next `positions` places where a match can begin.
        let end = min(text.len(), from + positions + search.len() - 1);
        if let Some(found) = text
            .get(from..end)
            .and_then(|part| part.index_of(search, 0))
        {
            return Ok(Some(from + found));
        }
        from += positions;
    }
    Ok(None)
}

/// The last place, at `from` or before it, where `string` holds `search`, which is not empty.
/// Ends with the error of a stopped script if the host asks for it.
pub(super) fn last_index_of(
    string: &JsString,
    search: &JsString,
    from: usize,
    context: &Context,
) -> JsResult<Option<usize>> {
    let (text, search) = (string.as_str(), search.as_str());
    let Some(last) = text.len().checked_sub(search.len()) else {
        return Ok(None);
    };
    let mut compared = 0;
    for i in (0..=min(from, last)).rev() {
        if text.get(i..i + search.len()) == Some(search) {
            return Ok(Some(i));
        }
        compared += search.len();
        if compared >= UNITS_BETWEEN_CHECKS {
            compared = 0;
            context.check_interrupt()?;
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{UNITS_BETWEEN_CHECKS, index_of, last_index_of};
    use crate::{Context, JsString, js_string};

    /// Texts long enough to be searched in parts, with a match around each border of the parts.
    #[test]
    fn a_search_in_parts_finds_what_one_search_finds() {
        let context = Context::default();
        for length in [1, 2, 1000] {
            let border = UNITS_BETWEEN_CHECKS / length;
            for unit in ["b", "\u{3b2}"] {
                let search = JsString::from(unit.repeat(length));
                for start in [0, 1, border - 1, border, border + 1, 2 * border] {
                    let text = format!(
                        "{}{}{}",
                        "a".repeat(start),
                        unit.repeat(length),
                        "a".repeat(UNITS_BETWEEN_CHECKS + 5)
                    );
                    let text = JsString::from(text);
                    for from in [0, start, start + 1, text.len(), text.len() + 1] {
                        assert_eq!(
                            index_of(&text, &search, from, &context).expect("not stopped"),
                            text.index_of(search.as_str(), from),
                            "{length} of {unit} at {start}, from {from}"
                        );
                    }
                    assert_eq!(
                        last_index_of(&text, &search, text.len(), &context).expect("not stopped"),
                        Some(start)
                    );
                }
            }
        }
    }

    #[test]
    fn a_match_at_the_very_end_is_found() {
        let context = Context::default();
        let text = JsString::from(format!("{}bb", "a".repeat(2 * UNITS_BETWEEN_CHECKS)));
        let end = 2 * UNITS_BETWEEN_CHECKS;
        let found = index_of(&text, &js_string!("bb"), 0, &context).expect("not stopped");
        assert_eq!(found, Some(end));
        let found = index_of(&text, &js_string!("bbb"), 0, &context).expect("not stopped");
        assert_eq!(found, None);
        let found = last_index_of(&text, &js_string!("bb"), end, &context).expect("not stopped");
        assert_eq!(found, Some(end));
        let found =
            last_index_of(&text, &js_string!("bb"), end - 1, &context).expect("not stopped");
        assert_eq!(found, None);
    }
}
