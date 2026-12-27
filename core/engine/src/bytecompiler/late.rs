//! Compiles a function when it is called for the first time.
//!
//! This file belongs to the topic `late-parse` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use super::FunctionCompiler;
use crate::{Context, JsNativeError, JsResult, optimizer::Optimizer, realm::Realm, vm::CodeBlock};
use boa_ast::{
    LinearPosition, LinearSpan,
    function::{FormalParameterList, LateBody},
    scope::Scope,
    stack::{self, DeepTree},
};
use boa_gc::{Finalize, Gc, GcRefCell, Trace};
use boa_parser::{Parser, Source};

/// A function that was checked and not parsed. Its [`CodeBlock`] has a name, a length and flags, and no
/// instructions.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct LateFunction {
    // Safety: none of these holds anything that is traced.
    #[unsafe_ignore_trace]
    pub(super) compiler: FunctionCompiler,
    #[unsafe_ignore_trace]
    pub(super) parameters: DeepTree<FormalParameterList>,
    #[unsafe_ignore_trace]
    pub(super) body: LateBody,
    #[unsafe_ignore_trace]
    pub(super) variable_scope: Scope,
    #[unsafe_ignore_trace]
    pub(super) lexical_scope: Scope,
    /// What it became.
    pub(super) compiled: GcRefCell<Option<Gc<CodeBlock>>>,
}

#[cfg(test)]
thread_local! {
    /// How many functions were compiled late on this thread.
    pub(crate) static COMPILED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl LateFunction {
    /// The finished function. The first call makes it, for all function objects of this text. If that
    /// fails nothing is kept, and the next call tries again. The error belongs to `realm`, the one of the
    /// function and not of its caller.
    pub(crate) fn compiled(&self, realm: &Realm, context: &mut Context) -> JsResult<Gc<CodeBlock>> {
        if let Some(code) = &*self.compiled.borrow() {
            return Ok(code.clone());
        }
        // The body is parsed, compiled and dropped here, wherever the call is.
        let compiled = stack::with_tree_room(|| self.compile(context));
        let code = compiled.map_err(|reason| {
            JsNativeError::syntax()
                .with_message(reason)
                .with_realm(realm.clone())
        })?;
        *self.compiled.borrow_mut() = Some(code.clone());
        #[cfg(test)]
        COMPILED.set(COMPILED.get() + 1);
        Ok(code)
    }

    fn compile(&self, context: &mut Context) -> Result<Gc<CodeBlock>, String> {
        let function = self.body.function();
        let span = LinearSpan::new(
            LinearPosition::new(function.open as usize),
            LinearPosition::new(function.end as usize),
        );
        let source = self.compiler.spanned_source_text.with_span(span);
        let text = source.to_code_points().ok_or("its text is gone")?;

        let (table, index) = (&self.body.table, self.body.index);
        let mut body = if let Some(body) = context.read_before.body(table, index) {
            body
        } else {
            let mut parser = Parser::new(Source::from_utf16(text));
            parser.set_identifier(context.next_parser_identifier());
            // The check took the function for right, and it is. An error means that the parser
            // refuses something that is right (the list `PARSER_REFUSES` in `boa_parser::check`).
            let body = parser
                .parse_late_body(&self.body, context.interner_mut())
                .map_err(|error| error.to_string())?;
            if !parser.has_tagged_templates() {
                context
                    .read_before
                    .keep_body(table, index, &body, text.len());
            }
            body
        };
        let mut parameters = (*self.parameters).clone();
        let (scopes, name_scope) = self
            .body
            .analyze_scope(&mut parameters, &mut body, context.interner())
            .inspect_err(|reason| {
                // Here it is the check that missed something.
                debug_assert!(false, "a name of a function was not listed: {reason}");
            })?;
        if !context.optimizer_options().is_empty() {
            Optimizer::new(context).apply(body.statement_list_mut());
        }
        Ok(self.compiler.clone().name_scope(name_scope).compile(
            &parameters,
            &body,
            self.variable_scope.clone(),
            self.lexical_scope.clone(),
            &scopes,
            false,
            context.interner_mut(),
        ))
    }
}
