//! The finished code of a function is kept by its text, and copied when a function with the same text is
//! called for the first time somewhere else.
//!
//! This file belongs to the topic `same-text` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.
//!
//! The frames of a page run the same scripts, and different scripts of a page hold the same functions.
//! What the compiler makes of a function follows from its text, from how the code around it is read
//! (strict, in a module, ...) and from what the names mean that it takes from outside. If all of that is
//! the same, the code differs only in where things are: the places in the source, the numbers of the
//! functions in it, and the scopes. A copy with these put right is much cheaper than to parse, analyse and
//! compile the text again.
//!
//! What is kept is a [`Block`] and not a code block that runs, so it holds no cache, no shape, no function that
//! was compiled later, and none of the scopes around the function. What never changes belongs to it and to the
//! running code together, and nothing in it is for the collector to look at.
//!
//! Most functions are compiled once and never again, so the first time makes no block. It leaves a
//! [`CompiledOnce`] with the running code, which goes when that goes. The second time makes the block from the
//! running code, or compiles again if the page has left.
//!
//! In a build with debug assertions every copy is held against what the compiler makes.

use super::{FunctionCompiler, LateFunction};
use crate::{
    JsBigInt, SpannedSourceText,
    builtins::function::ThisMode,
    environments::GlobalNameCache,
    optimizer::OptimizerOptions,
    read_before::{Held, ReaderGroup},
    spanned_source_text::SourceText,
    vm::{
        CodeBlock, CodeBlockFlags, Constant, GlobalFunctionBinding, GlobalLexicalBinding, Handler,
        InlineCache, LiteralKeys, OperatorBody,
        opcode::Bytecode,
        source_info::{Entry, SourceInfo, SourceMap, SourcePath},
    },
};
use boa_ast::{
    LinearPosition, LinearSpan, Position,
    function::{FormalParameterList, FunctionTable, LateBody},
    scope::{BindingLocator, NameOutside, Scope, ScopeCopies, ScopeIds},
    stack,
};
use boa_gc::{Finalize, Gc, GcRefCell, Trace};
use boa_string::{JsStr, JsStrVariant, JsString};
use rustc_hash::FxHasher;
use std::{cell::Cell, hash::Hasher, rc::Rc};
use thin_vec::ThinVec;

/// Who may take the code, the hash of the text of a function and its length. The last two only find the code:
/// the text decides.
pub(crate) type Key = (ReaderGroup, u64, usize);

/// The key of a function, if its code can be kept or copied at all.
pub(super) fn key(function: &LateFunction, group: ReaderGroup) -> Option<Key> {
    let text = text(&function.compiler, &function.body)?;
    Some((group, hash(text), text.len()))
}

/// The same for the same code units, whether the source has one byte or two for each.
fn hash(text: JsStr<'_>) -> u64 {
    const BLOCK: usize = 64;
    let mut hasher = FxHasher::default();
    match text.variant() {
        JsStrVariant::Latin1(text) => {
            let mut wide = [0_u16; BLOCK];
            for block in text.chunks(BLOCK) {
                for (to, &from) in wide.iter_mut().zip(block) {
                    *to = u16::from(from);
                }
                hasher.write(bytemuck::cast_slice(&wide[..block.len()]));
            }
        }
        JsStrVariant::Utf16(text) => {
            for block in text.chunks(BLOCK) {
                hasher.write(bytemuck::cast_slice(block));
            }
        }
    }
    hasher.finish()
}

/// The whole text of a function, with its parameters.
fn text<'a>(compiler: &'a FunctionCompiler, body: &LateBody) -> Option<JsStr<'a>> {
    let span = compiler.spanned_source_text.span()?;
    let place = body.function();
    // The places in the source are moved by how far the `{` is from the other one, so that has to be at the
    // same place in the text.
    let whole = span.start().pos() <= place.open as usize && span.end().pos() == place.end as usize;
    whole
        .then(|| compiler.spanned_source_text.to_code_points())
        .flatten()
}

/// About what the scope takes that stands for the one around a kept function.
pub(super) const AROUND: usize = 256;

/// What is kept of a [`CodeBlock`]: all that follows from the text, and nothing that belongs to a realm.
#[derive(Debug)]
pub(super) struct Block {
    flags: CodeBlockFlags,
    length: u32,
    parameter_length: u32,
    register_count: u32,
    this_mode: ThisMode,
    mapped_arguments: ThinVec<Option<u32>>,
    bytecode: Bytecode,
    constants: Box<[KeptConstant]>,
    bindings: Box<[BindingLocator]>,
    /// How many of the names in `bindings` have a cache.
    global_names: usize,
    handlers: ThinVec<Handler>,
    /// The name of each inline cache.
    caches: Box<[JsString]>,
    places: Option<Rc<[Entry]>>,
    name: JsString,
    span: Option<LinearSpan>,
    /// Its text is that of the kept source, and `compiled` is empty.
    late: Option<Box<LateFunction>>,
    operator_body: Option<Box<OperatorBody>>,
    /// Only the top level of a script has any.
    globals: Option<Box<Globals>>,
}

/// What a script declares in the global scope and on the global object, as in the [`CodeBlock`].
#[derive(Debug)]
struct Globals {
    lexs: Box<[GlobalLexicalBinding]>,
    fns: Box<[GlobalFunctionBinding]>,
    vars: Box<[u32]>,
    block_fns: Box<[u32]>,
}

/// What is kept of a [`Constant`].
#[derive(Debug)]
enum KeptConstant {
    String(JsString),
    Function(Box<Block>),
    BigInt(JsBigInt),
    Scope(Scope),
    Keys(Rc<[JsString]>),
}

impl Drop for Block {
    fn drop(&mut self) {
        // A function in a function comes back here.
        if !self.constants.is_empty() {
            let constants = std::mem::take(&mut self.constants);
            stack::with_room(|| drop(constants));
        }
    }
}

/// All that has to be the same for a function that takes the code of another, but the code.
#[derive(Debug, Trace, Finalize)]
// SAFETY: Nothing in it is traced.
#[boa_gc(unsafe_empty_trace)]
pub(crate) struct CompiledOnce {
    /// The function that was compiled.
    compiler: FunctionCompiler,
    body: LateBody,
    options: OptimizerOptions,
    /// The names that it takes from outside, and what the compiler knew of them.
    names: Rc<[(JsString, Option<NameOutside>)]>,
    /// The unique IDs of the scopes of the function.
    ids: ScopeIds,
}

impl CompiledOnce {
    /// Of `function`, which was just compiled and whose scopes got the unique IDs `ids`. `None` if no other
    /// function may take its code.
    pub(super) fn new(
        function: &LateFunction,
        options: OptimizerOptions,
        ids: ScopeIds,
    ) -> Option<Self> {
        let body = &function.body;
        let scope = body.scope()?;
        let text = text(&function.compiler, body)?;
        let head = text.len() - (body.function().end - body.function().open) as usize;
        // A tagged template has a number that is its own in one reading of the text. The caller has looked
        // for one in the body. In the parameters any template will do.
        if text
            .get(..head)
            .expect("the head is a part of the text")
            .contains(b'`')
            || body.has_open_names()
            || scope.is_below_direct_eval()
        {
            return None;
        }
        let names = body
            .table
            .names_from_outside(body.index)
            .map(|name| (name.clone(), scope.name_outside(name)))
            .collect();
        Some(Self {
            compiler: function.compiler.clone(),
            body: body.clone(),
            options,
            names,
            ids,
        })
    }

    /// The source that the function is in.
    pub(crate) fn source(&self) -> SourceText {
        self.compiler.spanned_source_text.source_text()
    }

    /// The functions of that source.
    pub(crate) fn table(&self) -> &Rc<FunctionTable> {
        &self.body.table
    }
}

/// The code of a function, for others with the same text.
#[derive(Debug)]
pub(crate) struct KeptCode {
    code: Block,
    /// Its scope only stands for the one around the function.
    of: CompiledOnce,
    held: Held,
}

impl KeptCode {
    /// `code` is what the compiler made of the function `of`. It can have run since. `None` if something in it
    /// cannot be copied.
    pub(crate) fn new(code: &CodeBlock, of: &CompiledOnce) -> Option<Self> {
        let body = &of.body;
        let source = of.compiler.spanned_source_text.for_keeping();
        // The function that takes the code has a path of its own.
        let path = SourcePath::None;
        let mut copier = Copier {
            scopes: ScopeCopies::detached(body.scope()?.clone(), of.ids),
            place: Place::Function {
                from: body,
                to: body,
            },
            source: &source,
            path: &path,
        };
        let code = copier.keep(code)?;
        let of_scopes = copier.scopes.names();
        let mut names: Vec<_> = of.names.iter().map(|(name, _)| name).collect();
        names.extend(&of_scopes);
        let bytes = size_of::<Self>()
            + size_of_val(&*of.names)
            + code.bytes(&mut names)
            + AROUND
            + copier.scopes.heap_size();
        let held = Held::new(bytes, names);
        let around = copier.scopes.around().clone();
        let of = CompiledOnce {
            compiler: of.compiler.moved(source.clone(), SourcePath::None)?,
            body: body.moved(body.table.clone(), body.index, body.start, around),
            options: of.options,
            names: of.names.clone(),
            ids: of.ids,
        };
        Some(Self { code, of, held })
    }

    /// The source that the function is in. All of it stays as long as the code is kept.
    pub(crate) fn source(&self) -> SourceText {
        self.of.source()
    }

    /// The functions of that source, which stay too.
    pub(crate) fn table(&self) -> &FunctionTable {
        &self.of.body.table
    }

    /// About what this holds, without the source and its table.
    pub(crate) const fn held(&self) -> &Held {
        &self.held
    }

    /// The code for `function`, whose key is the same, and the unique IDs of its scopes as in [`CompiledOnce`].
    pub(crate) fn copy_for(
        &self,
        function: &LateFunction,
        options: OptimizerOptions,
    ) -> Option<(Gc<CodeBlock>, ScopeIds)> {
        let of = &self.of;
        let (from, to) = (&of.body, &function.body);
        let (scope_from, scope_to) = (from.scope()?, to.scope()?);
        if of.options != options
            || !from.is_read_like(to)
            || !of.compiler.is_like(&function.compiler)
            || text(&of.compiler, from)? != text(&function.compiler, to)?
            || scope_to.is_below_direct_eval()
            || of
                .names
                .iter()
                .any(|(name, known)| scope_to.name_outside(name) != *known)
        {
            return None;
        }
        let before = scope_to.last_unique_id();
        let mut copier = Copier {
            scopes: ScopeCopies::new(scope_from.clone(), scope_to.clone(), of.ids)?,
            place: Place::Function { from, to },
            source: &function.compiler.spanned_source_text,
            path: function.compiler.path(),
        };
        let code = copier.code(&self.code, function.compiler.function_name())?;
        Some((code, ScopeIds::new(before, scope_to.last_unique_id())))
    }

    /// What lets others take the code that [`Self::copy_for`] gave `function`, with these `ids`.
    pub(crate) fn once_for(&self, function: &LateFunction, ids: ScopeIds) -> CompiledOnce {
        CompiledOnce {
            compiler: function.compiler.clone(),
            body: function.body.clone(),
            options: self.of.options,
            names: self.of.names.clone(),
            ids,
        }
    }
}

/// What is copied, and to where.
#[derive(Clone, Copy)]
pub(super) enum Place<'a> {
    Function {
        from: &'a LateBody,
        to: &'a LateBody,
    },
    /// All of a script or module, for the same text. These are its functions.
    Whole(&'a Rc<FunctionTable>),
}

/// Puts right what depends on the place of a function.
pub(super) struct Copier<'a> {
    pub(super) scopes: ScopeCopies,
    pub(super) place: Place<'a>,
    /// Any part of the text that the other function is in.
    pub(super) source: &'a SpannedSourceText,
    pub(super) path: &'a SourcePath,
}

impl Copier<'_> {
    /// Whether the two are one function of one text, read again in another realm.
    fn is_same_place(&self) -> bool {
        match self.place {
            Place::Function { from, to } => {
                Rc::ptr_eq(&from.table, &to.table) && from.index == to.index
            }
            Place::Whole(_) => true,
        }
    }

    /// The number of a function inside this one, whose number is `index`.
    fn index(&self, index: usize) -> usize {
        match self.place {
            Place::Function { from, to } => index.wrapping_sub(from.index).wrapping_add(to.index),
            Place::Whole(_) => index,
        }
    }

    fn linear(&self, position: LinearPosition) -> LinearPosition {
        let Place::Function { from, to } = self.place else {
            return position;
        };
        let (from, to) = (from.function().open, to.function().open);
        LinearPosition::new(
            position
                .pos()
                .wrapping_sub(from as usize)
                .wrapping_add(to as usize),
        )
    }

    /// A column says how far it is to the start of the line. So it is moved only in the line of the `{`. In a
    /// line before that one it cannot be said by how much.
    fn position(&self, position: Position) -> Option<Position> {
        // The `{` can be at the same line and column though what is before it has moved.
        if self.is_same_place() {
            return Some(position);
        }
        let Place::Function { from, to } = self.place else {
            return Some(position);
        };
        let (from, to) = (from.start, to.start);
        if position.line_number() < from.line_number() {
            return None;
        }
        let line = position.line_number() - from.line_number() + to.line_number();
        let column = if position.line_number() == from.line_number() {
            (position.column_number() + to.column_number()).checked_sub(from.column_number())?
        } else {
            position.column_number()
        };
        (column > 0).then(|| Position::new(line, column))
    }

    fn text(&self, span: Option<LinearSpan>) -> SpannedSourceText {
        match span {
            Some(span) => self.source.with_span(LinearSpan::new(
                self.linear(span.start()),
                self.linear(span.end()),
            )),
            None => self.source.clone_only_source(),
        }
    }

    /// What is to be kept of `code`, which the compiler has just made.
    pub(super) fn keep(&mut self, code: &CodeBlock) -> Option<Block> {
        // A function in a function comes back here.
        stack::with_room(|| self.keep_unchecked(code))
    }

    fn keep_unchecked(&mut self, code: &CodeBlock) -> Option<Block> {
        let declares_nothing = code.global_lexs.is_empty()
            && code.global_fns.is_empty()
            && code.global_vars.is_empty()
            && code.global_block_fns.is_empty();
        debug_assert!(
            declares_nothing || matches!(self.place, Place::Whole(_)),
            "only a script declares names of the global object"
        );
        let globals = (!declares_nothing).then(|| {
            Box::new(Globals {
                lexs: code.global_lexs.clone(),
                fns: code.global_fns.clone(),
                vars: code.global_vars.clone(),
                block_fns: code.global_block_fns.clone(),
            })
        });
        let constants = code
            .constants
            .iter()
            .map(|constant| {
                Some(match constant {
                    Constant::String(text) => KeptConstant::String(text.clone()),
                    Constant::BigInt(number) => KeptConstant::BigInt(number.clone()),
                    Constant::Function(code) => KeptConstant::Function(Box::new(self.keep(code)?)),
                    Constant::Scope(scope) => KeptConstant::Scope(self.scopes.scope(scope)?),
                    Constant::Keys(keys) => KeptConstant::Keys(keys.shared_names()),
                })
            })
            .collect::<Option<_>>()?;
        let late = match &code.late {
            Some(late) => Some(Box::new(self.late(late)?)),
            None => None,
        };
        Some(Block {
            flags: code.flags.get(),
            length: code.length,
            parameter_length: code.parameter_length,
            register_count: code.register_count,
            this_mode: code.this_mode.clone(),
            mapped_arguments: code.mapped_arguments_binding_indices.clone(),
            bytecode: code.bytecode.clone(),
            constants,
            bindings: code.bindings.clone(),
            global_names: code.global_names.len(),
            handlers: code.handlers.clone(),
            caches: code.ic.iter().map(|cache| cache.name.clone()).collect(),
            places: code.source_info.map().shared_entries(),
            name: code.name().clone(),
            span: code.source_info.text_spanned().span(),
            late,
            operator_body: code.operator_body.clone(),
            globals,
        })
    }

    /// The code block for a function, with caches of its own.
    pub(super) fn code(&mut self, code: &Block, name: &JsString) -> Option<Gc<CodeBlock>> {
        // A function in a function comes back here.
        stack::with_room(|| self.code_unchecked(code, name))
    }

    fn code_unchecked(&mut self, code: &Block, name: &JsString) -> Option<Gc<CodeBlock>> {
        let constants = code
            .constants
            .iter()
            .map(|constant| {
                Some(match constant {
                    KeptConstant::String(text) => Constant::String(text.clone()),
                    KeptConstant::BigInt(number) => Constant::BigInt(number.clone()),
                    KeptConstant::Function(code) => {
                        Constant::Function(self.code(code, &code.name)?)
                    }
                    KeptConstant::Scope(scope) => Constant::Scope(self.scopes.scope(scope)?),
                    KeptConstant::Keys(names) => {
                        Constant::Keys(Box::new(LiteralKeys::new(names.clone())))
                    }
                })
            })
            .collect::<Option<_>>()?;
        let late = match &code.late {
            Some(late) => Some(Box::new(self.late(late)?)),
            None => None,
        };
        let globals = code.globals.as_deref();
        let bindings = code
            .bindings
            .iter()
            .map(|locator| self.scopes.locator(locator))
            .collect::<Option<_>>()?;
        Some(Gc::new(CodeBlock {
            flags: Cell::new(code.flags),
            length: code.length,
            parameter_length: code.parameter_length,
            register_count: code.register_count,
            this_mode: code.this_mode.clone(),
            mapped_arguments_binding_indices: code.mapped_arguments.clone(),
            bytecode: code.bytecode.clone(),
            constants,
            bindings,
            global_names: vec![GlobalNameCache::default(); code.global_names].into_boxed_slice(),
            handlers: code.handlers.clone(),
            ic: code.caches.iter().cloned().map(InlineCache::new).collect(),
            source_info: SourceInfo::new(self.places(code)?, name.clone(), self.text(code.span)),
            global_lexs: globals.map(|all| all.lexs.clone()).unwrap_or_default(),
            global_fns: globals.map(|all| all.fns.clone()).unwrap_or_default(),
            global_vars: globals.map(|all| all.vars.clone()).unwrap_or_default(),
            global_block_fns: globals.map(|all| all.block_fns.clone()).unwrap_or_default(),
            debug_id: CodeBlock::get_next_codeblock_id(),
            late,
            operator_body: code.operator_body.clone(),
            #[cfg(feature = "trace")]
            traced: Cell::new(false),
        }))
    }

    /// Where the instructions are in the source.
    fn places(&self, code: &Block) -> Option<SourceMap> {
        let path = self.path.clone();
        if self.is_same_place() {
            return Some(SourceMap::of_shared(code.places.clone(), path));
        }
        let entries = code
            .places
            .iter()
            .flat_map(|entries| entries.iter())
            .map(|entry| {
                let position = match entry.position() {
                    Some(position) => Some(self.position(position)?),
                    None => None,
                };
                Some(Entry {
                    pc: entry.pc(),
                    position,
                })
            })
            .collect::<Option<_>>()?;
        Some(SourceMap::new(entries, path))
    }

    /// A function in the function that was not called when it was compiled.
    fn late(&mut self, late: &LateFunction) -> Option<LateFunction> {
        // The tree of its parameters has places in it that cannot be moved, but plain names need none.
        if !(late.parameters.is_simple() || self.is_same_place()) {
            return None;
        }
        let index = self.index(late.body.index);
        let table = match self.place {
            Place::Function { to, .. } => &to.table,
            Place::Whole(table) => table,
        };
        let (from, to) = (late.body.function(), table.functions().get(index)?);
        let is_there = |from: u32, to: u32| {
            self.linear(LinearPosition::new(from as usize)) == LinearPosition::new(to as usize)
        };
        if !is_there(from.open, to.open) || !is_there(from.end, to.end) || from.flags != to.flags {
            return None;
        }
        let start = self.position(late.body.start)?;
        let scope = self.scopes.scope(late.body.scope()?)?;
        let text = self.text(late.compiler.spanned_source_text.span());
        Some(LateFunction {
            compiler: late.compiler.moved(text, self.path.clone())?,
            parameters: late.parameters.clone(),
            body: late.body.moved(table.clone(), index, start, scope.clone()),
            // The compiler sets both to a scope of the function before it looks at them.
            variable_scope: scope.clone(),
            lexical_scope: scope,
            compiled: GcRefCell::new(None),
        })
    }
}

impl Block {
    /// The name of the function.
    pub(super) const fn name(&self) -> &JsString {
        &self.name
    }

    /// About how many bytes this holds, without its scopes, its source and the table of that. The strings are not
    /// in it but are added to `strings`, since blocks share them. What the running code has a part in is counted
    /// whole: that code can go at any time.
    pub(super) fn bytes<'a>(&'a self, strings: &mut Vec<&'a JsString>) -> usize {
        /// What the counts and the lengths of the parts take.
        const HEADS: usize = 128;
        /// A tree of parameters that are more than names takes up to this for each code unit of their text.
        const TREE: usize = 64;

        strings.push(&self.name);
        strings.extend(self.bindings.iter().map(BindingLocator::name));
        strings.extend(&self.caches);
        let constants: usize = self
            .constants
            .iter()
            .map(|constant| match constant {
                KeptConstant::String(text) => {
                    strings.push(text);
                    0
                }
                KeptConstant::BigInt(number) => {
                    usize::try_from(number.as_inner().bits() / 8).unwrap_or(usize::MAX / 2) + HEADS
                }
                KeptConstant::Function(code) => stack::with_room(|| code.bytes(strings)),
                // Counted where they were copied.
                KeptConstant::Scope(_) => 0,
                KeptConstant::Keys(keys) => {
                    strings.extend(keys.iter());
                    size_of_val(&**keys)
                }
            })
            .sum();
        let late = self.late.as_ref().map_or(0, |late| {
            let parameters: &FormalParameterList = &late.parameters;
            let head = if parameters.is_simple() {
                0
            } else {
                let start = late.compiler.spanned_source_text.span();
                let start = start.map_or(0, |span| span.start().pos());
                (late.body.function().open as usize).saturating_sub(start)
            };
            size_of::<LateFunction>()
                + size_of_val(parameters)
                + size_of_val(parameters.as_ref())
                + head * TREE
        });
        size_of::<Self>()
            + HEADS
            + self.places.as_deref().map_or(0, size_of_val)
            + self.bytecode.bytes.len()
            + size_of_val(&*self.constants)
            + constants
            + size_of_val(&*self.bindings)
            + size_of_val(&*self.handlers)
            + size_of_val(&*self.caches)
            + size_of_val(&*self.mapped_arguments)
            + self
                .operator_body
                .as_ref()
                .map_or(0, |_| size_of::<OperatorBody>())
            + self.globals.as_ref().map_or(0, |all| {
                size_of::<Globals>()
                    + size_of_val(&*all.lexs)
                    + size_of_val(&*all.fns)
                    + size_of_val(&*all.vars)
                    + size_of_val(&*all.block_fns)
            })
            + late
    }
}

/// Stops if a copy is not what the compiler makes.
#[cfg(debug_assertions)]
pub(crate) fn assert_same(copy: &CodeBlock, made: &CodeBlock) {
    if let Some(what) = stack::with_room(|| difference(copy, made)) {
        panic!(
            "the copied code of `{}` has other {what}:\n{copy}\n{made}",
            made.name().to_std_string_escaped()
        );
    }
}

/// What differs between two code blocks.
#[cfg(debug_assertions)]
fn difference(a: &CodeBlock, b: &CodeBlock) -> Option<&'static str> {
    let locators = |code: &CodeBlock| -> Vec<_> {
        code.bindings
            .iter()
            .map(|locator| {
                (
                    locator.name().clone(),
                    locator.scope(),
                    locator.binding_index(),
                )
            })
            .collect()
    };
    let handlers = |code: &CodeBlock| -> Vec<_> {
        code.handlers
            .iter()
            .map(|handler| (handler.start, handler.end, handler.environment_count))
            .collect()
    };
    let numbers = |code: &CodeBlock| {
        (
            code.length,
            code.parameter_length,
            code.register_count,
            code.global_names.len(),
            code.global_vars.len(),
            code.flags.get().bits(),
        )
    };
    let globals = |code: &CodeBlock| {
        let lexs: Vec<_> = code
            .global_lexs
            .iter()
            .map(|lex| (lex.name_index, lex.mutable))
            .collect();
        let fns: Vec<_> = code
            .global_fns
            .iter()
            .map(|function| (function.name_index, function.function_index))
            .collect();
        (
            lexs,
            fns,
            code.global_vars.clone(),
            code.global_block_fns.clone(),
        )
    };
    let (text_a, text_b) = (a.source_info.text_spanned(), b.source_info.text_spanned());
    let found = [
        ("global names", globals(a) != globals(b)),
        ("numbers", numbers(a) != numbers(b)),
        ("`this`", a.this_mode != b.this_mode),
        (
            "arguments",
            a.mapped_arguments_binding_indices != b.mapped_arguments_binding_indices,
        ),
        ("instructions", a.bytecode.bytes != b.bytecode.bytes),
        ("bindings", locators(a) != locators(b)),
        ("handlers", handlers(a) != handlers(b)),
        (
            "caches",
            !a.ic
                .iter()
                .map(|c| &c.name)
                .eq(b.ic.iter().map(|c| &c.name)),
        ),
        (
            "places",
            a.source_info.map().entries() != b.source_info.map().entries(),
        ),
        ("path", a.path() != b.path()),
        ("name", a.name() != b.name()),
        (
            "text",
            text_a.span().map(|span| (span.start(), span.end()))
                != text_b.span().map(|span| (span.start(), span.end()))
                || !text_a.has_source_of(text_b),
        ),
        (
            "operator",
            format!("{:?}", a.operator_body) != format!("{:?}", b.operator_body),
        ),
        ("constants", a.constants.len() != b.constants.len()),
    ];
    if let Some((what, _)) = found.into_iter().find(|(_, differs)| *differs) {
        return Some(what);
    }
    for constants in a.constants.iter().zip(&b.constants) {
        match constants {
            (Constant::String(a), Constant::String(b)) if a == b => {}
            (Constant::BigInt(a), Constant::BigInt(b)) if a == b => {}
            (Constant::Scope(a), Constant::Scope(b)) if a.is_like(b) => {}
            (Constant::Keys(a), Constant::Keys(b)) if a.names() == b.names() => {}
            (Constant::Function(a), Constant::Function(b)) => {
                if let Some(what) = stack::with_room(|| difference(a, b)) {
                    return Some(what);
                }
            }
            _ => return Some("constant"),
        }
    }
    match (&a.late, &b.late) {
        (None, None) => None,
        (Some(a), Some(b)) => {
            let same = Rc::ptr_eq(&a.body.table, &b.body.table)
                && a.body.index == b.body.index
                && a.body.start == b.body.start
                && a.body.is_read_like(&b.body)
                && a.compiler.is_like(&b.compiler)
                && a.compiler.function_name() == b.compiler.function_name()
                && a.compiler.path() == b.compiler.path()
                && match (a.body.scope(), b.body.scope()) {
                    (Some(a), Some(b)) => a.is_like(b),
                    _ => false,
                };
            (!same).then_some("late function")
        }
        _ => Some("late function"),
    }
}
