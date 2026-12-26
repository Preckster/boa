//! The check of the built-ins against recursion that would overflow the stack.

use crate::{JsNativeError, JsResult};

/// Runs `f`, which is one level of a recursion on the depth of a script's data or calls, and throws a
/// `RangeError` instead if that is too deep for [`boa_ast::stack`].
pub(crate) fn guard<T>(f: impl FnOnce() -> JsResult<T>) -> JsResult<T> {
    or_range_error(boa_ast::stack::guard_within(
        boa_ast::stack::MAX_BUILTIN_RECURSION,
        f,
    ))
}

/// [`guard`] for one module of a chain of imports. Such a chain is as long as the program is large
/// and always ends, so it has the higher limit, and does not count against the built-ins.
pub(crate) fn guard_module<T>(f: impl FnOnce() -> JsResult<T>) -> JsResult<T> {
    or_range_error(boa_ast::stack::guard_module(f))
}

fn or_range_error<T>(result: Option<JsResult<T>>) -> JsResult<T> {
    result.unwrap_or_else(|| {
        Err(JsNativeError::range()
            .with_message("Maximum call stack size exceeded")
            .into())
    })
}
