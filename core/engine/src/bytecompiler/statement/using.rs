//! The disposal of the resources of `using` and `await using`, declared in a block, in the body
//! of a function, a module or a class static block, or in the head of a `for` loop.
//!
//! Each of these declares a fixed number of names, so each resource has two registers of
//! its own and no stack is needed. The code that declares and uses them is compiled like the
//! block of a `try` with a `finally`, so that `break`, `continue`, `return`, an error and the
//! `return()` of a generator all run the disposal.
//!
//! There is no disposal without the code running on. A generator or an async function that is
//! never resumed to the end of the scope, or a module whose `await` never settles, holds its
//! resources for as long as it can be reached, and is then collected without disposing of them:
//! the collector calls no method of the script, and the language asks for none. The registers
//! hold a value also after its disposal, until the frame ends or the register is used again.

use crate::bytecompiler::{ByteCompiler, Register, jump_control::JumpControlInfoFlags};
use boa_ast::{Declaration, StatementListItem, declaration::LexicalDeclaration};

/// One entry for each name that a `using` declaration directly in `items` declares: whether it
/// is an `await using`.
pub(crate) fn using_awaits<'a>(
    items: impl IntoIterator<Item = &'a StatementListItem>,
) -> Vec<bool> {
    let mut awaits = Vec::new();
    for item in items {
        if let StatementListItem::Declaration(declaration) = item
            && let Declaration::Lexical(lexical) = declaration.as_ref()
        {
            match lexical {
                LexicalDeclaration::Using(names) => {
                    awaits.extend(names.as_ref().iter().map(|_| false));
                }
                LexicalDeclaration::AwaitUsing(names) => {
                    awaits.extend(names.as_ref().iter().map(|_| true));
                }
                LexicalDeclaration::Let(_) | LexicalDeclaration::Const(_) => {}
            }
        }
    }
    awaits
}

/// The registers of one resource.
pub(crate) struct DisposableResource {
    /// The value that is bound to the name.
    pub(crate) value: Register,
    /// The method that disposes of the value: `undefined` if there is nothing to do, and `null`
    /// for an `await using` of `null` or `undefined`, which only awaits.
    pub(crate) method: Register,
    /// Whether `await using` declares it.
    pub(crate) r#await: bool,
}

impl ByteCompiler<'_> {
    /// Compiles `body`, then the disposal of the resources that it declares, the last one
    /// first. `awaits` says for each of them whether `await using` declares it.
    pub(crate) fn compile_disposal_scope(
        &mut self,
        awaits: &[bool],
        use_expr: bool,
        body: impl FnOnce(&mut Self, &[DisposableResource]),
    ) {
        let resources: Vec<_> = awaits
            .iter()
            .map(|&r#await| DisposableResource {
                value: self.register_allocator.alloc(),
                method: self.register_allocator.alloc(),
                r#await,
            })
            .collect();
        for resource in &resources {
            self.bytecode
                .emit_store_undefined(resource.method.variable());
        }

        // The completion of the body: whether it is one that leaves by an exception, and the
        // value of the exception, which a generator's `return()` does not have.
        let re_throw = self.register_allocator.alloc();
        let has_error = self.register_allocator.alloc();
        let error = self.register_allocator.alloc();
        let jump_index = self.register_allocator.alloc();
        let return_value = self.register_allocator.alloc();
        self.bytecode.emit_store_true(re_throw.variable());
        self.bytecode.emit_store_false(has_error.variable());
        self.bytecode.emit_store_zero(jump_index.variable());

        self.push_try_with_finally_control_info(&re_throw, &jump_index, &return_value, use_expr);
        self.jump_info.last_mut().expect("was just pushed").disposal = true;

        let handler = self.push_handler();
        body(self, &resources);
        self.bytecode.emit_store_false(re_throw.variable());
        let normal = self.jump();
        self.patch_handler(handler);
        self.bytecode
            .emit_maybe_exception(has_error.variable(), error.variable());
        self.patch_jump(normal);

        let dispose_start = self.next_opcode_location();
        self.jump_info
            .last_mut()
            .expect("there should be a disposal scope")
            .flags |= JumpControlInfoFlags::IN_FINALLY;

        let accumulator = self.register_allocator.alloc();
        self.bytecode
            .emit_set_register_from_accumulator(accumulator.variable());

        // Whether something was awaited, and whether an `await` is still owed.
        let awaits = awaits.contains(&true).then(|| {
            let awaited = self.register_allocator.alloc();
            let owed = self.register_allocator.alloc();
            self.bytecode.emit_store_false(awaited.variable());
            self.bytecode.emit_store_false(owed.variable());
            (awaited, owed)
        });

        for resource in resources.iter().rev() {
            let handler = self.push_handler();
            self.compile_dispose(resource, awaits.as_ref());
            let done = self.jump();

            self.patch_handler(handler);
            let thrown = self.register_allocator.alloc();
            self.bytecode.emit_exception(thrown.variable());
            let first = self.jump_if_false(&has_error);
            self.bytecode
                .emit_create_suppressed_error(error.variable(), thrown.variable());
            let joined = self.jump();
            self.patch_jump(first);
            self.bytecode.emit_move(error.variable(), thrown.variable());
            self.patch_jump(joined);
            self.bytecode.emit_store_true(has_error.variable());
            self.bytecode.emit_store_true(re_throw.variable());
            self.register_allocator.dealloc(thrown);
            self.patch_jump(done);
        }

        if let Some((awaited, owed)) = awaits {
            let not_owed = self.jump_if_false(&owed);
            let done = self.jump_if_true(&awaited);
            let value = self.register_allocator.alloc();
            self.bytecode.emit_store_undefined(value.variable());
            self.compile_await(&value);
            self.register_allocator.dealloc(value);
            self.patch_jump(not_owed);
            self.patch_jump(done);
            self.register_allocator.dealloc(awaited);
            self.register_allocator.dealloc(owed);
        }

        self.bytecode.emit_set_accumulator(accumulator.variable());
        self.register_allocator.dealloc(accumulator);

        let done = self.jump_if_false(&re_throw);
        let generator_return = self.jump_if_false(&has_error);
        self.bytecode.emit_throw(error.variable());
        self.patch_jump(generator_return);
        self.bytecode.emit_re_throw();
        self.patch_jump(done);

        self.pop_try_with_finally_control_info(dispose_start);

        self.register_allocator.dealloc(re_throw);
        self.register_allocator.dealloc(has_error);
        self.register_allocator.dealloc(error);
        self.register_allocator.dealloc(jump_index);
        self.register_allocator.dealloc(return_value);
        for resource in resources {
            self.register_allocator.dealloc(resource.value);
            self.register_allocator.dealloc(resource.method);
        }
    }

    /// Calls the method of one resource, and awaits its result for `await using`.
    fn compile_dispose(
        &mut self,
        resource: &DisposableResource,
        awaits: Option<&(Register, Register)>,
    ) {
        if let Some((_, owed)) = awaits
            && resource.r#await
        {
            let is_null = self.register_allocator.alloc();
            self.bytecode.emit_store_null(is_null.variable());
            self.bytecode.emit_strict_eq(
                is_null.variable(),
                resource.method.variable(),
                is_null.variable(),
            );
            let not_null = self.jump_if_false(&is_null);
            self.bytecode.emit_store_true(owed.variable());
            self.patch_jump(not_null);
            self.register_allocator.dealloc(is_null);
        }

        let nothing = self.jump_if_null_or_undefined(&resource.method);
        // An `await using` of `null` that was declared later still owes its `await`, which
        // comes before the next method of a plain `using` is called.
        if let Some((awaited, owed)) = awaits
            && !resource.r#await
        {
            let not_owed = self.jump_if_false(owed);
            let done = self.jump_if_true(awaited);
            let value = self.register_allocator.alloc();
            self.bytecode.emit_store_undefined(value.variable());
            self.compile_await(&value);
            self.register_allocator.dealloc(value);
            self.patch_jump(not_owed);
            self.patch_jump(done);
            self.bytecode.emit_store_false(owed.variable());
        }
        self.push_from_register(&resource.value);
        self.push_from_register(&resource.method);
        self.bytecode.emit_call(0u8.into());
        let result = self.register_allocator.alloc();
        self.pop_into_register(&result);
        if let Some((awaited, _)) = awaits
            && resource.r#await
        {
            self.bytecode.emit_store_true(awaited.variable());
            self.compile_await(&result);
        }
        self.register_allocator.dealloc(result);
        self.patch_jump(nothing);
    }

    /// `Await(value)`: `value` becomes the result.
    fn compile_await(&mut self, value: &Register) {
        self.bytecode.emit_await(value.variable());
        let resume_kind = self.register_allocator.alloc();
        self.pop_into_register(&resume_kind);
        self.pop_into_register(value);
        self.generator_next(value, &resume_kind);
        self.register_allocator.dealloc(resume_kind);
    }
}
