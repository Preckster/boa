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

#[cfg(debug_assertions)]
use crate::bytecompiler::assert_same;

use boa_ast::{operations::lexically_declared_names, stack::DeepTree};
use boa_gc::{Finalize, Gc, GcRefCell, Trace};
use boa_parser::{Parser, Source, check::Goal, source::ReadChar};

use crate::{
    Context, HostDefined, JsNativeError, JsResult, JsString, JsValue, Module, SpannedSourceText,
    bytecompiler::{
        ByteCompiler, KeptWhole, Parsed, ToJsString, global_declaration_instantiation_context,
    },
    environments::EnvironmentStack,
    js_string,
    optimizer::Optimizer,
    read_before::{Reading, Wanted},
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
    /// With what is needed to keep its code, if it is to be kept.
    Ast(
        #[unsafe_ignore_trace] DeepTree<boa_ast::Script>,
        #[unsafe_ignore_trace] Option<Box<Parsed>>,
    ),
    /// It was read before, and was not parsed again.
    // SAFETY: what is kept holds nothing that is traced.
    Kept(#[unsafe_ignore_trace] KeptWhole),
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
        let strict = context.is_strict();
        if !context.late_functions() {
            let (phase, source) = Self::read(Parser::new(src), strict, &realm, None, context)?;
            return Ok(Self::new(phase, SourceText::new(source), path, realm));
        }
        let group = realm.reader_group();
        let units = src
            .into_code_units()
            .map_err(|error| JsNativeError::syntax().with_message(error.to_string()))?;
        let mut parser = Parser::new(Source::from_utf16(&units));
        // Without a table the parser reads every function now.
        let goal = Goal::Script { strict };
        let (mut keep, mut earlier, mut wanted) = (None, None, None);
        if let Some((functions, reading)) = context.read_before.table(group, &units, goal) {
            match reading {
                Reading::Alone => {}
                Reading::New(new) => {
                    wanted = Some(new.wanted(&functions));
                    keep = Some((new, functions.clone()));
                }
                Reading::Again {
                    wanted: again,
                    text,
                    whole,
                } => {
                    if let Some(code) = whole {
                        let whole = KeptWhole {
                            code,
                            wanted: again.clone(),
                        };
                        if whole.has_options(context.optimizer_options()) {
                            // The text was parsed before, so it has no errors.
                            whole.declare_names(realm.scope());
                            return Ok(Self::new(ScriptPhase::Kept(whole), text, path, realm));
                        }
                    }
                    wanted = Some(again);
                    earlier = Some(text);
                }
            }
            parser.set_functions(functions);
        }
        let (phase, source) = Self::read(parser, strict, &realm, wanted, context)?;
        let source_text = SourceText::new_or(source, earlier);
        if let Some((key, functions)) = keep {
            context
                .read_before
                .keep(key, functions, &units, &source_text);
        }
        Ok(Self::new(phase, source_text, path, realm))
    }

    fn new(
        phase: ScriptPhase,
        source_text: SourceText,
        path: Option<PathBuf>,
        realm: Realm,
    ) -> Self {
        Self {
            inner: Gc::new(Inner {
                realm,
                phase: GcRefCell::new(phase),
                source_text,
                loaded_modules: GcRefCell::default(),
                host_defined: HostDefined::default(),
                path: path.map(Rc::from),
                host_data: std::cell::OnceCell::new(),
            }),
        }
    }

    /// Parses the script. If its code is `wanted`, it is to be kept when it is compiled.
    fn read<R: ReadChar>(
        mut parser: Parser<'_, R>,
        strict: bool,
        realm: &Realm,
        wanted: Option<Wanted>,
        context: &mut Context,
    ) -> JsResult<(ScriptPhase, boa_ast::SourceText)> {
        parser.set_identifier(context.next_parser_identifier());
        if strict {
            parser.set_strict();
        }
        let scope = realm.scope();
        let (result, parsed) = Parsed::note(wanted, scope, || {
            parser.parse_script_without_indices(scope, context.interner_mut())
        });
        let (mut code, source) = result?;
        let parsed = parsed.filter(|_| !parser.has_tagged_templates());
        boa_ast::stack::with_tree_room(|| {
            if context.optimizer_options().is_empty() {
                code.index_scopes(scope, &mut ());
            } else {
                let mut optimizer = Optimizer::new(context);
                code.index_scopes(scope, &mut optimizer);
                optimizer.report();
            }
        });
        Ok((ScriptPhase::Ast(DeepTree::new(code), parsed), source))
    }

    /// Parses a script whose code was kept.
    fn read_again(&self, kept: &KeptWhole, context: &mut Context) -> JsResult<ScriptPhase> {
        let text = self.get_source();
        let units = text.units();
        let mut parser = Parser::new(Source::from_utf16(&units));
        parser.set_functions(kept.wanted.table.clone());
        let strict = matches!(kept.wanted.key.3, Goal::Script { strict: true });
        let wanted = Some(kept.wanted.clone());
        Self::read(parser, strict, &self.inner.realm, wanted, context).map(|read| read.0)
    }

    /// Compiles the codeblock of this script.
    ///
    /// This is a no-op if this has been called previously.
    pub fn codeblock(&self, context: &mut Context) -> JsResult<Gc<CodeBlock>> {
        let kept = match &*self.inner.phase.borrow() {
            ScriptPhase::Codeblock(codeblock) => return Ok(codeblock.clone()),
            ScriptPhase::Ast(..) => None,
            ScriptPhase::Kept(kept) => Some(kept.clone()),
        };
        if let Some(kept) = kept {
            let realm = &self.inner.realm;
            let path = self.shared_path().into();
            let taken = kept.take(&self.inner.source_text, &path, realm.scope(), context)?;
            if let Some(taken) = taken {
                #[cfg(debug_assertions)]
                {
                    let read = self.read_again(&kept, context)?;
                    let ScriptPhase::Ast(source, _) = &read else {
                        unreachable!("it was parsed");
                    };
                    let made = self.compile(source, None, context)?;
                    assert_same(&taken.code, &made);
                }
                let code = taken.code;
                context.read_before.note_whole(
                    &kept.wanted,
                    &self.inner.source_text,
                    &code,
                    taken.once,
                );
                *self.inner.phase.borrow_mut() = ScriptPhase::Codeblock(code.clone());
                return Ok(code);
            }
            let read = self.read_again(&kept, context)?;
            *self.inner.phase.borrow_mut() = read;
        }

        let cb = {
            let phase = self.inner.phase.borrow();
            let ScriptPhase::Ast(source, parsed) = &*phase else {
                unreachable!("the script was parsed and not compiled");
            };
            self.compile(source, parsed.as_deref(), context)?
        };

        *self.inner.phase.borrow_mut() = ScriptPhase::Codeblock(cb.clone());

        Ok(cb)
    }

    /// Compiles the script `source`. Others can take its code if there is a `parsed`.
    fn compile(
        &self,
        source: &boa_ast::Script,
        parsed: Option<&Parsed>,
        context: &mut Context,
    ) -> JsResult<Gc<CodeBlock>> {
        let scope = self.inner.realm.scope();
        let mut annex_b_function_names = Vec::new();
        let mut block_functions = Vec::new();
        let mut decided = Vec::new();

        global_declaration_instantiation_context(
            &mut annex_b_function_names,
            &mut block_functions,
            &mut decided,
            source,
            scope,
            context,
        )?;

        let before = parsed.map(|parsed| {
            let lexs = lexically_declared_names(source)
                .into_iter()
                .map(|name| name.to_js_string(context.interner()));
            let functions = decided.iter().map(|(name, _)| name.clone());
            (parsed, parsed.before_compile(scope, lexs.chain(functions)))
        });

        let spanned_source_text = SpannedSourceText::new_source_only(self.get_source());

        let mut compiler = ByteCompiler::new(
            js_string!("<main>"),
            source.strict(),
            false,
            scope.clone(),
            scope.clone(),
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
        for name in codeblock.global_lexs() {
            let name = codeblock.constant_string(name.name_index as usize);
            scope.set_compiled_now(&name, false);
        }
        let codeblock = Gc::new(codeblock);
        if let Some((parsed, before)) = before {
            let options = context.optimizer_options();
            let once = parsed.once(scope, options, before, decided, None);
            context.read_before.compiled_whole(
                &parsed.wanted,
                &self.inner.source_text,
                &codeblock,
                once,
            );
        }
        Ok(codeblock)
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
