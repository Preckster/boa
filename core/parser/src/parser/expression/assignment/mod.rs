//! Assignment operator parsing.
//!
//! More information:
//!  - [MDN documentation][mdn]
//!  - [ECMAScript specification][spec]
//!
//! [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Assignment_Operators#Assignment
//! [spec]: https://tc39.es/ecma262/#sec-assignment-operators

mod arrow_function;
mod async_arrow_function;
mod conditional;
mod exponentiation;
mod r#yield;

use crate::{
    Error,
    lexer::{Error as LexError, InputElement, TokenKind},
    parser::{
        AllowAwait, AllowIn, AllowYield, Cursor, OrAbrupt, ParseResult, TokenParser,
        expression::{
            FormalParameterListOrExpression,
            assignment::{
                arrow_function::{ArrowFunction, ConciseBody},
                async_arrow_function::AsyncArrowFunction,
                conditional::ConditionalExpression,
                r#yield::YieldExpression,
            },
            is_one_token,
            primary::PrimaryExpression,
        },
        name_in_lexically_declared_names, refuse_names_reserved_in_strict,
    },
    source::ReadChar,
};
use boa_ast::{
    Expression, Keyword, Punctuator, Span, Spanned,
    expression::operator::assign::{Assign, AssignOp, AssignTarget},
    operations::{ContainsSymbol, bound_names, contains, lexically_declared_names},
};
use boa_interner::{Interner, Sym};

pub(super) use exponentiation::ExponentiationExpression;

/// Assignment expression parsing.
///
/// This can be one of the following:
///
///  - [`ConditionalExpression`](../conditional_operator/struct.ConditionalExpression.html)
///  - `YieldExpression`
///  - [`ArrowFunction`](../../function/arrow_function/struct.ArrowFunction.html)
///  - `AsyncArrowFunction`
///  - [`LeftHandSideExpression`][lhs] `=` `AssignmentExpression`
///  - [`LeftHandSideExpression`][lhs] `AssignmentOperator` `AssignmentExpression`
///
/// More information:
///  - [MDN documentation][mdn]
///  - [ECMAScript specification][spec]
///
/// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Assignment_Operators#Assignment
/// [spec]: https://tc39.es/ecma262/#prod-AssignmentExpression
/// [lhs]: ../lhs_expression/struct.LeftHandSideExpression.html
#[derive(Debug, Clone, Copy)]
pub(in crate::parser) struct AssignmentExpression {
    allow_in: AllowIn,
    allow_yield: AllowYield,
    allow_await: AllowAwait,
}

impl AssignmentExpression {
    /// Creates a new `AssignmentExpression` parser.
    pub(in crate::parser) fn new<I, Y, A>(allow_in: I, allow_yield: Y, allow_await: A) -> Self
    where
        I: Into<AllowIn>,
        Y: Into<AllowYield>,
        A: Into<AllowAwait>,
    {
        Self {
            allow_in: allow_in.into(),
            allow_yield: allow_yield.into(),
            allow_await: allow_await.into(),
        }
    }
}

impl<R> TokenParser<R> for AssignmentExpression
where
    R: ReadChar,
{
    type Output = Expression;

    fn parse(self, cursor: &mut Cursor<R>, interner: &mut Interner) -> ParseResult<Expression> {
        cursor.nested(|cursor| self.parse_nested(cursor, interner))
    }
}

impl AssignmentExpression {
    fn parse_nested<R: ReadChar>(
        self,
        cursor: &mut Cursor<R>,
        interner: &mut Interner,
    ) -> ParseResult<Expression> {
        cursor.set_goal(InputElement::RegExp);

        // How often `await` had been read as a name, if this starts with `async(`: the call can
        // turn out to be the head of an async arrow function.
        let mut async_call = None;

        match cursor.peek(0, interner).or_abrupt()?.kind() {
            // [+Yield]YieldExpression[?In, ?Await]
            TokenKind::Keyword((Keyword::Yield, _)) if self.allow_yield.0 => {
                return YieldExpression::new(self.allow_in, self.allow_await)
                    .parse(cursor, interner);
            }
            // ArrowFunction[?In, ?Yield, ?Await] -> ArrowParameters[?Yield, ?Await] -> BindingIdentifier[?Yield, ?Await]
            TokenKind::IdentifierName(_)
            | TokenKind::Keyword((
                Keyword::Yield | Keyword::Await | Keyword::Of | Keyword::Let,
                _,
            )) => {
                cursor.set_goal(InputElement::Div);

                // Because we already peeked the identifier token, there may be a line terminator before the identifier token.
                // In that case we have to skip an additional token on the next peek.
                let skip_n = if cursor.peek_is_line_terminator(0, interner).or_abrupt()? {
                    2
                } else {
                    1
                };
                if let Some(tok) = cursor.peek_no_skip_line_term(skip_n, interner)?
                    && tok.kind() == &TokenKind::Punctuator(Punctuator::Arrow)
                {
                    return ArrowFunction::new(self.allow_in, self.allow_yield, self.allow_await)
                        .parse(cursor, interner)
                        .map(Expression::ArrowFunction);
                }
            }
            //  AsyncArrowFunction[?In, ?Yield, ?Await]
            TokenKind::Keyword((Keyword::Async, escaped)) => {
                let escaped = *escaped;
                // After the name `async`, a `/` is a division.
                cursor.set_goal(InputElement::Div);

                let skip_n = if cursor.peek_is_line_terminator(0, interner).or_abrupt()? {
                    2
                } else {
                    1
                };
                let next = cursor.peek(1, interner)?.map(|token| token.kind().clone());
                if !cursor
                    .peek_is_line_terminator(skip_n, interner)?
                    .unwrap_or(false)
                {
                    let is_async_arrow = match next {
                        // `async => a` is an arrow function with the parameter `async`.
                        Some(TokenKind::Punctuator(Punctuator::Arrow)) => {
                            return ArrowFunction::new(
                                self.allow_in,
                                self.allow_yield,
                                self.allow_await,
                            )
                            .parse(cursor, interner)
                            .map(Expression::ArrowFunction);
                        }
                        Some(TokenKind::Punctuator(Punctuator::OpenParen)) if !escaped => {
                            // A call or the head of an arrow function: `=>` after `)` tells.
                            async_call = Some(cursor.await_names());
                            false
                        }
                        Some(
                            TokenKind::IdentifierName(_)
                            | TokenKind::Keyword((
                                Keyword::Yield
                                | Keyword::Await
                                | Keyword::Of
                                | Keyword::Async
                                | Keyword::Let,
                                _,
                            )),
                        ) if !escaped => cursor.peek(2, interner)?.is_some_and(|token| {
                            token.kind() == &TokenKind::Punctuator(Punctuator::Arrow)
                        }),
                        _ => false,
                    };
                    if is_async_arrow {
                        return Ok(AsyncArrowFunction::new(self.allow_in, self.allow_yield)
                            .parse(cursor, interner)?
                            .into());
                    }
                }
            }
            _ => {}
        }

        cursor.set_goal(InputElement::Div);

        // The punctuators that end an expression.
        if is_one_token(cursor, interner, |next| {
            matches!(
                next,
                Punctuator::Comma
                    | Punctuator::CloseParen
                    | Punctuator::CloseBracket
                    | Punctuator::CloseBlock
                    | Punctuator::Semicolon
                    | Punctuator::Colon
            )
        })? {
            return PrimaryExpression::new(self.allow_yield, self.allow_await)
                .parse(cursor, interner)?
                .try_into_expression();
        }

        let peek_token = cursor.peek(0, interner).or_abrupt()?;
        let position = peek_token.span().start();
        let start_linear_span = peek_token.linear_span();
        let lhs = ConditionalExpression::new(self.allow_in, self.allow_yield, self.allow_await)
            .parse(cursor, interner)?;

        // If the left hand side is a parameter list, we must parse an arrow function.
        let lhs = match lhs {
            FormalParameterListOrExpression::FormalParameterList {
                fpl: parameters, ..
            } => {
                cursor.peek_expect_no_lineterminator(0, "arrow function", interner)?;

                cursor.expect(
                    TokenKind::Punctuator(Punctuator::Arrow),
                    "arrow function",
                    interner,
                )?;
                let arrow = cursor.arrow();
                cursor.set_arrow(true);
                let body = ConciseBody::new(self.allow_in).parse(cursor, interner)?;
                cursor.set_arrow(arrow);

                // Early Error: ArrowFormalParameters are UniqueFormalParameters.
                if parameters.has_duplicates() {
                    return Err(Error::lex(LexError::Syntax(
                        "Duplicate parameter name not allowed in this context".into(),
                        position,
                    )));
                }

                // Early Error: It is a Syntax Error if ArrowParameters Contains YieldExpression is true.
                if contains(&parameters, ContainsSymbol::YieldExpression) {
                    return Err(Error::lex(LexError::Syntax(
                        "Yield expression not allowed in this context".into(),
                        position,
                    )));
                }

                // Early Error: It is a Syntax Error if ArrowParameters Contains AwaitExpression is true.
                if contains(&parameters, ContainsSymbol::AwaitExpression) {
                    return Err(Error::lex(LexError::Syntax(
                        "Await expression not allowed in this context".into(),
                        position,
                    )));
                }

                // Early Error: It is a Syntax Error if ConciseBodyContainsUseStrict of ConciseBody is true
                // and IsSimpleParameterList of ArrowParameters is false.
                if body.strict() && !parameters.is_simple() {
                    return Err(Error::lex(LexError::Syntax(
                        "Illegal 'use strict' directive in function with non-simple parameter list"
                            .into(),
                        position,
                    )));
                }

                refuse_names_reserved_in_strict(
                    &bound_names(&parameters),
                    body.strict(),
                    position,
                )?;

                // It is a Syntax Error if any element of the BoundNames of ArrowParameters
                // also occurs in the LexicallyDeclaredNames of ConciseBody.
                // https://tc39.es/ecma262/#sec-arrow-function-definitions-static-semantics-early-errors
                name_in_lexically_declared_names(
                    &bound_names(&parameters),
                    &lexically_declared_names(&body),
                    position,
                    interner,
                )?;

                let linear_pos_end = body.linear_pos_end();
                let linear_span = start_linear_span.union(linear_pos_end);

                let body_span_end = body.span().end();
                return Ok(boa_ast::function::ArrowFunction::new(
                    None,
                    parameters,
                    body,
                    linear_span,
                    Span::new(position, body_span_end),
                )
                .into());
            }
            FormalParameterListOrExpression::Expression(expression) => expression,
        };

        if let Some(await_names) = async_call
            && let Expression::Call(call) = &lhs
            && matches!(call.function(), Expression::Identifier(name) if name.sym() == Sym::ASYNC)
            && cursor
                .peek(0, interner)?
                .is_some_and(|token| token.kind() == &TokenKind::Punctuator(Punctuator::Arrow))
        {
            return async_arrow_function::from_call(
                self.allow_in,
                call,
                start_linear_span,
                await_names,
                cursor,
                interner,
            )
            .map(Into::into);
        }
        let mut lhs = lhs;

        // Review if we are trying to assign to an invalid left hand side expression.
        if let Some(tok) = cursor.peek(0, interner)?
            && let TokenKind::Punctuator(punctuator) = *tok.kind()
        {
            let operator_start = tok.span().start();
            match punctuator {
                Punctuator::Assign => {
                    cursor.advance(interner);
                    cursor.set_goal(InputElement::RegExp);

                    let lhs_name = if let Expression::Identifier(ident) = lhs {
                        Some(ident)
                    } else {
                        None
                    };

                    let parenthesized = AssignTarget::is_parenthesized(&lhs);
                    let target = match lhs.flatten() {
                        // For old web code: it throws when it runs.
                        Expression::Call(call) if !cursor.strict() => {
                            Some(AssignTarget::Call(call.clone()))
                        }
                        _ => AssignTarget::from_expression(lhs, cursor.strict()),
                    };
                    if let Some(target) = target {
                        let mut expr = self.parse(cursor, interner)?;
                        if let Some(ident) = lhs_name {
                            expr.set_anonymous_function_definition_name(&ident);
                        }
                        lhs = Assign::new(AssignOp::Assign, target, expr)
                            .with_parenthesized_target(parenthesized)
                            .into();
                    } else {
                        return Err(Error::lex(LexError::Syntax(
                            "Invalid left-hand side in assignment".into(),
                            operator_start,
                        )));
                    }
                }
                p if p.as_assign_op().is_some() => {
                    cursor.advance(interner);
                    let assignop = p.as_assign_op().expect("assignop disappeared");
                    let target = match lhs.flatten() {
                        // As with `=`; the logical assignments came later, so no old code has them.
                        Expression::Call(call)
                            if !cursor.strict()
                                && !matches!(
                                    assignop,
                                    AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce
                                ) =>
                        {
                            Some(AssignTarget::Call(call.clone()))
                        }
                        _ => AssignTarget::from_expression_simple(lhs, cursor.strict()),
                    };
                    if let Some(target) = target
                    {

                        let mut rhs = self.parse(cursor, interner)?;
                        if (assignop == AssignOp::BoolAnd
                            || assignop == AssignOp::BoolOr
                            || assignop == AssignOp::Coalesce)
                            && let AssignTarget::Identifier(ident) = target
                        {
                            rhs.set_anonymous_function_definition_name(&ident);
                        }
                        lhs = Assign::new(assignop, target, rhs).into();
                    } else {
                        return Err(Error::lex(LexError::Syntax(
                            "Invalid left-hand side in assignment".into(),
                            operator_start,
                        )));
                    }
                }
                _ => {}
            }
        }

        Ok(lhs)
    }
}
