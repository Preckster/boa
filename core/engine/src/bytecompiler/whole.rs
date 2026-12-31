//! The finished top level of a script or module is kept by its text, and copied when the same text is read
//! again in another realm.
//!
//! This file belongs to the topic `whole-scripts` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.
//!
//! What is kept is made as for a function (`same_text.rs`): it holds no cache, no shape, no realm and none of
//! the scopes around it. Like a function, a script leaves only a [`WholeOnce`] with its running code when it is
//! read for the first time. Whoever reads it again makes what is kept from that code.
//!
//! Whoever reads the text again does not parse it. What the compiler makes of a text also follows from what the
//! realm has at two moments, and both are kept in their place:
//!
//! - when a script is parsed, its `let`s, `const`s and classes get their places in the global scope;
//! - when it is compiled, right before it runs or is linked, the compiler asks what the global scope knows of the
//!   names that reach it, and whether functions in blocks can be `var`s too. The answers were noted. If one
//!   differs now, the text is parsed and compiled after all.
//!
//! Not kept: a text with a tagged template outside of the functions that wait (each reading is a site of its own),
//! or with a direct `eval` there.
//!
//! In a build with debug assertions every copy is held against what the compiler makes.

use super::{
    block_function_can_be_var,
    same_text::{AROUND, Block, Copier, Place},
};
use crate::{
    Context, JsResult, JsString, SpannedSourceText,
    module::ModuleEntries,
    optimizer::OptimizerOptions,
    read_before::{Held, Wanted},
    spanned_source_text::SourceText,
    vm::{CodeBlock, source_info::SourcePath},
};
use boa_ast::{
    function::FunctionTable,
    scope::{BindingLocator, NameOutside, Scope, ScopeCopies, ScopeIds},
};
use boa_gc::{Finalize, Gc, Trace};
use std::rc::Rc;

#[cfg(test)]
thread_local! {
    /// How many scripts and modules took the code of an earlier reading on this thread.
    pub(crate) static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The names that reach the global scope, and what the compiler can learn of each.
type Known = Rc<[(JsString, Option<NameOutside>)]>;

/// What the compiler is about to learn of the names, and the unique ID of the last scope that was made before it
/// began.
#[derive(Debug)]
pub(crate) struct BeforeCompile {
    known: Known,
    last: u32,
}

/// For each function in a block of a script whether it could be a `var` too.
type Decided = Rc<[(JsString, bool)]>;

/// A script or module that was parsed. Its code is to be kept.
#[derive(Debug)]
pub(crate) struct Parsed {
    pub(crate) wanted: Wanted,
    names: Vec<JsString>,
    /// The parse gave the scopes of the text the unique IDs after the first of these, up to the second.
    ids: (u32, u32),
}

impl Parsed {
    /// Runs `parse`, which parses the text of `wanted` in the scope `global`. Gives also what is needed to keep its
    /// code, if that is wanted and possible.
    pub(crate) fn note<T>(
        wanted: Option<Wanted>,
        global: &Scope,
        parse: impl FnOnce() -> T,
    ) -> (T, Option<Box<Self>>) {
        let Some(wanted) = wanted else {
            return (parse(), None);
        };
        let after = global.last_unique_id();
        let (result, names) = global.with_names_outside(parse);
        let ids = (after, global.last_unique_id());
        let parsed = names.map(|names| Box::new(Self { wanted, names, ids }));
        (result, parsed)
    }

    /// What the compiler is about to learn of the names of the text, and of `more`. Call it right before the text is
    /// compiled.
    pub(crate) fn before_compile(
        &self,
        global: &Scope,
        more: impl Iterator<Item = JsString>,
    ) -> BeforeCompile {
        let known = self
            .names
            .iter()
            .cloned()
            .chain(more)
            .map(|name| {
                let known = global.name_outside(&name);
                (name, known)
            })
            .collect();
        BeforeCompile {
            known,
            last: global.last_unique_id(),
        }
    }

    /// What goes with the code that the compiler has just made. `before` and `decided` are what it was told.
    pub(crate) fn once(
        &self,
        global: &Scope,
        options: OptimizerOptions,
        before: BeforeCompile,
        decided: Vec<(JsString, bool)>,
        module: Option<WholeModule>,
    ) -> WholeOnce {
        WholeOnce {
            global: global.clone(),
            options,
            known: before.known,
            decided: decided.into(),
            module,
            // A module is compiled when it is linked. What was read since its parse is not of it.
            ids: ScopeIds::of_two(self.ids, (before.last, global.last_unique_id())),
        }
    }
}

/// What is needed to make a [`WholeCode`] of the code of a script or module, beside that code and its text. It
/// goes when the code goes.
#[derive(Debug, Trace, Finalize)]
// SAFETY: Nothing in it is traced.
#[boa_gc(unsafe_empty_trace)]
pub(crate) struct WholeOnce {
    global: Scope,
    options: OptimizerOptions,
    known: Known,
    decided: Decided,
    module: Option<WholeModule>,
    /// The unique IDs of the scopes of the text.
    ids: ScopeIds,
}

/// What only a module has.
#[derive(Debug)]
pub(crate) struct WholeModule {
    pub(crate) entries: Rc<ModuleEntries>,
    /// The scope of the module.
    pub(crate) scope: Scope,
    /// The functions that are there before the module runs: their numbers in the constants, and their names.
    pub(crate) functions: Box<[(u32, BindingLocator)]>,
}

/// The code of the top level of a script or module, for others with the same text.
#[derive(Debug)]
pub(crate) struct WholeCode {
    code: Block,
    options: OptimizerOptions,
    known: Known,
    decided: Decided,
    /// The `let`s, `const`s and classes of a script, and which are not a `const`.
    lexs: Box<[(JsString, bool)]>,
    module: Option<WholeModule>,
    /// Stands for the global scope.
    around: Scope,
    /// The unique IDs of the scopes of the text.
    ids: ScopeIds,
    held: Held,
}

impl WholeCode {
    /// `code` is what the compiler made of the script or module with the text `source`, whose functions are in
    /// `table`. It can have run since. `None` if something in it cannot be copied.
    pub(crate) fn new(
        code: &CodeBlock,
        once: &WholeOnce,
        source: &SourceText,
        table: &Rc<FunctionTable>,
    ) -> Option<Self> {
        let ids = once.ids;
        let source = SpannedSourceText::new_source_only(source.held_by(true));
        let mut copier = Copier {
            scopes: ScopeCopies::detached(once.global.clone(), ids),
            place: Place::Whole(table),
            source: &source,
            // Whoever takes the code has a path of its own.
            path: &SourcePath::None,
        };
        let block = copier.keep(code)?;
        let module = match &once.module {
            Some(module) => Some(WholeModule {
                entries: module.entries.clone(),
                scope: copier.scopes.scope(&module.scope)?,
                functions: module.functions.clone(),
            }),
            None => None,
        };
        let lexs: Box<[_]> = code
            .global_lexs()
            .iter()
            .map(|lex| (code.constant_string(lex.name_index as usize), lex.mutable))
            .collect();
        let (known, decided) = (once.known.clone(), once.decided.clone());
        let of_scopes = copier.scopes.names();
        let mut names: Vec<_> = known.iter().map(|(name, _)| name).collect();
        names.extend(decided.iter().map(|(name, _)| name));
        names.extend(&of_scopes);
        let bytes = size_of::<Self>()
            + block.bytes(&mut names)
            + AROUND
            + copier.scopes.heap_size()
            + size_of_val(&*known)
            + size_of_val(&*lexs)
            + size_of_val(&*decided)
            + module.as_ref().map_or(0, |module| {
                module.entries.heap_size() + size_of_val(&*module.functions)
            });
        let held = Held::new(bytes, names);
        Some(Self {
            code: block,
            options: once.options,
            known,
            decided,
            lexs,
            module,
            around: copier.scopes.around().clone(),
            ids,
            held,
        })
    }

    /// About what this holds, without the source and its table.
    pub(crate) const fn held(&self) -> &Held {
        &self.held
    }
}

/// The code of an earlier reading of a script or module that was just read again.
#[derive(Clone, Debug)]
pub(crate) struct KeptWhole {
    pub(crate) code: Rc<WholeCode>,
    /// If the text has to be compiled after all, that code is kept in place of this.
    pub(crate) wanted: Wanted,
}

impl KeptWhole {
    /// Whether the code was made with these options.
    pub(crate) fn has_options(&self, options: OptimizerOptions) -> bool {
        self.code.options == options
    }

    /// Does what the parser does to the global scope when it reads the script.
    pub(crate) fn declare_names(&self, global: &Scope) {
        for (name, mutable) in &self.code.lexs {
            global.create_script_binding(name.clone(), *mutable);
        }
    }

    /// What only a module has.
    pub(crate) fn module(&self) -> Option<&WholeModule> {
        self.code.module.as_ref()
    }

    /// The code for the script or module with the text `source` in another realm, with the scope `global`, and the
    /// scope and the functions of a module. `None` if the compiler would make something else now.
    ///
    /// # Errors
    ///
    /// What the global object throws when it is asked about a name, as the compiler would.
    pub(crate) fn take(
        &self,
        source: &SourceText,
        path: &SourcePath,
        global: &Scope,
        context: &mut Context,
    ) -> JsResult<Option<TakenWhole>> {
        let kept = &*self.code;
        if !self.has_options(context.optimizer_options()) {
            return Ok(None);
        }
        for (name, before) in kept.decided.iter() {
            if block_function_can_be_var(name, global, context)? != *before {
                return Ok(None);
            }
        }
        if kept
            .known
            .iter()
            .any(|(name, before)| global.name_outside(name) != *before)
        {
            return Ok(None);
        }
        Ok(self.copy(source, path, global))
    }

    fn copy(&self, source: &SourceText, path: &SourcePath, global: &Scope) -> Option<TakenWhole> {
        let kept = &*self.code;
        let source = SpannedSourceText::new_source_only(source.clone());
        let before = global.last_unique_id();
        let mut copier = Copier {
            scopes: ScopeCopies::new(kept.around.clone(), global.clone(), kept.ids)?,
            place: Place::Whole(&self.wanted.table),
            source: &source,
            path,
        };
        let code = copier.code(&kept.code, kept.code.name())?;
        let module = match &kept.module {
            Some(module) => {
                let scope = copier.scopes.scope(&module.scope)?;
                let functions = module
                    .functions
                    .iter()
                    .map(|(index, locator)| Some((*index, copier.scopes.locator(locator)?)))
                    .collect::<Option<_>>()?;
                Some(WholeModule {
                    entries: module.entries.clone(),
                    scope,
                    functions,
                })
            }
            None => None,
        };
        #[cfg(test)]
        TAKEN.set(TAKEN.get() + 1);
        let once = WholeOnce {
            global: global.clone(),
            options: kept.options,
            known: kept.known.clone(),
            decided: kept.decided.clone(),
            module,
            ids: ScopeIds::new(before, global.last_unique_id()),
        };
        Some(TakenWhole { code, once })
    }
}

/// A copy for one realm.
#[derive(Debug)]
pub(crate) struct TakenWhole {
    pub(crate) code: Gc<CodeBlock>,
    pub(crate) once: WholeOnce,
}

impl TakenWhole {
    /// What only a module has.
    pub(crate) fn module(&self) -> Option<&WholeModule> {
        self.once.module.as_ref()
    }
}
