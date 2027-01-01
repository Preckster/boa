//! Texts that are constants: a template without a value, and a constant text as the name of a property.
//!
//! This file belongs to the topic `constant-texts` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use super::ByteCompiler;
use boa_ast::{
    Expression, Spanned,
    expression::{
        Identifier,
        access::PropertyAccessField,
        literal::{LiteralKind, TemplateElement, TemplateLiteral},
    },
};
use boa_interner::Sym;
use std::borrow::Cow;

/// The text of a template without a value in it.
pub(super) fn template_text(template: &TemplateLiteral) -> Option<Sym> {
    match template.elements() {
        [] => Some(Sym::EMPTY_STRING),
        [TemplateElement::String(text)] => Some(*text),
        _ => None,
    }
}

/// Whether `expr` is written out as a constant: a literal, or a template without a value in it.
pub(super) fn is_constant(expr: &Expression) -> bool {
    match expr {
        Expression::Literal(_) => true,
        Expression::TemplateLiteral(template) => template_text(template).is_some(),
        _ => false,
    }
}

impl ByteCompiler<'_> {
    /// The field of `object[field]`, as `object.name` if it is a constant text, in quotes or in backticks.
    ///
    /// Then the name is read and written through an inline cache. A text that may be a number stays a key
    /// that is computed: `"0"` is an element and not a name, and a typed array answers `"-0"`, `"1.5"`,
    /// `"Infinity"` and `"NaN"` itself, whatever its prototypes have.
    pub(super) fn named<'a>(&self, field: &'a PropertyAccessField) -> Cow<'a, PropertyAccessField> {
        if let PropertyAccessField::Expr(expr) = field {
            let text = match expr.flatten() {
                Expression::Literal(literal) => match literal.kind() {
                    LiteralKind::String(text) => Some(*text),
                    _ => None,
                },
                Expression::TemplateLiteral(template) => template_text(template),
                _ => None,
            };
            if let Some(text) = text
                && !may_be_number(self.interner().resolve_expect(text).utf16())
            {
                let name = Identifier::new(text, expr.span());
                return Cow::Owned(PropertyAccessField::Const(name));
            }
        }
        Cow::Borrowed(field)
    }
}

/// Whether `text` may be what `ToString` makes of a number, or `"-0"`. It errs towards yes.
pub(super) fn may_be_number(text: &[u16]) -> bool {
    text.first().is_some_and(|&first| {
        first == u16::from(b'-') || (u8::try_from(first).is_ok_and(|c| c.is_ascii_digit()))
    }) || ["Infinity", "NaN"]
        .iter()
        .any(|word| text.iter().copied().eq(word.encode_utf16()))
}
