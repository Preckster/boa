//! Expression parsing.
//!
//! More information:
//!  - [MDN documentation][mdn]
//!  - [ECMAScript specification][spec]
//!
//! [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators
//! [spec]: https://tc39.es/ecma262/#sec-ecmascript-language-expressions

mod assignment;
mod fpl_or_exp;
mod identifiers;
mod left_hand_side;
mod primary;
mod unary;
mod update;

pub(in crate::parser) mod await_expr;

#[cfg(test)]
mod tests;

use crate::{
    Error,
    lexer::{InputElement, Token, TokenKind},
    parser::{
        AllowAwait, AllowIn, AllowYield, Cursor, OrAbrupt, ParseResult, TokenParser,
        expression::assignment::ExponentiationExpression,
    },
    source::ReadChar,
};
use boa_ast::{
    self as ast, Keyword, Position, Punctuator, Spanned,
    expression::{
        Identifier,
        operator::{
            Binary, BinaryInPrivate,
            binary::{BinaryOp, LogicalOp},
        },
    },
    function::PrivateName,
};
use boa_interner::{Interner, Sym};

pub(super) use self::{assignment::AssignmentExpression, primary::Initializer};
pub(in crate::parser) use {
    fpl_or_exp::FormalParameterListOrExpression,
    identifiers::{BindingIdentifier, LabelIdentifier},
    left_hand_side::LeftHandSideExpression,
    primary::object_initializer::{
        AsyncGeneratorMethod, AsyncMethod, GeneratorMethod, PropertyName,
    },
};

/// Expression parsing.
///
/// More information:
///  - [MDN documentation][mdn]
///  - [ECMAScript specification][spec]
///
/// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators
/// [spec]: https://tc39.es/ecma262/#prod-Expression
#[derive(Debug, Clone, Copy)]
pub(super) struct Expression {
    allow_in: AllowIn,
    allow_yield: AllowYield,
    allow_await: AllowAwait,
}

impl Expression {
    /// Creates a new `Expression` parser.
    pub(super) fn new<I, Y, A>(allow_in: I, allow_yield: Y, allow_await: A) -> Self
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

impl<R> TokenParser<R> for Expression
where
    R: ReadChar,
{
    type Output = ast::Expression;

    fn parse(self, cursor: &mut Cursor<R>, interner: &mut Interner) -> ParseResult<Self::Output> {
        let assignment =
            AssignmentExpression::new(self.allow_in, self.allow_yield, self.allow_await);

        let first = assignment.parse(cursor, interner)?;

        // Hardly any expression is a list, and every level of nesting comes through here, so the
        // list has a function, and a frame, of its own.
        if goes_on(cursor, interner)? {
            parse_list(assignment, first, cursor, interner)
        } else {
            Ok(first)
        }
    }
}

/// How many items of a comma list make a chain from the left; a power of two.
const SHORT_LIST: usize = 32;

/// Whether a comma follows that is followed by one more expression.
fn goes_on<R: ReadChar>(cursor: &mut Cursor<R>, interner: &mut Interner) -> ParseResult<bool> {
    let comma = cursor
        .peek(0, interner)?
        .is_some_and(|token| token.kind() == &TokenKind::Punctuator(Punctuator::Comma));
    Ok(comma
        && !matches!(
            cursor.peek(1, interner).or_abrupt()?.kind(),
            TokenKind::Punctuator(Punctuator::CloseParen | Punctuator::Spread)
        ))
}

/// Parses what follows the first expression of a list (`a, b, c, …`, as minifiers write them).
///
/// A short list, which almost every list is, is a chain from the left. Nothing is allocated for it.
#[inline(never)]
fn parse_list<R: ReadChar>(
    assignment: AssignmentExpression,
    first: ast::Expression,
    cursor: &mut Cursor<R>,
    interner: &mut Interner,
) -> ParseResult<ast::Expression> {
    let mut chain = first;
    for _ in 1..SHORT_LIST {
        cursor.advance(interner);
        cursor.chain_link()?;
        let item = assignment.parse(cursor, interner)?;
        chain = Binary::new(BinaryOp::Comma, chain, item).into();
        if !goes_on(cursor, interner)? {
            return Ok(chain);
        }
    }
    parse_long_list(assignment, chain, cursor, interner)
}

/// Parses what follows the first [`SHORT_LIST`] items of a list.
///
/// The list becomes a balanced tree over the chain of those items, whose height grows with the
/// logarithm of the length. A comma is associative, and a tree as high as the list is long could not
/// be dropped. Each entry is a tree, its height and the number of items in it.
#[inline(never)]
fn parse_long_list<R: ReadChar>(
    assignment: AssignmentExpression,
    chain: ast::Expression,
    cursor: &mut Cursor<R>,
    interner: &mut Interner,
) -> ParseResult<ast::Expression> {
    let mut trees = vec![(chain, cursor.height(), SHORT_LIST)];
    while goes_on(cursor, interner)? {
        cursor.advance(interner);

        let deepest = cursor.start_measuring();
        let item = assignment.parse(cursor, interner);
        let height = cursor.end_measuring(deepest);
        trees.push((item?, height, 1));
        while let [.., (_, _, left), (_, _, right)] = trees.as_slice()
            && left == right
        {
            join_last_two(cursor, &mut trees)?;
        }
    }
    while trees.len() > 1 {
        join_last_two(cursor, &mut trees)?;
    }
    let (expression, ..) = trees.pop().expect("there is at least the chain");

    Ok(expression)
}

/// Puts the last two trees of a comma list under one comma.
fn join_last_two<R: ReadChar>(
    cursor: &mut Cursor<R>,
    trees: &mut Vec<(ast::Expression, usize, usize)>,
) -> ParseResult<()> {
    let (rhs, rhs_height, rhs_items) = trees.pop().expect("two trees");
    let (lhs, lhs_height, lhs_items) = trees.pop().expect("two trees");
    let height = lhs_height.max(rhs_height) + 1;
    cursor.built(height)?;
    let comma = Binary::new(BinaryOp::Comma, lhs, rhs).into();
    trees.push((comma, height, lhs_items + rhs_items));
    Ok(())
}

/// Parses a logical expression expression.
///
/// More information:
///  - [MDN documentation][mdn]
///  - [ECMAScript specification][spec]
///
/// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Logical_Operators
/// [spec]: https://tc39.es/ecma262/#prod-ShortCircuitExpression
#[derive(Debug, Clone, Copy)]
struct ShortCircuitExpression {
    allow_in: AllowIn,
    allow_yield: AllowYield,
    allow_await: AllowAwait,
    previous: PreviousExpr,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PreviousExpr {
    None,
    Logical,
    Coalesce,
}

impl ShortCircuitExpression {
    /// Creates a new `ShortCircuitExpression` parser.
    pub(super) fn new<I, Y, A>(allow_in: I, allow_yield: Y, allow_await: A) -> Self
    where
        I: Into<AllowIn>,
        Y: Into<AllowYield>,
        A: Into<AllowAwait>,
    {
        Self {
            allow_in: allow_in.into(),
            allow_yield: allow_yield.into(),
            allow_await: allow_await.into(),
            previous: PreviousExpr::None,
        }
    }

    fn with_previous<I, Y, A>(
        allow_in: I,
        allow_yield: Y,
        allow_await: A,
        previous: PreviousExpr,
    ) -> Self
    where
        I: Into<AllowIn>,
        Y: Into<AllowYield>,
        A: Into<AllowAwait>,
    {
        Self {
            allow_in: allow_in.into(),
            allow_yield: allow_yield.into(),
            allow_await: allow_await.into(),
            previous,
        }
    }
}

impl<R> TokenParser<R> for ShortCircuitExpression
where
    R: ReadChar,
{
    type Output = FormalParameterListOrExpression;

    fn parse(self, cursor: &mut Cursor<R>, interner: &mut Interner) -> ParseResult<Self::Output> {
        let current_node = BinaryExpression::new(self.allow_in, self.allow_yield, self.allow_await)
            .parse(cursor, interner)?;
        let FormalParameterListOrExpression::Expression(mut current_node) = current_node else {
            return Ok(current_node);
        };

        let mut previous = self.previous;

        while let Some(tok) = cursor.peek(0, interner)? {
            match tok.kind() {
                TokenKind::Punctuator(Punctuator::BoolAnd) => {
                    if previous == PreviousExpr::Coalesce {
                        return Err(Error::expected(
                            ["??".to_owned()],
                            tok.to_string(interner),
                            tok.span(),
                            "logical expression (cannot use '??' without parentheses within '||' or '&&')",
                        ));
                    }
                    cursor.advance(interner);
                    cursor.chain_link()?;
                    previous = PreviousExpr::Logical;
                    let rhs =
                        BinaryExpression::new(self.allow_in, self.allow_yield, self.allow_await)
                            .parse(cursor, interner)?
                            .try_into_expression()?;

                    current_node =
                        Binary::new(BinaryOp::Logical(LogicalOp::And), current_node, rhs).into();
                }
                TokenKind::Punctuator(Punctuator::BoolOr) => {
                    if previous == PreviousExpr::Coalesce {
                        return Err(Error::expected(
                            ["??".to_owned()],
                            tok.to_string(interner),
                            tok.span(),
                            "logical expression (cannot use '??' without parentheses within '||' or '&&')",
                        ));
                    }
                    cursor.advance(interner);
                    cursor.chain_link()?;
                    previous = PreviousExpr::Logical;
                    let rhs = cursor
                        .nested(|cursor| {
                            Self::with_previous(
                                self.allow_in,
                                self.allow_yield,
                                self.allow_await,
                                PreviousExpr::Logical,
                            )
                            .parse(cursor, interner)
                        })?
                        .try_into_expression()?;
                    current_node =
                        Binary::new(BinaryOp::Logical(LogicalOp::Or), current_node, rhs).into();
                }
                TokenKind::Punctuator(Punctuator::Coalesce) => {
                    if previous == PreviousExpr::Logical {
                        return Err(Error::expected(
                            ["&&".to_owned(), "||".to_owned()],
                            tok.to_string(interner),
                            tok.span(),
                            "cannot use '??' unparenthesized within '||' or '&&'",
                        ));
                    }
                    cursor.advance(interner);
                    cursor.chain_link()?;
                    previous = PreviousExpr::Coalesce;
                    let rhs =
                        BinaryExpression::new(self.allow_in, self.allow_yield, self.allow_await)
                            .parse(cursor, interner)?
                            .try_into_expression()?;
                    current_node =
                        Binary::new(BinaryOp::Logical(LogicalOp::Coalesce), current_node, rhs)
                            .into();
                }
                _ => break,
            }
        }
        Ok(current_node.into())
    }
}

/// How strongly an operator with two sides binds, from `|` to `*`. The names are those of the grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Precedence {
    BitwiseOr,
    BitwiseXor,
    BitwiseAnd,
    Equality,
    Relational,
    Shift,
    Additive,
    Multiplicative,
    /// What is on either side of the strongest of these operators.
    Operand,
}

impl Precedence {
    /// The precedence of `op`, or `None` if it is not an operator of these levels.
    const fn of(op: Punctuator) -> Option<Self> {
        Some(match op {
            Punctuator::Or => Self::BitwiseOr,
            Punctuator::Xor => Self::BitwiseXor,
            Punctuator::And => Self::BitwiseAnd,
            Punctuator::Eq | Punctuator::NotEq | Punctuator::StrictEq | Punctuator::StrictNotEq => {
                Self::Equality
            }
            Punctuator::LessThan
            | Punctuator::GreaterThan
            | Punctuator::LessThanOrEq
            | Punctuator::GreaterThanOrEq => Self::Relational,
            Punctuator::LeftSh | Punctuator::RightSh | Punctuator::URightSh => Self::Shift,
            Punctuator::Add | Punctuator::Sub => Self::Additive,
            Punctuator::Mul | Punctuator::Div | Punctuator::Mod => Self::Multiplicative,
            _ => return None,
        })
    }

    /// The next stronger precedence.
    const fn stronger(self) -> Self {
        match self {
            Self::BitwiseOr => Self::BitwiseXor,
            Self::BitwiseXor => Self::BitwiseAnd,
            Self::BitwiseAnd => Self::Equality,
            Self::Equality => Self::Relational,
            Self::Relational => Self::Shift,
            Self::Shift => Self::Additive,
            Self::Additive => Self::Multiplicative,
            Self::Multiplicative | Self::Operand => Self::Operand,
        }
    }
}

/// Parses the levels of the grammar from `BitwiseORExpression` down to `MultiplicativeExpression`,
/// which all are operands with left-associative operators between them.
///
/// The grammar has a production for each level, and a parser that follows it goes through all eight
/// for every operand, though most have no operator next to them. This is one loop instead
/// (precedence climbing): it reads an operand, then takes each operator that binds at least as
/// strongly as `weakest`, and reads the right side with a loop for stronger operators only.
///
/// More information:
///  - [ECMAScript specification][spec]
///
/// [spec]: https://tc39.es/ecma262/#prod-BitwiseORExpression
#[derive(Debug, Clone, Copy)]
struct BinaryExpression {
    allow_in: AllowIn,
    allow_yield: AllowYield,
    allow_await: AllowAwait,
    /// Operators that bind less strongly than this are left to the caller.
    weakest: Precedence,
}

impl BinaryExpression {
    /// Creates a parser for a whole `BitwiseORExpression`.
    fn new(allow_in: AllowIn, allow_yield: AllowYield, allow_await: AllowAwait) -> Self {
        Self {
            allow_in,
            allow_yield,
            allow_await,
            weakest: Precedence::BitwiseOr,
        }
    }

    /// Parses the right side of an operator of the precedence `of`.
    fn right_side<R: ReadChar>(
        self,
        of: Precedence,
        cursor: &mut Cursor<R>,
        interner: &mut Interner,
    ) -> ParseResult<ast::Expression> {
        Self {
            weakest: of.stronger(),
            ..self
        }
        .parse(cursor, interner)?
        .try_into_expression()
    }

    /// Parses `#name in ShiftExpression`, if that is what comes next.
    fn private_in<R: ReadChar>(
        self,
        cursor: &mut Cursor<R>,
        interner: &mut Interner,
    ) -> ParseResult<Option<ast::Expression>> {
        let token = cursor.peek(0, interner).or_abrupt()?;
        let TokenKind::PrivateIdentifier(identifier) = token.kind() else {
            return Ok(None);
        };
        let identifier = *identifier;
        let identifier_span = token.span();
        let token = cursor.peek(1, interner).or_abrupt()?;
        match token.kind() {
            TokenKind::Keyword((Keyword::In, true)) => Err(Error::general(
                "Keyword must not contain escaped characters",
                token.span().start(),
            )),
            TokenKind::Keyword((Keyword::In, false)) => {
                cursor.advance(interner);
                cursor.chain_link()?;
                cursor.advance(interner);
                cursor.chain_link()?;

                let rhs = self.right_side(Precedence::Relational, cursor, interner)?;
                let name = PrivateName::new(identifier, identifier_span);
                Ok(Some(BinaryInPrivate::new(name, rhs).into()))
            }
            _ => Ok(None),
        }
    }
}

impl<R> TokenParser<R> for BinaryExpression
where
    R: ReadChar,
{
    type Output = FormalParameterListOrExpression;

    fn parse(self, cursor: &mut Cursor<R>, interner: &mut Interner) -> ParseResult<Self::Output> {
        // The strongest operator that may come next. After an operator of one level the grammar goes on
        // at that level or a weaker one. The right side has taken all that are stronger, but for one
        // case: `#a in b` is a whole `RelationalExpression`, after which no shift or stronger operator
        // may come.
        let mut strongest = Precedence::Multiplicative;

        let private_in = if self.allow_in.0 && self.weakest <= Precedence::Relational {
            self.private_in(cursor, interner)?
        } else {
            None
        };
        let mut lhs = if let Some(private_in) = private_in {
            strongest = Precedence::Relational;
            private_in
        } else {
            cursor.set_goal(InputElement::Div);
            match ExponentiationExpression::new(self.allow_yield, self.allow_await)
                .parse(cursor, interner)?
            {
                FormalParameterListOrExpression::Expression(lhs) => lhs,
                parameters @ FormalParameterListOrExpression::FormalParameterList { .. } => {
                    return Ok(parameters);
                }
            }
        };

        while let Some(tok) = cursor.peek(0, interner)? {
            let (precedence, op) = match *tok.kind() {
                TokenKind::Punctuator(op) => (Precedence::of(op), op.as_binary_op()),
                // An `in` that may not be here (the head of a `for`) ends the expression, but not one
                // that is written with an escape sequence.
                TokenKind::Keyword((op @ (Keyword::InstanceOf | Keyword::In), escaped))
                    if escaped || op == Keyword::InstanceOf || self.allow_in.0 =>
                {
                    let in_reach = self.weakest <= Precedence::Relational
                        && Precedence::Relational <= strongest;
                    if escaped && in_reach {
                        return Err(Error::general(
                            "Keyword must not contain escaped characters",
                            tok.span().start(),
                        ));
                    }
                    (Some(Precedence::Relational), op.as_binary_op())
                }
                _ => break,
            };
            let Some(precedence) = precedence else {
                break;
            };
            if precedence < self.weakest || precedence > strongest {
                break;
            }

            cursor.advance(interner);
            cursor.chain_link()?;
            let rhs = self.right_side(precedence, cursor, interner)?;
            let op = op.expect("Could not get binary operation.");
            lhs = Binary::new(op, lhs, rhs).into();
            strongest = precedence;
        }

        Ok(lhs.into())
    }
}

/// Whether the next expression is a name or a literal, followed by a punctuator for which `ends` is true.
///
/// Most expressions are. The grammar has a dozen levels between an expression and its first token, and
/// each asks whether one of its operators comes next. If `ends` is false for all that these levels look
/// for, the caller can go to [`PrimaryExpression`](primary::PrimaryExpression) at once.
fn is_one_token<R: ReadChar>(
    cursor: &mut Cursor<R>,
    interner: &mut Interner,
    ends: impl Fn(Punctuator) -> bool,
) -> ParseResult<bool> {
    let strict = cursor.strict();
    match cursor.peek(0, interner)?.map(Token::kind) {
        // An error at this name comes before any error of the token after it.
        Some(TokenKind::IdentifierName((name, _)))
            if strict && name.is_strict_reserved_identifier() =>
        {
            return Ok(false);
        }
        Some(
            TokenKind::IdentifierName(_)
            | TokenKind::NumericLiteral(_)
            | TokenKind::StringLiteral(_)
            | TokenKind::BooleanLiteral(_)
            | TokenKind::NullLiteral(_),
        ) => {}
        _ => return Ok(false),
    }
    // After an operand a `/` is a division. The levels that are left out set the same goal.
    cursor.set_goal(InputElement::TemplateTail);
    Ok(cursor.peek(1, interner)?.is_some_and(
        |next| matches!(*next.kind(), TokenKind::Punctuator(punctuator) if ends(punctuator)),
    ))
}

/// Returns an error if `arguments` or `eval` are used as identifier in strict mode.
fn check_strict_arguments_or_eval(ident: Identifier, position: Position) -> ParseResult<()> {
    match ident.sym() {
        Sym::ARGUMENTS => Err(Error::general(
            "unexpected identifier `arguments` in strict mode",
            position,
        )),
        Sym::EVAL => Err(Error::general(
            "unexpected identifier `eval` in strict mode",
            position,
        )),
        _ => Ok(()),
    }
}
