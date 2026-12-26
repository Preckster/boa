//! The check of the built-ins against recursion that would overflow the stack.

use crate::{JsNativeError, JsResult};

/// Runs `f`, which is one level of a recursion on the depth of a script's data or calls, and throws a
/// `RangeError` instead if that is too deep for [`boa_ast::stack`].
pub(crate) fn guard<T>(f: impl FnOnce() -> JsResult<T>) -> JsResult<T> {
    guard_within(boa_ast::stack::MAX_BUILTIN_RECURSION, f)
}

/// [`guard`] for one module of a chain of imports. Such a chain is as long as the program is large
/// and always ends, so it has the higher limit.
pub(crate) fn guard_module<T>(f: impl FnOnce() -> JsResult<T>) -> JsResult<T> {
    guard_within(boa_ast::stack::MAX_RECURSION, f)
}

fn guard_within<T>(levels: usize, f: impl FnOnce() -> JsResult<T>) -> JsResult<T> {
    boa_ast::stack::guard_within(levels, f).unwrap_or_else(|| {
        Err(JsNativeError::range()
            .with_message("Maximum call stack size exceeded")
            .into())
    })
}
