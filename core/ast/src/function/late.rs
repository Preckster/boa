//! Functions that are checked when their script is parsed, and parsed when they are first called.
//!
//! This file belongs to the topic `late-parse` of the Preckster fork of Boa (see `PRECK.md`). It is not
//! part of Boa 0.22.0.

use crate::LinearPosition;
use bitflags::bitflags;
use boa_string::JsString;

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

/// The functions of a script with braces, sorted by where their body starts.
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
