//! Boa's implementation of ECMAScript's Scripts.
//!
//! This module contains the [`Script`] type, which represents a [**Script Record**][script].
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!
//! [spec]: https://tc39.es/ecma262/#sec-scripts
//! [script]: https://tc39.es/ecma262/#sec-script-records

use std::path::{Path, PathBuf};
use std::rc::Rc;

use rustc_hash::FxHashMap;

use boa_ast::stack::DeepTree;
use boa_gc::{Finalize, Gc, GcRefCell, Trace};
use boa_parser::{Parser, Source, check::Goal, source::ReadChar};

use crate::{
    optimizer::Optimizer,
    Context, HostDefined, JsNativeError, JsResult, JsString, JsValue, Module, SpannedSourceText,
    bytecompiler::{ByteCompiler, global_declaration_instantiation_context},
    environments::EnvironmentStack,
    js_string,
    read_before::Reading,
    realm::Realm,
    spanned_source_text::SourceText,
    vm::{ActiveRunnable, CallFrame, CallFrameFlags, CodeBlock},
};

/// ECMAScript's [**Script Record**][spec].
///
/// [spec]: https://tc39.es/ecma262/#sec-script-records
#[derive(Clone, Trace, Finalize)]
pub struct Script {
    inner: Gc<Inner>,
}

impl std::fmt::Debug for Script {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Script")
            .field("realm", &self.inner.realm.addr())
            .field("phase", &self.inner.phase.borrow())
            .field("loaded_modules", &self.inner.loaded_modules)
            .finish()
    }
}

#[derive(Trace, Debug, Finalize)]
enum ScriptPhase {
    Ast(#[unsafe_ignore_trace] DeepTree<boa_ast::Script>),
    Codeblock(Gc<CodeBlock>),
}

#[derive(Trace, Finalize)]
struct Inner {
    realm: Realm,
    phase: GcRefCell<ScriptPhase>,
    source_text: SourceText,
    loaded_modules: GcRefCell<FxHashMap<JsString, Module>>,
    host_defined: HostDefined,
    #[unsafe_ignore_trace]
    path: Option<Rc<Path>>,
    #[unsafe_ignore_trace]
    host_data: std::cell::OnceCell<Rc<dyn std::any::Any>>,
}

impl Script {
    /// Gets the realm of this script.
    #[must_use]
    pub fn realm(&self) -> &Realm {
        &self.inner.realm
    }

    /// Returns the [`ECMAScript specification`][spec] defined [`\[\[HostDefined\]\]`][`HostDefined`] field of the [`Module`].
    ///
    /// [spec]: https://tc39.es/ecma262/#script-record
    #[must_use]
    pub fn host_defined(&self) -> &HostDefined {
        &self.inner.host_defined
    }

    /// Keeps `data` with the script, for a host that must find it again when the script is the referrer of an
    /// `import()`. The first data stays. The collector does not look into it.
    pub fn set_host_data(&self, data: Rc<dyn std::any::Any>) {
        drop(self.inner.host_data.set(data));
    }

    /// What [`set_host_data`](Self::set_host_data) kept.
    #[must_use]
    pub fn host_data(&self) -> Option<Rc<dyn std::any::Any>> {
        self.inner.host_data.get().cloned()
    }

    /// Gets the loaded modules of this script.
    pub(crate) fn loaded_modules(&self) -> &GcRefCell<FxHashMap<JsString, Module>> {
        &self.inner.loaded_modules
    }

    /// Abstract operation [`ParseScript ( sourceText, realm, hostDefined )`][spec].
    ///
    /// Parses the provided `src` as an ECMAScript script, returning an error if parsing fails.
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-parse-script
    pub fn parse<R: ReadChar>(
        src: Source<'_, R>,
        realm: Option<Realm>,
        context: &mut Context,
    ) -> JsResult<Self> {
        let path = src.path().map(Path::to_path_buf);
        let realm = realm.unwrap_or_else(|| context.realm().clone());
        if !context.late_functions() {
            return Self::parse_with(Parser::new(src), path, realm, None, context);
        }
        let group = realm.reader_group();
        let units = src
            .into_code_units()
            .map_err(|error| JsNativeError::syntax().with_message(error.to_string()))?;
        let mut parser = Parser::new(Source::from_utf16(&units));
        // Without a table the parser reads every function now.
        let goal = Goal::Script {
            strict: context.is_strict(),
        };
        let (mut keep, mut earlier) = (None, None);
        if let Some((functions, reading)) = context.read_before.table(group, &units, goal) {
            match reading {
                Reading::Alone => {}
                Reading::New(key) => keep = Some((key, functions.clone())),
                Reading::Again(text) => earlier = Some(text),
            }
            parser.set_functions(functions);
        }
        let script = Self::parse_with(parser, path, realm, earlier, context)?;
        if let Some((key, functions)) = keep {
            context
                .read_before
                .keep(key, functions, &units, &script.inner.source_text);
        }
        Ok(script)
    }

    fn parse_with<R: ReadChar>(
        mut parser: Parser<'_, R>,
        path: Option<PathBuf>,
        realm: Realm,
        earlier: Option<SourceText>,
        context: &mut Context,
    ) -> JsResult<Self> {
        parser.set_identifier(context.next_parser_identifier());
        if context.is_strict() {
            parser.set_strict();
        }
        let scope = realm.scope().clone();
        let (mut code, source) =
            parser.parse_script_without_indices(&scope, context.interner_mut())?;
        boa_ast::stack::with_tree_room(|| {
            if context.optimizer_options().is_empty() {
                code.index_scopes(&scope, &mut ());
            } else {
                let mut optimizer = Optimizer::new(context);
                code.index_scopes(&scope, &mut optimizer);
                optimizer.report();
            }
        });

        let source_text = SourceText::new_or(source, earlier);

        Ok(Self {
            inner: Gc::new(Inner {
                realm,
                phase: GcRefCell::new(ScriptPhase::Ast(DeepTree::new(code))),
                source_text,
                loaded_modules: GcRefCell::default(),
                host_defined: HostDefined::default(),
                path: path.map(Rc::from),
                host_data: std::cell::OnceCell::new(),
            }),
        })
    }

    /// Compiles the codeblock of this script.
    ///
    /// This is a no-op if this has been called previously.
    pub fn codeblock(&self, context: &mut Context) -> JsResult<Gc<CodeBlock>> {
        let cb = {
            let phase = self.inner.phase.borrow();
            let source = match &*phase {
                ScriptPhase::Codeblock(codeblock) => return Ok(codeblock.clone()),
                ScriptPhase::Ast(source) => source,
            };

            let mut annex_b_function_names = Vec::new();
            let mut block_functions = Vec::new();

            global_declaration_instantiation_context(
                &mut annex_b_function_names,
                &mut block_functions,
                source,
                self.inner.realm.scope(),
                context,
            )?;

            let spanned_source_text = SpannedSourceText::new_source_only(self.get_source());

            let mut compiler = ByteCompiler::new(
                js_string!("<main>"),
                source.strict(),
                false,
                self.inner.realm.scope().clone(),
                self.inner.realm.scope().clone(),
                false,
                false,
                context.interner_mut(),
                false,
                spanned_source_text,
                self.path().map(Path::to_owned).into(),
            );

            #[cfg(feature = "annex-b")]
            {
                compiler.annex_b_function_names = annex_b_function_names;
            }

            compiler.global_declaration_instantiation(source, block_functions);
            compiler.compile_statement_list(source.statements(), true, false);

            let codeblock = compiler.finish();
            for name in &codeblock.global_lexs {
                let name = codeblock.constant_string(name.name_index as usize);
                self.inner.realm.scope().set_compiled_now(&name, false);
            }
            Gc::new(codeblock)
        };

        *self.inner.phase.borrow_mut() = ScriptPhase::Codeblock(cb.clone());

        Ok(cb)
    }

    /// Evaluates this script and returns its result.
    ///
    /// Note that this won't run any scheduled promise jobs; you need to call [`Context::run_jobs`]
    /// on the context or [`JobExecutor::run_jobs`] on the provided queue to run them.
    ///
    /// [`JobExecutor::run_jobs`]: crate::job::JobExecutor::run_jobs
    pub fn evaluate(&self, context: &mut Context) -> JsResult<JsValue> {
        self.prepare_run(context)?;
        let record = context.run();

        context.vm.pop_frame();

        record.consume()
    }

    /// Evaluates this script and returns its result, periodically yielding to the executor
    /// in order to avoid blocking the current thread.
    ///
    /// This uses an implementation defined amount of "clock cycles" that need to pass before
    /// execution is suspended. See [`Script::evaluate_async_with_budget`] if you want to also
    /// customize this parameter.
    #[allow(clippy::future_not_send)]
    pub async fn evaluate_async(&self, context: &mut Context) -> JsResult<JsValue> {
        self.evaluate_async_with_budget(context, 256).await
    }

    /// Evaluates this script and returns its result, yielding to the executor each time `budget`
    /// number of "clock cycles" pass.
    ///
    /// Note that "clock cycle" is in quotation marks because we can't determine exactly how many
    /// CPU clock cycles a VM instruction will take, but all instructions have a "cost" associated
    /// with them that depends on their individual complexity. We'd recommend benchmarking with
    /// different budget sizes in order to find the ideal yielding time for your application.
    #[allow(clippy::future_not_send)]
    pub async fn evaluate_async_with_budget(
        &self,
        context: &mut Context,
        budget: u32,
    ) -> JsResult<JsValue> {
        self.prepare_run(context)?;

        let record = context.run_async_with_budget(budget).await;

        context.vm.pop_frame();

        record.consume()
    }

    fn prepare_run(&self, context: &mut Context) -> JsResult<()> {
        let codeblock = self.codeblock(context)?;

        let global_env = EnvironmentStack::new();
        context.vm.push_frame_with_stack(
            CallFrame::new(
                codeblock.clone(),
                Some(ActiveRunnable::Script(self.clone())),
                global_env,
                self.inner.realm.clone(),
            )
            .with_env_fp(0)
            .with_flags(CallFrameFlags::EXIT_EARLY),
            JsValue::undefined(),
            JsValue::null(),
        );

        context
            .global_declaration_instantiation(&codeblock)
            .inspect_err(|_| {
                context.vm.discard_frame();
            })?;

        Ok(())
    }

    pub(super) fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    pub(super) fn shared_path(&self) -> Option<Rc<Path>> {
        self.inner.path.clone()
    }

    pub(super) fn get_source(&self) -> SourceText {
        self.inner.source_text.clone()
    }
}
