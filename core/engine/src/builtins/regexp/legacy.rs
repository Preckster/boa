//! The legacy static properties of `RegExp`: `RegExp.$1`, `RegExp.lastMatch` and the others
//! ([proposal][spec]). Old libraries read them after a match.
//!
//! One difference from the proposal: it makes them throw after a match by an object of a subclass of
//! `RegExp`. Here every match counts, as in the engines of the other browsers.
//!
//! [spec]: https://github.com/tc39/proposal-regexp-legacy-features

use regress::Range;

use crate::{Context, JsArgs, JsResult, JsString, JsValue, error::JsNativeError};

/// What a realm keeps of its last successful match. It holds positions and no substrings, so that
/// a match that nobody asks about costs no copy.
#[derive(Debug, Default)]
pub(crate) struct LegacyStatics {
    /// `RegExp.input`: a script can set it, which changes nothing else.
    input: JsString,
    /// The text that was matched; the ranges are positions in it.
    subject: JsString,
    matched: Range,
    /// `$1` to `$9`; empty for a group that took no part or that the pattern does not have.
    parens: [Range; 9],
    /// The last group of the pattern, which may be the tenth or a later one.
    last_paren: Range,
}

impl LegacyStatics {
    /// `UpdateLegacyRegExpStaticProperties`.
    pub(super) fn update(
        &mut self,
        subject: &JsString,
        matched: Range,
        captures: &[Option<Range>],
    ) {
        self.input = subject.clone();
        self.subject = subject.clone();
        self.matched = matched;
        for (i, paren) in self.parens.iter_mut().enumerate() {
            *paren = captures.get(i).cloned().flatten().unwrap_or_default();
        }
        self.last_paren = captures.last().cloned().flatten().unwrap_or_default();
    }

    fn slice(&self, range: &Range) -> JsString {
        self.subject.get_expect(range.clone())
    }
}

/// `GetLegacyRegExpStaticProperty`: only the `RegExp` of the getter's own realm may be asked.
fn read(
    this: &JsValue,
    context: &mut Context,
    value: impl FnOnce(&LegacyStatics) -> JsString,
) -> JsResult<JsValue> {
    check_receiver(this, context)?;
    Ok(value(&context.realm().legacy_regexp().borrow()).into())
}

fn check_receiver(this: &JsValue, context: &Context) -> JsResult<()> {
    // The realm of the getter is the current one while it runs.
    let regexp = context.intrinsics().constructors().regexp().constructor();
    if this.as_object().is_some_and(|this| this == regexp) {
        Ok(())
    } else {
        Err(JsNativeError::typ()
            .with_message("this is a property of the RegExp constructor alone")
            .into())
    }
}

pub(super) fn get_input(this: &JsValue, _: &[JsValue], cx: &mut Context) -> JsResult<JsValue> {
    read(this, cx, |statics| statics.input.clone())
}

pub(super) fn set_input(this: &JsValue, args: &[JsValue], cx: &mut Context) -> JsResult<JsValue> {
    check_receiver(this, cx)?;
    let input = args.get_or_undefined(0).to_string(cx)?;
    cx.realm().legacy_regexp().borrow_mut().input = input;
    Ok(JsValue::undefined())
}

pub(super) fn get_last_match(
    this: &JsValue,
    _: &[JsValue],
    cx: &mut Context,
) -> JsResult<JsValue> {
    read(this, cx, |statics| statics.slice(&statics.matched))
}

pub(super) fn get_last_paren(
    this: &JsValue,
    _: &[JsValue],
    cx: &mut Context,
) -> JsResult<JsValue> {
    read(this, cx, |statics| statics.slice(&statics.last_paren))
}

pub(super) fn get_left_context(
    this: &JsValue,
    _: &[JsValue],
    cx: &mut Context,
) -> JsResult<JsValue> {
    read(this, cx, |statics| {
        statics.subject.get_expect(..statics.matched.start)
    })
}

pub(super) fn get_right_context(
    this: &JsValue,
    _: &[JsValue],
    cx: &mut Context,
) -> JsResult<JsValue> {
    read(this, cx, |statics| {
        statics.subject.get_expect(statics.matched.end..)
    })
}

/// `RegExp.$1` is `get_paren::<0>`.
pub(super) fn get_paren<const N: usize>(
    this: &JsValue,
    _: &[JsValue],
    cx: &mut Context,
) -> JsResult<JsValue> {
    read(this, cx, |statics| statics.slice(&statics.parens[N]))
}
