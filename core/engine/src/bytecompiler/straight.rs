//! Expressions whose result nobody reads, and values that go straight into the register of their variable.
//!
//! This file belongs to the topic `straight-into-variables` of the Preckster fork of Boa (see `PRECK.md`). It is
//! not part of Boa 0.22.0.

use super::{
    BindingAccessOpcode, BindingKind, ByteCompiler, CallResultDest, Callable, Register, ToJsString,
    constant_text::is_constant, expression::may_assign,
};
use crate::vm::CallFrame;
use boa_ast::{
    Expression,
    expression::{
        Identifier,
        access::{PropertyAccess, PropertyAccessField, SimplePropertyAccess},
        operator::{
            Assign,
            assign::{AssignOp, AssignTarget},
            binary::{ArithmeticOp, BinaryOp, BitwiseOp, LogicalOp},
            unary::UnaryOp,
        },
    },
    scope::IdentifierReference,
};

/// How deep [`writes_last`] looks into conditions and commas.
const DEPTH: u32 = 16;

/// Whether the code of `expr` writes its result with its last instruction, and only if nothing was thrown.
///
/// Only then may the result go straight into the register of a variable: until the value is there, the
/// expression itself and a `catch` around it can still read the old one. An array literal, `a && b` or `-a` put
/// something into the register before they are done.
fn writes_last(expr: &Expression, depth: u32) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    match expr {
        Expression::Literal(_)
        | Expression::Identifier(_)
        | Expression::PropertyAccess(_)
        | Expression::Call(_)
        | Expression::New(_) => true,
        Expression::Parenthesized(inner) => writes_last(inner.expression(), depth),
        Expression::Binary(binary) => match binary.op() {
            BinaryOp::Arithmetic(_) | BinaryOp::Bitwise(_) | BinaryOp::Relational(_) => true,
            BinaryOp::Comma => writes_last(binary.rhs(), depth),
            BinaryOp::Logical(_) => false,
        },
        Expression::Conditional(conditional) => {
            writes_last(conditional.if_true(), depth) && writes_last(conditional.if_false(), depth)
        }
        _ => is_constant(expr),
    }
}

impl ByteCompiler<'_> {
    /// Compile an expression purely for its side effects, discarding the result.
    ///
    /// This avoids allocating a register and emitting a store for the result
    /// when it's not needed (e.g., expression statements, for-loop updates).
    pub(crate) fn compile_expr_for_side_effects(&mut self, expr: &Expression) {
        boa_ast::stack::with_room(|| self.compile_expr_for_side_effects_unchecked(expr));
    }

    /// `compile_expr_for_side_effects`, without the check against the stack.
    fn compile_expr_for_side_effects_unchecked(&mut self, expr: &Expression) {
        match expr {
            Expression::Call(call) => {
                self.call(Callable::Call(call), CallResultDest::Discard);
            }
            Expression::New(new) => {
                self.call(Callable::New(new), CallResultDest::Discard);
            }
            Expression::Update(update) => {
                let tmp = self.register_allocator.alloc();
                self.compile_update(update, &tmp, true);
                self.register_allocator.dealloc(tmp);
            }
            Expression::Parenthesized(parenthesized) => {
                self.compile_expr_for_side_effects(parenthesized.expression());
            }
            Expression::Assign(assign) if self.assign_straight(assign) => {}
            Expression::Unary(unary) if unary.op() == UnaryOp::Void => {
                self.compile_expr_for_side_effects(unary.target());
            }
            Expression::Conditional(conditional) => self.compile_if_else(
                conditional.condition(),
                |compiler| compiler.compile_expr_for_side_effects(conditional.if_true()),
                |compiler| compiler.compile_expr_for_side_effects(conditional.if_false()),
            ),
            Expression::Binary(binary) => match binary.op() {
                BinaryOp::Comma => {
                    self.compile_expr_for_side_effects(binary.lhs());
                    self.compile_expr_for_side_effects(binary.rhs());
                }
                BinaryOp::Logical(op) => {
                    let mut exit = Self::DUMMY_LABEL;
                    self.compile_expr_operand(binary.lhs(), |compiler, lhs| {
                        exit.index = compiler.next_opcode_location();
                        let bytecode = &mut compiler.bytecode;
                        match op {
                            LogicalOp::And => bytecode.emit_logical_and(Self::DUMMY_ADDRESS, lhs),
                            LogicalOp::Or => bytecode.emit_logical_or(Self::DUMMY_ADDRESS, lhs),
                            LogicalOp::Coalesce => bytecode.emit_coalesce(Self::DUMMY_ADDRESS, lhs),
                        }
                    });
                    self.compile_expr_for_side_effects(binary.rhs());
                    self.patch_jump(exit);
                }
                _ => self.compile_expr_operand(expr, |_, _| {}),
            },
            _ if is_constant(expr) => {}
            _ => self.compile_expr_operand(expr, |_, _| {}),
        }
    }

    /// The value of `expr` in a register that keeps it while the expressions `later` are evaluated: the
    /// variable's own if it has one and they do not assign, or a new one. Give it back with [`Self::release`].
    /// Only for instructions that do not write to it.
    pub(super) fn held(&mut self, expr: &Expression, later: &[&Expression]) -> Register {
        if let Some(variable) = self.variable_register(expr)
            && !later.iter().any(|later| may_assign(later))
        {
            return Register::persistent(variable.into());
        }
        let register = self.register_allocator.alloc();
        self.compile_expr(expr, &register);
        register
    }

    /// Gives back a register of [`Self::held`]. That of a variable stays with it.
    pub(super) fn release(&mut self, register: Register) {
        if !register.is_persistent() {
            self.register_allocator.dealloc(register);
        }
    }

    /// Pushes `variable` and the function `variable.name` or `variable[key]` for a call, if the variable has a
    /// register. Returns whether it did; if not, nothing is compiled.
    pub(super) fn push_method_straight(&mut self, access: &PropertyAccess) -> bool {
        let PropertyAccess::Simple(access) = access else {
            return false;
        };
        let Some(object) = self.variable_register(access.target()) else {
            return false;
        };
        let object = Register::persistent(object.into());
        let function = match &*self.named(access.field()) {
            PropertyAccessField::Const(name) => {
                let function = self.register_allocator.alloc();
                self.emit_get_property_by_name(&function, None, &object, name.sym());
                function
            }
            PropertyAccessField::Expr(key) => {
                if may_assign(key) {
                    return false;
                }
                let function = self.register_allocator.alloc();
                let key = self.held(key, &[]);
                self.bytecode.emit_get_property_by_value(
                    function.variable(),
                    key.variable(),
                    object.variable(),
                    object.variable(),
                );
                self.release(key);
                function
            }
        };
        self.push_from_register(&object);
        self.push_temporary(function);
        true
    }

    /// TRIAL (#561): a call with at most two arguments as one opcode that names the registers of `this`, the
    /// function and the arguments, in the place of one push for each. Returns `false`, having compiled nothing,
    /// if the call is not of this kind.
    #[cfg(bare_registers)]
    pub(super) fn call_with_registers(&mut self, call: &boa_ast::expression::Call) -> bool {
        const TAKE: u32 = crate::vm::TAKE;
        let args: Vec<&Expression> = call.args().iter().collect();
        if self.in_with
            || args.len() > 2
            || args.iter().any(|arg| matches!(arg, Expression::Spread(_)))
        {
            return false;
        }
        // A temporary is moved to the stack, a variable copied.
        let place = |register: &Register| {
            let index = u32::from(register.variable());
            if register.is_persistent() { index } else { index | TAKE }
        };
        let (this, function) = match call.function().flatten() {
            Expression::Identifier(name) if name.sym() != boa_interner::Sym::EVAL => {
                let function = self.held(call.function().flatten(), &args);
                (CallFrame::undefined_register(), function)
            }
            Expression::PropertyAccess(PropertyAccess::Simple(access)) => match &*self.named(access.field()) {
                PropertyAccessField::Const(name) => {
                    let this = self.held(access.target(), &args);
                    let function = self.register_allocator.alloc();
                    self.emit_get_property_by_name(&function, None, &this, name.sym());
                    (this, function)
                }
                PropertyAccessField::Expr(key) => {
                    let mut later = args.clone();
                    later.push(key);
                    let this = self.held(access.target(), &later);
                    let key = self.held(key, &[]);
                    let function = self.register_allocator.alloc();
                    self.bytecode.emit_get_property_by_value(
                        function.variable(),
                        key.variable(),
                        this.variable(),
                        this.variable(),
                    );
                    self.release(key);
                    (this, function)
                }
            },
            _ => return false,
        };
        let mut held = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            held.push(self.held(arg, &args[i + 1..]));
        }
        let mut places = [0; 2];
        for (to, register) in places.iter_mut().zip(&held) {
            *to = place(register);
        }
        let operands = [place(&this), place(&function), places[0], places[1]].map(Into::into);
        let [this_place, function_place, first, second] = operands;
        {
            let mut compiler = self.position_guard(call);
            compiler.bytecode.emit_call_registers(
                this_place,
                function_place,
                first,
                second,
                (args.len() as u32).into(),
            );
        }
        for register in held.into_iter().rev() {
            self.release(register);
        }
        self.release(function);
        self.release(this);
        true
    }

    /// Compiles `object.name = value` or `object[key] = value`, whose own result nobody reads. What is a
    /// variable with a register stays there.
    fn assign_property_straight(&mut self, access: &SimplePropertyAccess, value: &Expression) {
        match &*self.named(access.field()) {
            PropertyAccessField::Const(name) => {
                let object = self.held(access.target(), &[value]);
                let value = self.held(value, &[]);
                self.emit_set_property_by_name(&value, None, &object, name.sym());
                self.release(value);
                self.release(object);
            }
            PropertyAccessField::Expr(key) => {
                let object = self.held(access.target(), &[key, value]);
                let key = self.held(key, &[value]);
                let value = self.held(value, &[]);
                self.bytecode.emit_set_property_by_value(
                    value.variable(),
                    key.variable(),
                    object.variable(),
                    object.variable(),
                );
                self.release(value);
                self.release(key);
                self.release(object);
            }
        }
    }

    /// Compiles `variable = value` or `variable += value`, whose own result nobody reads, without a copy, if the
    /// variable has a register, and `object[key] = value`. Returns whether it did; if not, nothing is compiled.
    fn assign_straight(&mut self, assign: &Assign) -> bool {
        let variable = match assign.lhs() {
            AssignTarget::Identifier(name) => {
                if assign.op() == AssignOp::Assign
                    && self
                        .position_guard(assign)
                        .keep_array(*name, assign.rhs(), false)
                {
                    return true;
                }
                self.assignable_register(*name)
            }
            AssignTarget::Access(access) => {
                let element = self.element_register(access);
                if element.is_none()
                    && assign.op() == AssignOp::Assign
                    && let PropertyAccess::Simple(access) = access
                {
                    self.position_guard(assign)
                        .assign_property_straight(access, assign.rhs());
                    return true;
                }
                element
            }
            _ => None,
        };
        let Some(variable) = variable else {
            return false;
        };
        let variable = Register::persistent(variable);

        let op = match assign.op() {
            AssignOp::Assign => {
                if !writes_last(assign.rhs(), DEPTH) {
                    return false;
                }
                self.position_guard(assign)
                    .compile_expr(assign.rhs(), &variable);
                return true;
            }
            AssignOp::Add => BinaryOp::Arithmetic(ArithmeticOp::Add),
            AssignOp::Sub => BinaryOp::Arithmetic(ArithmeticOp::Sub),
            AssignOp::Mul => BinaryOp::Arithmetic(ArithmeticOp::Mul),
            AssignOp::Div => BinaryOp::Arithmetic(ArithmeticOp::Div),
            AssignOp::Mod => BinaryOp::Arithmetic(ArithmeticOp::Mod),
            AssignOp::Exp => BinaryOp::Arithmetic(ArithmeticOp::Exp),
            AssignOp::And => BinaryOp::Bitwise(BitwiseOp::And),
            AssignOp::Or => BinaryOp::Bitwise(BitwiseOp::Or),
            AssignOp::Xor => BinaryOp::Bitwise(BitwiseOp::Xor),
            AssignOp::Shl => BinaryOp::Bitwise(BitwiseOp::Shl),
            AssignOp::Shr => BinaryOp::Bitwise(BitwiseOp::Shr),
            AssignOp::Ushr => BinaryOp::Bitwise(BitwiseOp::UShr),
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => return false,
        };
        // `a += (a = 5)` adds to the old `a`.
        if may_assign(assign.rhs()) {
            return false;
        }
        self.position_guard(assign).compile_binary_operation(
            op,
            assign.rhs(),
            &variable,
            variable.variable(),
        );
        true
    }

    /// The register of a variable that can be set here.
    pub(super) fn assignable_register(&mut self, name: Identifier) -> Option<u32> {
        let name = name.to_js_string(self.interner());
        let binding = self.lexical_scope.get_identifier_reference(name.clone());
        let BindingKind::Local(Some(index)) = self.get_binding(&binding) else {
            return None;
        };
        // A case of a `switch` may have gone past the declaration, which has to be asked first.
        if self.declared_in_case.contains_key(&index) {
            return None;
        }
        // A `const` has to throw, and the name of a function expression keeps its value.
        self.lexical_scope.set_mutable_binding(name).ok()?;
        Some(index)
    }

    /// Gives a `var` its first value, `undefined`, at the start of a function. A register that nothing has used
    /// yet has it: a frame begins with all of them `undefined`.
    pub(super) fn init_var_undefined(&mut self, binding: IdentifierReference) {
        let used = self.register_allocator.used_so_far();
        let index = self.insert_binding(binding);
        if !matches!(index, BindingKind::Local(Some(register)) if register >= used) {
            self.emit_binding_access(
                BindingAccessOpcode::DefInitVar,
                &index,
                &CallFrame::undefined_register(),
            );
        }
    }

    /// Compiles the value of `var name = value`, for a variable with a register, straight into it. Returns
    /// whether it did; if not, nothing is compiled.
    pub(super) fn init_straight(&mut self, variable: &BindingKind, value: &Expression) -> bool {
        let BindingKind::Local(Some(index)) = variable else {
            return false;
        };
        if !writes_last(value, DEPTH) {
            return false;
        }
        self.compile_expr(value, &Register::persistent(*index));
        true
    }
}
