use crate::{
    bytecompiler::{BindingKind, ByteCompiler, Label, Register},
    vm::opcode::RegisterOperand,
};
use boa_ast::{
    Expression,
    expression::literal::LiteralKind,
    expression::operator::{
        Assign, Binary, BinaryInPrivate, Update,
        assign::AssignTarget,
        binary::{ArithmeticOp, BinaryOp, BitwiseOp, LogicalOp, RelationalOp},
    },
    visitor::{VisitWith, Visitor},
};
use std::ops::ControlFlow;

/// Whether evaluating `expr` can assign to a variable: an assignment or `++`/`--` anywhere in it
/// (functions inside it are looked into too, which only makes the answer more cautious).
pub(in crate::bytecompiler) fn may_assign(expr: &Expression) -> bool {
    struct Finder;

    impl<'ast> Visitor<'ast> for Finder {
        type BreakTy = ();

        fn visit_assign(&mut self, _: &'ast Assign) -> ControlFlow<()> {
            ControlFlow::Break(())
        }

        fn visit_update(&mut self, _: &'ast Update) -> ControlFlow<()> {
            ControlFlow::Break(())
        }
    }

    expr.visit_with(&mut Finder).is_break()
}

/// The bits of `expr` if it is a whole number that is written there, so that an instruction can hold it.
fn whole_number(expr: &Expression) -> Option<u32> {
    match expr {
        Expression::Literal(literal) => match literal.kind() {
            LiteralKind::Int(value) => Some(value.cast_unsigned()),
            _ => None,
        },
        _ => None,
    }
}

impl ByteCompiler<'_> {
    /// Like [`compile_expr_operand`](Self::compile_expr_operand), for an operand that is evaluated
    /// before `later`: a local variable is read into a register of its own when `later` can assign,
    /// because the operand is the value that the variable had when it was evaluated (`a + (a = 5)`
    /// adds the old `a`), and the register of a local variable would show the new one.
    pub(crate) fn compile_expr_operand_before(
        &mut self,
        expr: &Expression,
        later: &Expression,
        inner_fn: impl FnOnce(&mut Self, RegisterOperand),
    ) {
        let has_register = match expr {
            Expression::Identifier(_) => true,
            Expression::PropertyAccess(access) => self.element_register(access).is_some(),
            _ => false,
        };
        if has_register && may_assign(later) {
            let reg = self.register_allocator.alloc();
            self.compile_expr(expr, &reg);
            inner_fn(self, reg.variable());
            self.register_allocator.dealloc(reg);
        } else {
            self.compile_expr_operand(expr, inner_fn);
        }
    }

    /// TRIAL (#561): `x >>> n | x << 32 - n`, in either order, as one instruction, if `x` lives in a register. The first
    /// `x` may be an assignment to it, `(x = ...) >>> n | x << 32 - n`. `false` if it is something else: nothing was done.
    fn compile_rotation(&mut self, binary: &Binary, dst: &Register) -> bool {
        let BinaryOp::Bitwise(BitwiseOp::Or) = binary.op() else {
            return false;
        };
        let (Expression::Binary(first), Expression::Binary(second)) =
            (binary.lhs().flatten(), binary.rhs().flatten())
        else {
            return false;
        };
        let (right, left, written) = match (first.op(), second.op()) {
            (BinaryOp::Bitwise(BitwiseOp::UShr), BinaryOp::Bitwise(BitwiseOp::Shl)) => {
                (first, second, 0)
            }
            (BinaryOp::Bitwise(BitwiseOp::Shl), BinaryOp::Bitwise(BitwiseOp::UShr)) => {
                (second, first, 256)
            }
            _ => return false,
        };
        let (Some(right), Some(left)) = (whole_number(right.rhs()), whole_number(left.rhs()))
        else {
            return false;
        };
        if right.wrapping_add(left) & 31 != 0 {
            return false;
        }
        let Expression::Identifier(name) = second.lhs().flatten() else {
            return false;
        };
        let assigned = match first.lhs().flatten() {
            Expression::Identifier(same) if same.sym() == name.sym() => None,
            Expression::Assign(assign) => match assign.lhs() {
                AssignTarget::Identifier(same) if same.sym() == name.sym() => Some(assign),
                _ => return false,
            },
            _ => return false,
        };
        let resolved = self.resolve_identifier_expect(*name);
        let binding = self.lexical_scope.get_identifier_reference(resolved);
        if !matches!(self.get_binding(&binding), BindingKind::Local(Some(_))) {
            return false;
        }
        if assigned.is_some() {
            self.compile_expr_for_side_effects(first.lhs().flatten());
        }
        self.compile_expr_operand(second.lhs().flatten(), |self_, value| {
            self_.bytecode.emit_rotate_right_int(
                dst.variable(),
                value,
                (right & 31) | written,
            );
        });
        true
    }

    pub(crate) fn compile_binary(&mut self, binary: &Binary, dst: &Register) {
        if self.compile_rotation(binary, dst) {
            return;
        }
        match binary.op() {
            BinaryOp::Arithmetic(op) => {
                self.compile_expr_operand_before(binary.lhs(), binary.rhs(), |self_, lhs| {
                    self_.compile_binary_arithmetic(op, binary.rhs(), dst, lhs);
                });
            }
            BinaryOp::Bitwise(op) => {
                self.compile_expr_operand_before(binary.lhs(), binary.rhs(), |self_, lhs| {
                    self_.compile_binary_bitwise(op, binary.rhs(), dst, lhs);
                });
            }
            BinaryOp::Relational(op) => {
                self.compile_expr_operand_before(binary.lhs(), binary.rhs(), |self_, lhs| {
                    self_.compile_binary_relational(op, binary.rhs(), dst, lhs);
                });
            }
            BinaryOp::Logical(op) => {
                self.compile_expr(binary.lhs(), dst);
                let exit = self.next_opcode_location();
                match op {
                    LogicalOp::And => self
                        .bytecode
                        .emit_logical_and(Self::DUMMY_ADDRESS, dst.variable()),
                    LogicalOp::Or => self
                        .bytecode
                        .emit_logical_or(Self::DUMMY_ADDRESS, dst.variable()),
                    LogicalOp::Coalesce => self
                        .bytecode
                        .emit_coalesce(Self::DUMMY_ADDRESS, dst.variable()),
                }
                self.compile_expr(binary.rhs(), dst);
                self.patch_jump(Label { index: exit });
            }
            BinaryOp::Comma => {
                // Evaluate LHS for side effects (a literal has none), then RHS is the result.
                self.compile_expr_for_side_effects(binary.lhs());
                self.compile_expr(binary.rhs(), dst);
            }
        }
    }

    /// Compiles an operation on `lhs`, which is evaluated, and `rhs`. The result is written last.
    pub(in crate::bytecompiler) fn compile_binary_operation(
        &mut self,
        op: BinaryOp,
        rhs: &Expression,
        dst: &Register,
        lhs: RegisterOperand,
    ) {
        match op {
            BinaryOp::Arithmetic(op) => self.compile_binary_arithmetic(op, rhs, dst, lhs),
            BinaryOp::Bitwise(op) => self.compile_binary_bitwise(op, rhs, dst, lhs),
            BinaryOp::Relational(op) => self.compile_binary_relational(op, rhs, dst, lhs),
            BinaryOp::Logical(_) | BinaryOp::Comma => unreachable!("has no two operands"),
        }
    }

    fn compile_binary_arithmetic(
        &mut self,
        op: ArithmeticOp,
        rhs_expr: &Expression,
        dst: &Register,
        lhs: RegisterOperand,
    ) {
        if let Some(rhs) = whole_number(rhs_expr) {
            let (bytecode, dst) = (&mut self.bytecode, dst.variable());
            match op {
                ArithmeticOp::Add => return bytecode.emit_add_int(dst, lhs, rhs),
                ArithmeticOp::Sub => return bytecode.emit_sub_int(dst, lhs, rhs),
                _ => {}
            }
        }
        self.compile_expr_operand(rhs_expr, |self_, rhs| {
            let bytecode = &mut self_.bytecode;
            match op {
                ArithmeticOp::Add => bytecode.emit_add(dst.variable(), lhs, rhs),
                ArithmeticOp::Sub => bytecode.emit_sub(dst.variable(), lhs, rhs),
                ArithmeticOp::Div => bytecode.emit_div(dst.variable(), lhs, rhs),
                ArithmeticOp::Mul => bytecode.emit_mul(dst.variable(), lhs, rhs),
                ArithmeticOp::Exp => bytecode.emit_pow(dst.variable(), lhs, rhs),
                ArithmeticOp::Mod => bytecode.emit_mod(dst.variable(), lhs, rhs),
            }
        });
    }

    fn compile_binary_bitwise(
        &mut self,
        op: BitwiseOp,
        rhs_expr: &Expression,
        dst: &Register,
        lhs: RegisterOperand,
    ) {
        if let Some(rhs) = whole_number(rhs_expr) {
            let (bytecode, dst) = (&mut self.bytecode, dst.variable());
            match op {
                BitwiseOp::And => return bytecode.emit_bit_and_int(dst, lhs, rhs),
                BitwiseOp::Shl => return bytecode.emit_shift_left_int(dst, lhs, rhs),
                BitwiseOp::Shr => return bytecode.emit_shift_right_int(dst, lhs, rhs),
                BitwiseOp::UShr => return bytecode.emit_unsigned_shift_right_int(dst, lhs, rhs),
                _ => {}
            }
        }
        self.compile_expr_operand(rhs_expr, |self_, rhs| {
            let bytecode = &mut self_.bytecode;
            match op {
                BitwiseOp::And => bytecode.emit_bit_and(dst.variable(), lhs, rhs),
                BitwiseOp::Or => bytecode.emit_bit_or(dst.variable(), lhs, rhs),
                BitwiseOp::Xor => bytecode.emit_bit_xor(dst.variable(), lhs, rhs),
                BitwiseOp::Shl => {
                    bytecode.emit_shift_left(dst.variable(), lhs, rhs);
                }
                BitwiseOp::Shr => {
                    bytecode.emit_shift_right(dst.variable(), lhs, rhs);
                }
                BitwiseOp::UShr => {
                    bytecode.emit_unsigned_shift_right(dst.variable(), lhs, rhs);
                }
            }
        });
    }

    fn compile_binary_relational(
        &mut self,
        op: RelationalOp,
        rhs_expr: &Expression,
        dst: &Register,
        lhs: RegisterOperand,
    ) {
        self.compile_expr_operand(rhs_expr, |self_, rhs| {
            let bytecode = &mut self_.bytecode;
            match op {
                RelationalOp::Equal => bytecode.emit_eq(dst.variable(), lhs, rhs),
                RelationalOp::NotEqual => {
                    bytecode.emit_not_eq(dst.variable(), lhs, rhs);
                }
                RelationalOp::StrictEqual => {
                    bytecode.emit_strict_eq(dst.variable(), lhs, rhs);
                }
                RelationalOp::StrictNotEqual => {
                    bytecode.emit_strict_not_eq(dst.variable(), lhs, rhs);
                }
                RelationalOp::GreaterThan => {
                    bytecode.emit_greater_than(dst.variable(), lhs, rhs);
                }
                RelationalOp::GreaterThanOrEqual => {
                    bytecode.emit_greater_than_or_eq(dst.variable(), lhs, rhs);
                }
                RelationalOp::LessThan => {
                    bytecode.emit_less_than(dst.variable(), lhs, rhs);
                }
                RelationalOp::LessThanOrEqual => {
                    bytecode.emit_less_than_or_eq(dst.variable(), lhs, rhs);
                }
                RelationalOp::In => bytecode.emit_in(dst.variable(), lhs, rhs),
                RelationalOp::InstanceOf => {
                    bytecode.emit_instance_of(dst.variable(), lhs, rhs);
                }
            }
        });
    }

    pub(crate) fn compile_binary_in_private(&mut self, binary: &BinaryInPrivate, dst: &Register) {
        let index = self.get_or_insert_private_name(*binary.lhs());
        self.compile_expr(binary.rhs(), dst);
        self.bytecode
            .emit_in_private(dst.variable(), index.into(), dst.variable());
    }
}
