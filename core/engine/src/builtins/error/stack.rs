//! What a host needs of the `stack` of an error: to read it, to give the copy of an error the
//! stack of the original, and to give a stack to an object of its own that is an error
//! ([`HostHooks::error_stack`][crate::context::HostHooks::error_stack]). Nothing here runs script.

use std::fmt::Write;

use boa_gc::{Finalize, Trace};

use super::Error;
use crate::{Context, JsString, js_string, vm::shadow_stack::Backtrace};

/// The calls that led to an error, or the text that a copy of an error was given for them.
///
/// The text of the calls is made when it is asked for, not when they are recorded.
#[derive(Debug, Clone, Trace, Finalize)]
// SAFETY: neither a backtrace nor a string holds anything that the collector owns.
#[boa_gc(unsafe_empty_trace)]
pub struct StackTrace(Repr);

#[derive(Debug, Clone)]
enum Repr {
    Calls(Backtrace),
    Text(JsString),
}

impl StackTrace {
    /// The calls of now, for an object of the host that is an error and is being made. The
    /// function of the host that makes it is left out, as a constructor of an error leaves
    /// itself out.
    #[must_use]
    pub fn capture(context: &Context) -> Self {
        let limit = context.runtime_limits().backtrace_limit();
        Self(Repr::Calls(context.vm.backtrace_of_host_object(limit)))
    }

    /// A stack that is only a text. The text is not looked into.
    #[must_use]
    pub const fn from_text(text: JsString) -> Self {
        Self(Repr::Text(text))
    }

    /// The string that `stack` gives.
    #[must_use]
    pub fn to_js_string(&self) -> JsString {
        match &self.0 {
            Repr::Calls(backtrace) => format(backtrace),
            Repr::Text(text) => text.clone(),
        }
    }
}

fn format(backtrace: &Backtrace) -> JsString {
    let stack = backtrace
        .iter()
        .rev()
        .fold(String::new(), |mut output, entry| {
            let _ = writeln!(&mut output, "    at {}", entry.display(true));
            output
        });
    js_string!(stack)
}

impl Error {
    /// The string that `stack` gives for this error; `None` if it gives `undefined`.
    #[must_use]
    pub fn stack_string(&self) -> Option<JsString> {
        match &self.copied_stack.0 {
            Some(copied) => copied.clone(),
            None => self.stack.0.backtrace().map(format),
        }
    }

    /// Makes `stack` give `stack`, or `undefined` for `None`, in the place of the calls that
    /// were recorded for this error: the `[[Stack]]` of the error that it is a copy of.
    ///
    /// Only `stack` changes. Where the engine says that the error was thrown stays.
    pub fn set_copied_stack(&mut self, stack: Option<JsString>) {
        self.copied_stack.0 = Some(stack);
    }
}
