use std::rc::{Rc, Weak};

use boa_ast::{LinearPosition, LinearSpan};
use boa_gc::{Finalize, Trace};

struct Inner {
    source_text: boa_ast::SourceText,
}

#[derive(Default, Trace, Finalize, Clone)]
pub(crate) struct SourceText {
    #[unsafe_ignore_trace]
    source_text: Option<Rc<Inner>>,
}

impl SourceText {
    #[must_use]
    pub(crate) fn new(source_text: boa_ast::SourceText) -> Self {
        Self {
            source_text: Some(Rc::new(Inner { source_text })),
        }
    }

    /// `earlier` if it has the text of `source_text`, so that all who read one text hold it once.
    pub(crate) fn new_or(source_text: boa_ast::SourceText, earlier: Option<Self>) -> Self {
        let new = Self::new(source_text);
        match earlier {
            Some(earlier) if earlier.units() == new.units() => earlier,
            _ => new,
        }
    }

    /// The text for as long as something holds it: a script, module or function of it, or `ReadBefore`.
    pub(crate) fn downgrade(&self) -> WeakSourceText {
        WeakSourceText(self.source_text.as_ref().map(Rc::downgrade))
    }

    /// How many bytes the text takes.
    pub(crate) fn bytes(&self) -> usize {
        self.source_text
            .as_ref()
            .map_or(0, |inner| size_of::<Inner>() + inner.source_text.heap_size())
    }

    /// What tells the source from every other one that is alive.
    pub(crate) fn id(&self) -> SourceId {
        SourceId(self.source_text.as_ref().map(Rc::as_ptr))
    }

    fn new_empty() -> Self {
        Self { source_text: None }
    }

    /// The whole text, or nothing if there is none.
    pub(crate) fn units(&self) -> &[u16] {
        self.inner().map_or(&[], |text| {
            text.get_code_points_from_pos(LinearPosition::new(0))
        })
    }

    #[inline]
    fn inner(&self) -> Option<&boa_ast::SourceText> {
        self.source_text.as_ref().map(|x| &x.source_text)
    }

    fn is_empty(&self) -> bool {
        self.source_text.is_none()
    }
}

/// A [`SourceText`] that does not hold the text.
pub(crate) struct WeakSourceText(Option<Weak<Inner>>);

impl WeakSourceText {
    pub(crate) fn upgrade(&self) -> Option<SourceText> {
        let inner = self.0.as_ref()?.upgrade()?;
        Some(SourceText {
            source_text: Some(inner),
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
    span: Option<LinearSpan>,
}

impl SpannedSourceText {
    pub(crate) fn new(source_text: SourceText, span: Option<LinearSpan>) -> Self {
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
            span: Some(span),
        }
    }

    /// Returns the [`SourceText`].
    #[must_use]
    pub(crate) fn source_text(&self) -> SourceText {
        self.source_text.clone()
    }

    /// The part of the source that this is, if it is not all of it.
    pub(crate) fn span(&self) -> Option<LinearSpan> {
        self.span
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
        let span_is_empty = if let Some(x) = self.span {
            x.is_empty()
        } else {
            true
        };
        span_is_empty || self.source_text.is_empty()
    }

    /// Gets inner code points.
    #[must_use]
    pub fn to_code_points(&self) -> Option<&[u16]> {
        if let (Some(source_text), Some(span)) = (self.source_text.inner(), self.span) {
            Some(source_text.get_code_points_from_span(span))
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
