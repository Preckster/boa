//! Integers that the compiler knows, also through a `const` of a function around.
//!
//! This file belongs to the topic `known-constants` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use super::{ByteCompiler, constant_text::is_constant};
use crate::JsString;
use boa_ast::{
    Declaration, Expression, Statement, StatementListItem,
    declaration::{Binding, LexicalDeclaration},
    expression::{
        access::{PropertyAccess, PropertyAccessField},
        literal::LiteralKind,
        operator::{
            binary::{ArithmeticOp, BinaryOp, BitwiseOp},
            unary::UnaryOp,
        },
    },
    function::FunctionBody,
    scope::{FunctionScopes, Scope},
};

/// How deep an expression is looked into. Each part of an expression that is not known asks again for its own
/// parts, so without a limit a long sum of variables would take the square of its length.
const DEPTH: u32 = 8;

impl ByteCompiler<'_> {
    /// Notes the integers of the `const`s that a function's body begins with.
    ///
    /// Before them only functions, `var`s without a value and other such `const`s may stand. No code of the
    /// body has run then, and nobody else sees the names, so no function can read such a `const` before it
    /// has its value, wherever it stands and whenever it is compiled.
    pub(super) fn note_known_constants(&self, body: &FunctionBody, scopes: &FunctionScopes) {
        let scope = scopes.body_scope();
        for item in body.statement_list().statements() {
            match item {
                StatementListItem::Statement(statement) => match &**statement {
                    Statement::Empty => {}
                    Statement::Expression(value) if is_constant(value) => {}
                    Statement::Var(list)
                        if list.0.as_ref().iter().all(|one| {
                            one.init().is_none() && matches!(one.binding(), Binding::Identifier(_))
                        }) => {}
                    _ => return,
                },
                StatementListItem::Declaration(declaration) => match &**declaration {
                    Declaration::FunctionDeclaration(_)
                    | Declaration::GeneratorDeclaration(_)
                    | Declaration::AsyncFunctionDeclaration(_)
                    | Declaration::AsyncGeneratorDeclaration(_) => {}
                    Declaration::Lexical(LexicalDeclaration::Const(list)) => {
                        for one in list.as_ref() {
                            let (Binding::Identifier(name), Some(value)) =
                                (one.binding(), one.init())
                            else {
                                return;
                            };
                            let Some(value) = self.known_integer_in(value, &scope, DEPTH) else {
                                return;
                            };
                            scope.set_known_integer(&self.resolve_identifier_expect(*name), value);
                        }
                    }
                    _ => return,
                },
            }
        }
    }

    /// The value of an expression that is the same integer each time and does nothing else.
    pub(super) fn known_integer(&self, expr: &Expression) -> Option<i32> {
        self.known_integer_in(expr, &self.lexical_scope, DEPTH)
    }

    pub(super) fn known_integer_in(
        &self,
        expr: &Expression,
        scope: &Scope,
        depth: u32,
    ) -> Option<i32> {
        let depth = depth.checked_sub(1)?;
        match expr {
            Expression::Literal(literal) => match literal.kind() {
                LiteralKind::Int(value) => Some(*value),
                _ => None,
            },
            Expression::Parenthesized(inner) => {
                self.known_integer_in(inner.expression(), scope, depth)
            }
            Expression::Identifier(name) => {
                let name: JsString = self.resolve_identifier_expect(*name);
                let value = scope.known_integer(&name)?;
                // As in `may_be_shadowed`: a `with` object or a `var` of `eval` can come between.
                (!self.in_with && !scope.eval_may_shadow(&name)).then_some(value)
            }
            Expression::Unary(unary) => {
                let value = self.known_integer_in(unary.target(), scope, depth)?;
                match unary.op() {
                    UnaryOp::Tilde => Some(!value),
                    UnaryOp::Plus => Some(value),
                    // `-0` is no integer here.
                    UnaryOp::Minus if value != 0 => value.checked_neg(),
                    _ => None,
                }
            }
            Expression::Binary(binary) => {
                let known = |side| self.known_integer_in(side, scope, depth);
                // The right side first: in a long chain it is the short one.
                let known = || Some((known(binary.rhs())?, known(binary.lhs())?));
                match binary.op() {
                    BinaryOp::Bitwise(op) => {
                        let (rhs, lhs) = known()?;
                        match op {
                            BitwiseOp::And => Some(lhs & rhs),
                            BitwiseOp::Or => Some(lhs | rhs),
                            BitwiseOp::Xor => Some(lhs ^ rhs),
                            // The count is taken modulo 32, as the standard wants.
                            BitwiseOp::Shl => Some(lhs.wrapping_shl(rhs.cast_unsigned())),
                            BitwiseOp::Shr => Some(lhs.wrapping_shr(rhs.cast_unsigned())),
                            BitwiseOp::UShr => {
                                let value = lhs.cast_unsigned().wrapping_shr(rhs.cast_unsigned());
                                i32::try_from(value).ok()
                            }
                        }
                    }
                    BinaryOp::Arithmetic(op @ (ArithmeticOp::Add | ArithmeticOp::Sub)) => {
                        let (rhs, lhs) = known()?;
                        if op == ArithmeticOp::Add {
                            lhs.checked_add(rhs)
                        } else {
                            lhs.checked_sub(rhs)
                        }
                    }
                    _ => None,
                }
            }
            // `(a => a).length`: a new function has a `length` of its own, and nobody else has the function.
            Expression::PropertyAccess(PropertyAccess::Simple(access)) => {
                let field = self.named(access.field());
                let PropertyAccessField::Const(field) = &*field else {
                    return None;
                };
                let mut target = access.target();
                while let Expression::Parenthesized(inner) = target {
                    target = inner.expression();
                }
                let parameters = match target {
                    Expression::ArrowFunction(function) => function.parameters(),
                    Expression::FunctionExpression(function) => function.parameters(),
                    _ => return None,
                };
                if self.resolve_identifier_expect(*field) != "length" {
                    return None;
                }
                i32::try_from(parameters.length()).ok()
            }
            _ => None,
        }
    }
}
