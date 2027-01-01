//! Compiles a function when it is called for the first time.
//!
//! This file belongs to the topic `late-parse` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use super::{
    FunctionCompiler,
    same_text::{self, CompiledOnce},
};
use crate::{
    Context, JsNativeError, JsResult,
    optimizer::Optimizer,
    realm::Realm,
    spanned_source_text::{SpannedSourceText, wide},
    vm::{CodeBlock, CodeBlockFlags},
};
use boa_ast::{
    LinearPosition, LinearSpan,
    function::{FormalParameterList, LateBody},
    scope::{Scope, ScopeIds},
    stack::{self, DeepTree},
};
use boa_gc::{Finalize, Gc, GcRefCell, Trace, WeakGc};
use boa_parser::{Parser, Source};
use std::rc::Rc;

/// A function that was checked and not parsed. Its [`CodeBlock`] has a name, a length and flags, and no
/// instructions.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct LateFunction {
    // Safety: none of these holds anything that is traced.
    #[unsafe_ignore_trace]
    pub(super) compiler: FunctionCompiler,
    #[unsafe_ignore_trace]
    pub(super) parameters: Rc<DeepTree<FormalParameterList>>,
    #[unsafe_ignore_trace]
    pub(super) body: LateBody,
    #[unsafe_ignore_trace]
    pub(super) variable_scope: Scope,
    #[unsafe_ignore_trace]
    pub(super) lexical_scope: Scope,
    /// What it became. [`Context::drop_unrun_code`] takes it away again.
    pub(super) compiled: GcRefCell<Option<Gc<CodeBlock>>>,
}

#[cfg(test)]
thread_local! {
    /// How many functions were compiled late on this thread.
    pub(crate) static COMPILED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many of them took the code of another function with the same text.
    pub(crate) static COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn note_run(code: &CodeBlock, ran: bool) {
    let mut flags = code.flags.get();
    flags.set(CodeBlockFlags::RAN, ran);
    code.flags.set(flags);
}

impl LateFunction {
    /// The finished function, if it is there.
    pub(crate) fn code(&self) -> Option<Gc<CodeBlock>> {
        self.compiled.borrow().clone()
    }

    /// The finished function, for a call of it, if it is there.
    #[inline]
    pub(crate) fn code_to_run(&self) -> Option<Gc<CodeBlock>> {
        let code = self.compiled.borrow().clone();
        if let Some(code) = &code {
            note_run(code, true);
        }
        code
    }

    /// Takes the code away if it did not run since the last time this was asked. Gives whether it is
    /// still there. A frame that runs the code holds it itself.
    pub(crate) fn keep_if_it_ran(&self) -> bool {
        let ran = self.compiled.borrow().as_ref().is_some_and(|code| {
            let ran = code.flags.get().contains(CodeBlockFlags::RAN);
            note_run(code, false);
            ran
        });
        if !ran {
            *self.compiled.borrow_mut() = None;
        }
        ran
    }

    /// Whether the code can be made a second time without a script telling the difference.
    fn can_be_made_again(&self) -> bool {
        // Each site of a tagged template has one object for all time, and a new reading of the text
        // would make new sites. Any backtick will do, also that of a function inside. Inside a `with`
        // or below a direct `eval` the names can have changed what they mean.
        !self.body.has_open_names()
            && self
                .body
                .scope()
                .is_some_and(|scope| !scope.is_below_direct_eval())
            && self
                .source()
                .to_code_points()
                .is_some_and(|text| !text.iter().any(|unit| unit == u16::from(b'`')))
    }

    /// The text from the `{` of the body to its end.
    fn source(&self) -> SpannedSourceText {
        let function = self.body.function();
        let span = LinearSpan::new(
            LinearPosition::new(function.open as usize),
            LinearPosition::new(function.end as usize),
        );
        self.compiler.spanned_source_text.with_span(span)
    }

    /// [`Self::compiled`] for a call of `stub`, whose `late` this is: the code is noted as one that can be
    /// dropped if it does not run again.
    pub(crate) fn compiled_to_run(
        &self,
        stub: &Gc<CodeBlock>,
        realm: &Realm,
        context: &mut Context,
    ) -> JsResult<Gc<CodeBlock>> {
        if let Some(code) = self.code_to_run() {
            return Ok(code);
        }
        // A page that makes code is a good place to give some back.
        context.drop_unrun_code_after_a_collection();
        let code = self.compiled(realm, context)?;
        if self.can_be_made_again() {
            note_run(&code, true);
            context.code_to_drop.push(WeakGc::new(stub));
        }
        Ok(code)
    }

    /// The finished function. The first call makes it, for all function objects of this text, and so does
    /// the first one after the code was dropped. If that fails nothing is kept, and the next call tries
    /// again. The error belongs to `realm`, the one of the function and not of its caller.
    pub(crate) fn compiled(&self, realm: &Realm, context: &mut Context) -> JsResult<Gc<CodeBlock>> {
        if let Some(code) = &*self.compiled.borrow() {
            return Ok(code.clone());
        }
        // The body is parsed, compiled and dropped here, wherever the call is.
        let compiled = stack::with_tree_room(|| self.compile(realm, context));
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

    /// The code of a function with the same text, put right for this one, or what the compiler makes.
    /// What is kept is that of the group of `realm`, whoever calls the function first.
    fn compile(&self, realm: &Realm, context: &mut Context) -> Result<Gc<CodeBlock>, String> {
        let options = context.optimizer_options();
        let key = same_text::key(self, realm.reader_group());
        if let Some(key) = key
            && let Some(code) = context.read_before.code(key, self, options)
        {
            #[cfg(test)]
            COPIED.set(COPIED.get() + 1);
            #[cfg(debug_assertions)]
            same_text::assert_same(&code, &self.read(context)?.0);
            return Ok(code);
        }
        let before = self.body.scope().map_or(0, Scope::last_unique_id);
        let (code, is_kept) = self.read(context)?;
        if is_kept && let Some(key) = key {
            let after = self.body.scope().map_or(0, Scope::last_unique_id);
            if let Some(once) = CompiledOnce::new(self, options, ScopeIds::new(before, after)) {
                // The function itself could take the copy.
                #[cfg(debug_assertions)]
                if let Some(kept) = same_text::KeptCode::new(&code, &once) {
                    same_text::assert_same(&kept.copy_for(self, options).expect("a copy").0, &code);
                }
                context.read_before.compiled(key, &code, once);
            }
        }
        Ok(code)
    }

    /// Parses, analyses and compiles the function. Gives also whether a function with the same text can have
    /// the same code.
    fn read(&self, context: &mut Context) -> Result<(Gc<CodeBlock>, bool), String> {
        let source = self.source();
        let text = source.to_code_points().ok_or("its text is gone")?;

        let units = wide(text);
        let mut parser = Parser::new(Source::from_utf16(&units));
        parser.set_identifier(context.next_parser_identifier());
        // The check took the function for right, and it is. An error means that the parser
        // refuses something that is right (the list `PARSER_REFUSES` in `boa_parser::check`).
        let mut body = parser
            .parse_late_body(&self.body, context.interner_mut())
            .map_err(|error| error.to_string())?;
        // Each reading of a tagged template is a site of its own.
        let is_kept = !parser.has_tagged_templates();
        let mut parameters = (**self.parameters).clone();
        let (mut scopes, mut name_scope) = self
            .body
            .analyze_bindings(&mut parameters, &mut body, context.interner())
            .inspect_err(|reason| {
                // Here it is the check that missed something.
                debug_assert!(false, "a name of a function was not listed: {reason}");
            })?;
        if context.optimizer_options().is_empty() {
            self.body.index_scopes(
                &mut parameters,
                &mut body,
                &mut scopes,
                &mut name_scope,
                &mut (),
            );
        } else {
            let mut optimizer = Optimizer::new(context);
            self.body.index_scopes(
                &mut parameters,
                &mut body,
                &mut scopes,
                &mut name_scope,
                &mut optimizer,
            );
            optimizer.report();
        }
        let code = self.compiler.clone().name_scope(name_scope).compile(
            &parameters,
            &body,
            self.variable_scope.clone(),
            self.lexical_scope.clone(),
            &scopes,
            false,
            context.interner_mut(),
        );
        Ok((code, is_kept))
    }
}
