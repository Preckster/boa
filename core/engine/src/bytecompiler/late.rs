//! Compiles a function when it is called for the first time.
//!
//! This file belongs to the topic `late-parse` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use super::FunctionCompiler;
use crate::{Context, JsNativeError, JsResult, optimizer::Optimizer, vm::CodeBlock};
use boa_ast::{
    LinearPosition, LinearSpan,
    function::{FormalParameterList, LateBody},
    scope::Scope,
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
    pub(super) parameters: FormalParameterList,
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
    /// fails nothing is kept, and the next call tries again.
    pub(crate) fn compiled(&self, context: &mut Context) -> JsResult<Gc<CodeBlock>> {
        if let Some(code) = &*self.compiled.borrow() {
            return Ok(code.clone());
        }
        let code = self.compile(context).map_err(|reason| {
            // The check of the script took this function for right.
            debug_assert!(false, "a function that was checked is wrong: {reason}");
            JsNativeError::syntax().with_message(reason)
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

        let mut parser = Parser::new(Source::from_utf16(text));
        parser.set_identifier(context.next_parser_identifier());
        let mut body = parser
            .parse_late_body(&self.body, context.interner_mut())
            .map_err(|error| error.to_string())?;
        let mut parameters = self.parameters.clone();
        let (scopes, name_scope) =
            self.body
                .analyze_scope(&mut parameters, &mut body, context.interner())?;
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
