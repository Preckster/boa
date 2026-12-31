//! Functions that are checked when their script is parsed, and parsed when they are first called.
//!
//! This file belongs to the topic `late-parse` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use super::{FormalParameterList, FunctionBody};
use crate::{
    LinearPosition, Position,
    expression::Identifier,
    scope::{FunctionScopes, Scope},
    scope_analyzer::{Rewrite, analyze_late_function, index_late_function},
};
use bitflags::bitflags;
use boa_interner::Interner;
use boa_string::JsString;
use std::rc::Rc;

bitflags! {
    /// What a check of the syntax found out about a function.
    ///
    /// `THIS`, `SUPER_PROPERTY`, `SUPER_CALL` and `NEW_TARGET` count what is in the function and in the
    /// arrow functions in it, `EVAL` what is anywhere in it or directly around it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct LateFlags: u16 {
        /// Its own directives make it strict.
        const STRICT = 1 << 0;
        /// It holds `this`.
        const THIS = 1 << 1;
        /// It holds `super.name` or `super[name]`.
        const SUPER_PROPERTY = 1 << 2;
        /// It holds `super()`.
        const SUPER_CALL = 1 << 3;
        /// It holds `new.target`.
        const NEW_TARGET = 1 << 4;
        /// It holds a direct call of `eval`, or is in a function to which one can add variables.
        const EVAL = 1 << 5;
        /// It is called where it stands.
        const ON_THE_SPOT = 1 << 6;
        /// It is the constructor of a class.
        const CONSTRUCTOR = 1 << 7;
    }
}

/// One function of a [`FunctionTable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckedFunction {
    /// Where the `{` of its body is.
    pub open: u32,
    /// Where the text after its `}` starts.
    pub end: u32,
    /// What is in it.
    pub flags: LateFlags,
    /// The first of its names in the list of the table, and how many there are.
    pub names: (u32, u32),
}

impl CheckedFunction {
    /// Whether the parser may leave this function for later.
    #[must_use]
    pub const fn can_wait(&self) -> bool {
        !self.flags.intersects(
            LateFlags::EVAL
                .union(LateFlags::ON_THE_SPOT)
                .union(LateFlags::CONSTRUCTOR),
        )
    }
}

/// The functions with braces of a script, a module or a function body, sorted by where their body starts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FunctionTable {
    functions: Box<[CheckedFunction]>,
    /// For each function the numbers of the names that it uses and does not declare.
    uses: Box<[u32]>,
    names: Box<[JsString]>,
}

impl FunctionTable {
    /// Creates a table.
    #[must_use]
    pub fn new(
        functions: Box<[CheckedFunction]>,
        uses: Box<[u32]>,
        names: Box<[JsString]>,
    ) -> Self {
        debug_assert!(functions.is_sorted_by_key(|function| function.open));
        Self {
            functions,
            uses,
            names,
        }
    }

    /// About how many bytes the table holds, with the names in it.
    #[must_use]
    pub fn heap_size(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.functions)
            + size_of_val(&*self.uses)
            + size_of_val(&*self.names)
            + self.names.iter().map(JsString::heap_size).sum::<usize>()
    }

    /// The function whose body starts with the `{` at this place, if it can wait.
    #[must_use]
    pub fn find(&self, open: LinearPosition) -> Option<usize> {
        let open = u32::try_from(open.pos()).ok()?;
        let index = self
            .functions
            .binary_search_by_key(&open, |function| function.open)
            .ok()?;
        self.functions[index].can_wait().then_some(index)
    }

    /// The function with this number.
    #[must_use]
    pub fn function(&self, index: usize) -> &CheckedFunction {
        &self.functions[index]
    }

    /// All functions.
    #[must_use]
    pub fn functions(&self) -> &[CheckedFunction] {
        &self.functions
    }

    /// The names that this function takes from outside.
    pub fn names_from_outside(&self, index: usize) -> impl Iterator<Item = &JsString> {
        let (first, count) = self.functions[index].names;
        self.uses[first as usize..(first + count) as usize]
            .iter()
            .map(|name| &self.names[*name as usize])
    }
}

/// What the parser leaves in the place of a body that it did not read, and all that is needed to
/// read it later.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct LateBody {
    /// The functions of the script.
    pub table: Rc<FunctionTable>,
    /// Which of them this is.
    pub index: usize,
    /// Where its `{` is.
    pub start: Position,
    /// Whether the code around it is strict.
    pub strict: bool,
    /// Whether `yield` is an operator in it.
    pub allow_yield: bool,
    /// Whether `await` is an operator in it.
    pub allow_await: bool,
    /// Whether it is in a module.
    pub module: bool,
    /// The rest is what the scope analysis had found when it came to the function.
    pub(crate) scope: Option<Scope>,
    pub(crate) name: Option<Identifier>,
    pub(crate) arrow: bool,
    pub(crate) strict_script: bool,
    pub(crate) eval_code: bool,
    pub(crate) with: bool,
}

impl LateBody {
    /// Creates the place holder of a body.
    #[must_use]
    #[allow(clippy::fn_params_excessive_bools)]
    pub const fn new(
        table: Rc<FunctionTable>,
        index: usize,
        start: Position,
        strict: bool,
        allow_yield: bool,
        allow_await: bool,
        module: bool,
    ) -> Self {
        Self {
            table,
            index,
            start,
            strict,
            allow_yield,
            allow_await,
            module,
            scope: None,
            name: None,
            arrow: false,
            strict_script: false,
            eval_code: false,
            with: false,
        }
    }

    /// The entry of the table.
    #[must_use]
    pub fn function(&self) -> &CheckedFunction {
        self.table.function(self.index)
    }

    /// The scope around the function, once the code around it was analysed.
    #[must_use]
    pub const fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }

    /// Whether `other`, a function with the same text, is read as this one is. What the names mean that the
    /// two take from outside is not looked at.
    #[must_use]
    pub fn is_read_like(&self, other: &Self) -> bool {
        self.function().flags == other.function().flags
            && self.strict == other.strict
            && self.allow_yield == other.allow_yield
            && self.allow_await == other.allow_await
            && self.module == other.module
            && self.name.map(Identifier::sym) == other.name.map(Identifier::sym)
            && self.arrow == other.arrow
            && self.strict_script == other.strict_script
            && self.eval_code == other.eval_code
            && self.with == other.with
    }

    /// Whether the function is inside a `with` or in the text of an `eval`, where a name can come to mean
    /// something else while the code runs.
    #[must_use]
    pub const fn has_open_names(&self) -> bool {
        self.eval_code || self.with
    }

    /// The same function as number `index` of another table, with its `{` at `start` and in `scope`.
    #[must_use]
    pub fn moved(
        &self,
        table: Rc<FunctionTable>,
        index: usize,
        start: Position,
        scope: Scope,
    ) -> Self {
        Self {
            table,
            index,
            start,
            scope: Some(scope),
            ..self.clone()
        }
    }

    /// Analyses the scopes of the function, now that its body is there.
    ///
    /// Gives its scopes and the scope that holds the name of a function expression.
    ///
    /// # Errors
    ///
    /// Any error of the scope analysis, and a variable of the code around the function that this
    /// function uses and that the analysis of that code did not know about.
    pub fn analyze_scope(
        &self,
        parameters: &mut FormalParameterList,
        body: &mut FunctionBody,
        interner: &Interner,
    ) -> Result<(FunctionScopes, Option<Scope>), &'static str> {
        let (mut scopes, mut name_scope) = self.analyze_bindings(parameters, body, interner)?;
        self.index_scopes(parameters, body, &mut scopes, &mut name_scope, &mut ());
        Ok((scopes, name_scope))
    }

    /// The first half of [`Self::analyze_scope`]: the scopes get their bindings.
    /// [`Self::index_scopes`] has to follow before the function is compiled.
    ///
    /// # Errors
    ///
    /// Those of [`Self::analyze_scope`].
    pub fn analyze_bindings(
        &self,
        parameters: &mut FormalParameterList,
        body: &mut FunctionBody,
        interner: &Interner,
    ) -> Result<(FunctionScopes, Option<Scope>), &'static str> {
        analyze_late_function(self, parameters, body, interner)
    }

    /// Gives the scopes that [`Self::analyze_bindings`] made their indices; `rewrite` sees the nodes
    /// on the way.
    pub fn index_scopes<R: Rewrite>(
        &self,
        parameters: &mut FormalParameterList,
        body: &mut FunctionBody,
        scopes: &mut FunctionScopes,
        name_scope: &mut Option<Scope>,
        rewrite: &mut R,
    ) {
        index_late_function(self, parameters, body, scopes, name_scope, rewrite);
    }
}
