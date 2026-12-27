//! Calls of functions that only apply one operator to their arguments, without a frame.
//!
//! Obfuscated scripts write `a + b` as a call of `function(a, b) { return a + b }`, or of one
//! function that picks the operator by a `switch` over its first argument. The compiler notes such
//! a body ([`OperatorBody::of`]), and a call whose operands are Numbers computes the value from the
//! arguments on the stack. Between Numbers an operator runs no script and cannot throw, so no
//! script can tell the difference. Every other call pushes a frame as before.

use boa_ast::{
    Expression, Statement, StatementListItem,
    declaration::Binding,
    expression::{
        literal::LiteralKind,
        operator::binary::{ArithmeticOp, BinaryOp, BitwiseOp, RelationalOp},
    },
    function::{FormalParameterList, FunctionBody},
};
use boa_interner::Sym;

use crate::{Context, JsResult, JsValue};

#[cfg(test)]
thread_local! {
    /// How many calls on this thread needed no frame.
    pub(crate) static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `return a op b`, where `a` and `b` are parameters.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Operation {
    operator: BinaryOp,
    /// The positions of the two parameters.
    lhs: u32,
    rhs: u32,
}

/// The body of a function that only applies one operator.
#[derive(Debug, Clone)]
pub(crate) enum OperatorBody {
    /// `return a op b`
    Return(Operation),
    /// `switch (s) { case 1: return a op b; case 2: return c op d; }`, without a `default`.
    Switch {
        /// The position of the parameter `s`.
        selector: u32,
        /// The number of each case, in the order of the source.
        cases: Box<[(f64, Operation)]>,
    },
}

impl OperatorBody {
    /// The body of an ordinary function (not a generator, not async), if it is of this kind.
    pub(crate) fn of(parameters: &FormalParameterList, body: &FunctionBody) -> Option<Box<Self>> {
        // No defaults, patterns or rest: each parameter is its argument and nothing runs before
        // the body.
        if !parameters.is_simple() {
            return None;
        }
        let [StatementListItem::Statement(statement)] = body.statements() else {
            return None;
        };
        let body = match statement.as_ref() {
            Statement::Return(_) => Self::Return(Operation::of(parameters, statement)?),
            Statement::Switch(switch) => {
                let selector = position(parameters, switch.val())?;
                let mut cases = Vec::with_capacity(switch.cases().len());
                for case in switch.cases() {
                    // A `default` has no condition.
                    let Expression::Literal(literal) = case.condition()?.flatten() else {
                        return None;
                    };
                    let number = match literal.kind() {
                        LiteralKind::Int(number) => f64::from(*number),
                        LiteralKind::Num(number) => *number,
                        _ => return None,
                    };
                    let [StatementListItem::Statement(statement)] = case.body().statements() else {
                        return None;
                    };
                    cases.push((number, Operation::of(parameters, statement)?));
                }
                Self::Switch {
                    selector,
                    cases: cases.into_boxed_slice(),
                }
            }
            _ => return None,
        };
        Some(Box::new(body))
    }

    /// The value of a call with these arguments, or `None` if the call needs a frame: an operand
    /// or the selector is not a Number (or is not there), or no case has the selector's number.
    #[inline]
    pub(crate) fn value(
        &self,
        argument_count: usize,
        context: &mut Context,
    ) -> JsResult<Option<JsValue>> {
        let (_, arguments) = context.vm.stack.this_and_arguments(argument_count);
        let number = |position: u32| {
            arguments
                .get(position as usize)
                .filter(|value| value.is_number())
        };
        let operation = match self {
            Self::Return(operation) => operation,
            Self::Switch { selector, cases } => {
                let Some(selector) = number(*selector).and_then(JsValue::as_number) else {
                    return Ok(None);
                };
                #[allow(clippy::float_cmp, reason = "this is `===` of two Numbers")]
                let Some((_, operation)) = cases.iter().find(|(case, _)| *case == selector) else {
                    return Ok(None);
                };
                operation
            }
        };
        let (Some(x), Some(y)) = (number(operation.lhs), number(operation.rhs)) else {
            return Ok(None);
        };
        // Copies of two Numbers end the borrow of the stack.
        let (x, y) = (x.clone(), y.clone());
        #[cfg(test)]
        TAKEN.set(TAKEN.get() + 1);
        operation.apply(&x, &y, context).map(Some)
    }
}

impl Operation {
    /// `statement` as `return a op b`.
    fn of(parameters: &FormalParameterList, statement: &Statement) -> Option<Self> {
        let Statement::Return(statement) = statement else {
            return None;
        };
        let Expression::Binary(binary) = statement.target()?.flatten() else {
            return None;
        };
        let operator = binary.op();
        match operator {
            BinaryOp::Arithmetic(_) | BinaryOp::Bitwise(_) => {}
            // `in` and `instanceof` throw for a Number.
            BinaryOp::Relational(RelationalOp::In | RelationalOp::InstanceOf)
            | BinaryOp::Logical(_)
            | BinaryOp::Comma => return None,
            BinaryOp::Relational(_) => {}
        }
        Some(Self {
            operator,
            lhs: position(parameters, binary.lhs())?,
            rhs: position(parameters, binary.rhs())?,
        })
    }

    /// The operator on two Numbers.
    fn apply(self, x: &JsValue, y: &JsValue, context: &mut Context) -> JsResult<JsValue> {
        Ok(match self.operator {
            BinaryOp::Arithmetic(operator) => match operator {
                ArithmeticOp::Add => x.add(y, context)?,
                ArithmeticOp::Sub => x.sub(y, context)?,
                ArithmeticOp::Mul => x.mul(y, context)?,
                ArithmeticOp::Div => x.div(y, context)?,
                ArithmeticOp::Mod => x.rem(y, context)?,
                ArithmeticOp::Exp => x.pow(y, context)?,
            },
            BinaryOp::Bitwise(operator) => match operator {
                BitwiseOp::And => x.bitand(y, context)?,
                BitwiseOp::Or => x.bitor(y, context)?,
                BitwiseOp::Xor => x.bitxor(y, context)?,
                BitwiseOp::Shl => x.shl(y, context)?,
                BitwiseOp::Shr => x.shr(y, context)?,
                BitwiseOp::UShr => x.ushr(y, context)?,
            },
            BinaryOp::Relational(operator) => JsValue::from(match operator {
                RelationalOp::Equal => x.equals(y, context)?,
                RelationalOp::NotEqual => !x.equals(y, context)?,
                RelationalOp::StrictEqual => x.strict_equals(y),
                RelationalOp::StrictNotEqual => !x.strict_equals(y),
                RelationalOp::LessThan => x.lt(y, context)?,
                RelationalOp::LessThanOrEqual => x.le(y, context)?,
                RelationalOp::GreaterThan => x.gt(y, context)?,
                RelationalOp::GreaterThanOrEqual => x.ge(y, context)?,
                RelationalOp::In | RelationalOp::InstanceOf => {
                    unreachable!("`of` leaves them out")
                }
            }),
            BinaryOp::Logical(_) | BinaryOp::Comma => unreachable!("`of` leaves them out"),
        })
    }
}

/// The position of the parameter that `expression` names. The last one, if a name is there twice.
fn position(parameters: &FormalParameterList, expression: &Expression) -> Option<u32> {
    let Expression::Identifier(identifier) = expression.flatten() else {
        return None;
    };
    let name: Sym = identifier.sym();
    let position = parameters.as_ref().iter().rposition(|parameter| {
        matches!(parameter.variable().binding(), Binding::Identifier(id) if id.sym() == name)
    })?;
    u32::try_from(position).ok()
}
