use std::{
    borrow::Cow,
    cell::Cell,
    rc::{Rc, Weak},
};

use boa_ast::{LinearPosition, LinearSpan};
use boa_gc::{Finalize, Trace};
use boa_string::{JsStr, JsStrVariant};

/// The text of a source, with one byte for each code unit if all of them fit into one.
enum Units {
    Narrow(Box<[u8]>),
    Wide(Box<[u16]>),
}

/// How many code units are looked at together, so that the compiler can take several at once.
const BLOCK: usize = 64;

impl Units {
    fn new(units: Vec<u16>) -> Self {
        let is_narrow = units
            .chunks(BLOCK)
            .all(|block| block.iter().fold(0, |all, &unit| all | unit) <= 0xFF);
        if is_narrow {
            Self::Narrow(units.iter().map(|unit| unit.to_le_bytes()[0]).collect())
        } else {
            Self::Wide(units.into_boxed_slice())
        }
    }

    fn as_str(&self) -> JsStr<'_> {
        match self {
            Self::Narrow(units) => JsStr::latin1(units),
            Self::Wide(units) => JsStr::utf16(units),
        }
    }

    fn heap_size(&self) -> usize {
        match self {
            Self::Narrow(units) => units.len(),
            Self::Wide(units) => size_of_val(&**units),
        }
    }
}

/// The code units of `text`, for the parser.
pub(crate) fn wide(text: JsStr<'_>) -> Cow<'_, [u16]> {
    match text.variant() {
        JsStrVariant::Latin1(units) => units.iter().map(|&unit| u16::from(unit)).collect(),
        JsStrVariant::Utf16(units) => Cow::Borrowed(units),
    }
}

struct Inner {
    source_text: Units,
    /// How many scripts, modules and functions of pages hold it. What `ReadBefore` holds does not count.
    pages: Cell<usize>,
}

thread_local! {
    /// How often a text that `ReadBefore` holds has lost the last page that held it too.
    static LEFT: Cell<u64> = const { Cell::new(0) };
}

/// Goes up each time that a text which `ReadBefore` holds has lost the last page that held it too.
pub(crate) fn texts_left_by_pages() -> u64 {
    LEFT.get()
}

/// A part in a text, for a page or for what is kept when the page is gone.
struct Holder {
    inner: Rc<Inner>,
    is_kept: bool,
}

impl Holder {
    fn new(inner: Rc<Inner>, is_kept: bool) -> Self {
        if !is_kept {
            inner.pages.set(inner.pages.get() + 1);
        }
        Self { inner, is_kept }
    }
}

impl Clone for Holder {
    fn clone(&self) -> Self {
        Self::new(self.inner.clone(), self.is_kept)
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        if self.is_kept {
            return;
        }
        let pages = self.inner.pages.get() - 1;
        self.inner.pages.set(pages);
        if pages == 0 && Rc::strong_count(&self.inner) > 1 {
            LEFT.set(LEFT.get() + 1);
        }
    }
}

#[derive(Default, Trace, Finalize, Clone)]
pub(crate) struct SourceText {
    #[unsafe_ignore_trace]
    source_text: Option<Holder>,
}

impl SourceText {
    #[must_use]
    pub(crate) fn new(source_text: boa_ast::SourceText) -> Self {
        let source_text = Units::new(source_text.into_code_units());
        Self {
            source_text: Some(Holder::new(
                Rc::new(Inner {
                    source_text,
                    pages: Cell::new(0),
                }),
                false,
            )),
        }
    }

    /// The same text for what is kept (`is_kept`), or for a page. Clones are for the same as this.
    pub(crate) fn held_by(&self, is_kept: bool) -> Self {
        Self {
            source_text: self
                .source_text
                .as_ref()
                .map(|holder| Holder::new(holder.inner.clone(), is_kept)),
        }
    }

    /// Whether a script, module or function of a page holds the text.
    pub(crate) fn is_held_by_a_page(&self) -> bool {
        self.source_text
            .as_ref()
            .is_some_and(|holder| holder.inner.pages.get() > 0)
    }

    /// `earlier` if it has the text of `source_text`, so that all who read one text hold it once.
    pub(crate) fn new_or(source_text: boa_ast::SourceText, earlier: Option<Self>) -> Self {
        let new = Self::new(source_text);
        match earlier {
            Some(earlier) if earlier.text() == new.text() => earlier,
            _ => new,
        }
    }

    /// The text for as long as something holds it: a script, module or function of it, or `ReadBefore`.
    pub(crate) fn downgrade(&self) -> WeakSourceText {
        WeakSourceText(
            self.source_text
                .as_ref()
                .map(|holder| Rc::downgrade(&holder.inner)),
        )
    }

    /// How many bytes the text takes.
    pub(crate) fn bytes(&self) -> usize {
        self.source_text.as_ref().map_or(0, |holder| {
            size_of::<Inner>() + holder.inner.source_text.heap_size()
        })
    }

    /// What tells the source from every other one that is alive.
    pub(crate) fn id(&self) -> SourceId {
        SourceId(
            self.source_text
                .as_ref()
                .map(|holder| Rc::as_ptr(&holder.inner)),
        )
    }

    fn new_empty() -> Self {
        Self { source_text: None }
    }

    /// The whole text, or nothing if there is none.
    pub(crate) fn text(&self) -> JsStr<'_> {
        self.inner().map_or(JsStr::latin1(&[]), Units::as_str)
    }

    /// The code units of the whole text. A text that has one byte for each is copied.
    pub(crate) fn units(&self) -> Cow<'_, [u16]> {
        wide(self.text())
    }

    /// Whether the text is `units`.
    pub(crate) fn is(&self, units: &[u16]) -> bool {
        match self.text().variant() {
            JsStrVariant::Latin1(text) => {
                text.len() == units.len()
                    && text
                        .chunks(BLOCK)
                        .zip(units.chunks(BLOCK))
                        .all(|(text, units)| {
                            text.iter()
                                .zip(units)
                                .fold(0, |all, (&a, &b)| all | (u16::from(a) ^ b))
                                == 0
                        })
            }
            JsStrVariant::Utf16(text) => text == units,
        }
    }

    #[inline]
    fn inner(&self) -> Option<&Units> {
        self.source_text
            .as_ref()
            .map(|holder| &holder.inner.source_text)
    }

    fn is_empty(&self) -> bool {
        self.source_text.is_none()
    }
}

/// A [`SourceText`] that does not hold the text.
pub(crate) struct WeakSourceText(Option<Weak<Inner>>);

impl WeakSourceText {
    /// [`SourceText::id`] of the text. No other one gets it while this is there.
    pub(crate) fn id(&self) -> SourceId {
        SourceId(self.0.as_ref().map(Weak::as_ptr))
    }

    /// The text for a page.
    pub(crate) fn upgrade(&self) -> Option<SourceText> {
        let inner = self.0.as_ref()?.upgrade()?;
        Some(SourceText {
            source_text: Some(Holder::new(inner, false)),
        })
    }
}

impl std::fmt::Debug for WeakSourceText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WeakSourceText").finish()
    }
}

/// The address of a source. It is only compared, and says nothing once the source is gone.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SourceId(Option<*const Inner>);

/// Contains pointer to source code and span of the object.
#[derive(Default, Clone)]
pub struct SpannedSourceText {
    source_text: SourceText,
    /// The two ends of the part, in 4 bytes each: every code block has one of these, and no source that fits into
    /// memory has 4 Gi code units.
    span: Option<[u32; 2]>,
}

/// `None` for a span that does not fit, whose function then has no text.
fn narrow(span: LinearSpan) -> Option<[u32; 2]> {
    let end = |position: LinearPosition| u32::try_from(position.pos()).ok();
    Some([end(span.start())?, end(span.end())?])
}

impl SpannedSourceText {
    pub(crate) fn new(source_text: SourceText, span: Option<LinearSpan>) -> Self {
        let span = span.and_then(narrow);
        Self { source_text, span }
    }

    pub(crate) fn new_source_only(source_text: SourceText) -> Self {
        Self {
            source_text,
            span: None,
        }
    }

    pub(crate) fn new_empty() -> Self {
        Self {
            source_text: SourceText::new_empty(),
            span: None,
        }
    }

    /// Creates new [`SpannedSourceText`] with the same [`SourceText`] but without its span.
    pub(crate) fn clone_only_source(&self) -> Self {
        Self {
            source_text: self.source_text.clone(),
            span: None,
        }
    }

    /// Another part of the same [`SourceText`].
    pub(crate) fn with_span(&self, span: LinearSpan) -> Self {
        Self {
            source_text: self.source_text.clone(),
            span: narrow(span),
        }
    }

    /// The same part of the text, for what is kept.
    pub(crate) fn for_keeping(&self) -> Self {
        Self {
            source_text: self.source_text.held_by(true),
            span: self.span,
        }
    }

    /// Returns the [`SourceText`].
    #[must_use]
    pub(crate) fn source_text(&self) -> SourceText {
        self.source_text.clone()
    }

    /// The part of the source that this is, if it is not all of it.
    pub(crate) fn span(&self) -> Option<LinearSpan> {
        let position = |end: u32| LinearPosition::new(end as usize);
        self.span
            .map(|[start, end]| LinearSpan::new(position(start), position(end)))
    }

    /// Whether both are of one source.
    #[cfg(debug_assertions)]
    pub(crate) fn has_source_of(&self, other: &Self) -> bool {
        self.source_text.id() == other.source_text.id()
    }

    /// Test if the span is empty.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        let span_is_empty = if let Some(x) = self.span() {
            x.is_empty()
        } else {
            true
        };
        span_is_empty || self.source_text.is_empty()
    }

    /// Gets inner code points.
    #[must_use]
    pub fn to_code_points(&self) -> Option<JsStr<'_>> {
        if let (Some(source_text), Some(span)) = (self.source_text.inner(), self.span()) {
            let place = |position: LinearPosition| position.pos();
            let text = source_text.as_str();
            Some(
                text.get(place(span.start())..place(span.end()))
                    .expect("a span is in its text"),
            )
        } else {
            None
        }
    }
}

impl std::fmt::Debug for SpannedSourceText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceTextSpanned").finish()
    }
}
impl std::fmt::Debug for SourceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceId").finish()
    }
}
impl std::fmt::Debug for SourceText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceTextInner").finish()
    }
}
