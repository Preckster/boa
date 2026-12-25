//! Whose code threw an exception ([`JsError::thrown_by`]).

use std::{path::Path, rc::Rc};

use super::JsError;
use crate::vm::ActiveRunnable;

/// The script or module that the code belongs to that threw an exception, or that made its error object.
///
/// It is the one of [`CallFrame::script_or_module`](crate::vm::CallFrame::script_or_module), so the code of `eval`
/// and `new Function` belongs to the script that made it, although a backtrace shows no file for such code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThrownBy {
    /// The code belongs to no script or module: it was made from a string while none was running, and the host
    /// had named none.
    Nobody,
    /// The code belongs to a script or module with this path, if it has one.
    Script(Option<Rc<Path>>),
}

impl ThrownBy {
    pub(crate) fn new(owner: Option<&ActiveRunnable>) -> Self {
        owner.map_or(Self::Nobody, |owner| Self::Script(owner.shared_path()))
    }
}

impl JsError {
    /// Whose code threw this. For an error object it is the code that made it, also when other code has thrown it
    /// again. A function of the host counts as the code that called it.
    ///
    /// `None` if no code of a script was running, or if this has not been thrown in the engine.
    #[must_use]
    pub fn thrown_by(&self) -> Option<&ThrownBy> {
        self.backtrace.as_ref()?.thrown_by()
    }
}
