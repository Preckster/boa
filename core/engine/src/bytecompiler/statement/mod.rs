use super::jump_control::{JumpRecord, JumpRecordAction, JumpRecordKind};
use crate::{bytecompiler::ByteCompiler, vm::CallFrame};
use boa_ast::{Expression, Statement};

mod block;
mod r#break;
mod r#continue;
mod r#if;
mod labelled;
mod r#loop;
mod switch;
mod r#try;
pub(crate) mod using;
mod with;

impl ByteCompiler<'_> {
    /// Compiles a [`Statement`] `boa_ast` node.
    pub fn compile_stmt(&mut self, node: &Statement, use_expr: bool, root_statement: bool) {
        boa_ast::stack::with_room(|| self.compile_stmt_unchecked(node, use_expr, root_statement));
    }

    /// `compile_stmt`, without the check against the stack.
    fn compile_stmt_unchecked(&mut self, node: &Statement, use_expr: bool, root_statement: bool) {
        match node {
            Statement::Var(var) => self.compile_var_decl(var),
            Statement::If(node) => self.compile_if(node, use_expr),
            Statement::ForLoop(for_loop) => {
                self.compile_for_loop(for_loop, None, use_expr);
            }
            Statement::ForInLoop(for_in_loop) => {
                self.compile_for_in_loop(for_in_loop, None, use_expr);
            }
            Statement::ForOfLoop(for_of_loop) => {
                self.compile_for_of_loop(for_of_loop, None, use_expr);
            }
            Statement::WhileLoop(while_loop) => {
                self.compile_while_loop(while_loop, None, use_expr);
            }
            Statement::DoWhileLoop(do_while_loop) => {
                self.compile_do_while_loop(do_while_loop, None, use_expr);
            }
            Statement::Block(block) => {
                self.compile_block(block, use_expr);
            }
            Statement::Labelled(labelled) => {
                self.compile_labelled(labelled, use_expr);
            }
            Statement::Continue(node) => {
                if root_statement && (use_expr || self.jump_control_info_has_use_expr()) {
                    self.bytecode
                        .emit_set_accumulator(CallFrame::undefined_register().variable());
                }
                self.compile_continue(*node, use_expr);
            }
            Statement::Break(node) => {
                if root_statement && (use_expr || self.jump_control_info_has_use_expr()) {
                    self.bytecode
                        .emit_set_accumulator(CallFrame::undefined_register().variable());
                }
                self.compile_break(*node, use_expr);
            }
            Statement::Throw(throw) => {
                let mut compiler = self.position_guard(throw.target());

                let error = compiler.register_allocator.alloc();
                compiler.compile_expr(throw.target(), &error);
                compiler.bytecode.emit_throw(error.variable());
                compiler.register_allocator.dealloc(error);
            }
            Statement::Switch(switch) => {
                self.compile_switch(switch, use_expr);
            }
            Statement::Return(ret) => {
                if self.return_at_once(ret.target()) {
                } else if let Some(expr) = ret.target() {
                    self.compile_return_value(expr);
                } else {
                    self.push_from_register(&CallFrame::undefined_register());
                    self.r#return(true);
                }
            }
            Statement::Try(t) => self.compile_try(t, use_expr),
            Statement::Expression(expr) => {
                if use_expr {
                    let value = self.register_allocator.alloc();
                    self.compile_expr(expr, &value);
                    self.bytecode.emit_set_accumulator(value.variable());
                    self.register_allocator.dealloc(value);
                } else {
                    self.compile_expr_for_side_effects(expr);
                }
            }
            Statement::With(with) => self.compile_with(with, use_expr),
            Statement::Empty | Statement::Debugger => {}
        }
    }

    /// Compiles a `return` to one `ReturnFrom`, if nothing but environments stands between it and
    /// the end of the function: no `finally` and no iterator to close. Returns `false`, having
    /// compiled nothing, if it cannot.
    fn return_at_once(&mut self, expr: Option<&Expression>) -> bool {
        if self.is_async() || self.is_generator() {
            return false;
        }
        let actions = self.return_jump_record_actions(true);
        if !actions
            .iter()
            .all(|action| matches!(action, JumpRecordAction::PopEnvironments { .. }))
        {
            return false;
        }
        let emit = |compiler: &mut Self, value| {
            for action in actions {
                if let JumpRecordAction::PopEnvironments { count } = action {
                    for _ in 0..count {
                        compiler.bytecode.emit_pop_environment();
                    }
                }
            }
            compiler.bytecode.emit_return_from(value);
        };
        if let Some(expr) = expr {
            self.compile_expr_operand(expr, emit);
        } else {
            emit(self, CallFrame::undefined_register().variable());
        }
        true
    }

    /// Compiles `return expr` where more than environments stands in the way, or in a generator or
    /// an async function: the value waits on the stack.
    fn compile_return_value(&mut self, expr: &Expression) {
        if self.is_async_generator() {
            let value = self.register_allocator.alloc();
            self.compile_expr(expr, &value);
            self.bytecode.emit_await(value.variable());
            let resume_kind = self.register_allocator.alloc();
            self.pop_into_register(&resume_kind);
            self.pop_into_register(&value);
            self.generator_next(&value, &resume_kind);
            self.register_allocator.dealloc(resume_kind);
            self.push_from_register(&value);
            self.register_allocator.dealloc(value);
        } else {
            self.compile_expr_to_stack(expr);
        }
        self.r#return(true);
    }

    pub(crate) fn r#return(&mut self, return_value_on_stack: bool) {
        let actions = self.return_jump_record_actions(return_value_on_stack);

        JumpRecord::new(
            JumpRecordKind::Return {
                return_value_on_stack,
            },
            actions,
        )
        .perform_actions(Self::DUMMY_ADDRESS, self);
    }

    fn return_jump_record_actions(&self, return_value_on_stack: bool) -> Vec<JumpRecordAction> {
        let mut actions = Vec::default();
        for (i, info) in self.jump_info.iter().enumerate().rev() {
            let count = self.jump_info_open_environment_count(i);
            actions.push(JumpRecordAction::PopEnvironments { count });

            if !info.in_finally()
                && let Some((finally_throw_flag, finally_throw_index)) = info.finally_throw
            {
                let register = info.finally_return_value.filter(|_| return_value_on_stack);
                if let Some(register) = register {
                    actions.push(JumpRecordAction::StashReturnValue { register });
                }
                actions.push(JumpRecordAction::HandleFinally {
                    finally_throw_flag,
                    finally_throw_index,
                });
                actions.push(JumpRecordAction::Transfer { index: i as u32 });
                if let Some(register) = register {
                    actions.push(JumpRecordAction::UnstashReturnValue { register });
                }
            }

            if info.iterator_loop() {
                self.leave_iterator_loop(i, &mut actions);
            }
        }

        actions.reverse();
        actions
    }
}
