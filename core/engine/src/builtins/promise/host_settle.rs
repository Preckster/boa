//! Settling a promise from the host, whoever made it.
//!
//! The specification settles a promise only through the resolving functions that were made with it, and
//! those are known to nobody but the code that made the promise. So the promise keeps what its first
//! resolving functions share. The functions that `NewPromiseResolveThenableJob` makes later for the same
//! promise are not the first: they exist because the promise is resolved already.

use std::{cell::Cell, fmt};

use boa_gc::{Finalize, Gc, Trace};

use super::{Promise, ResolvingFunctions};
use crate::{
    Context, JsExpect, JsResult, JsValue,
    object::{JsObject, builtins::JsPromise},
};

/// The `[[Promise]]` and `[[AlreadyResolved]]` that a pair of resolving functions shares: the promise until
/// one of the two is called, nothing afterwards.
#[derive(Clone, Trace, Finalize)]
pub(super) struct Unresolved(Gc<Cell<Option<JsObject<Promise>>>>);

impl Unresolved {
    pub(super) fn new(promise: &JsObject<Promise>) -> Self {
        Self(Gc::new(Cell::new(Some(promise.clone()))))
    }

    /// The promise, for the first that asks.
    pub(super) fn take(&self) -> Option<JsObject<Promise>> {
        self.0.take()
    }
}

// Without the promise, which holds this.
impl fmt::Debug for Unresolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Unresolved").finish_non_exhaustive()
    }
}

impl JsPromise {
    /// Functions that do what the first resolving functions of this promise do, and share with them whether
    /// the promise is resolved.
    fn first_resolving_functions(&self, context: &mut Context) -> JsResult<ResolvingFunctions> {
        let unresolved = self.borrow().data().first_unresolved.clone();
        let unresolved = unresolved.js_expect("a promise is made with its resolving functions")?;
        Ok(Promise::resolving_functions_of(unresolved, context))
    }

    /// Resolves this promise with `resolution`, whoever made it, as the `resolve` function that was made with
    /// it does: a promise or a thenable is followed, and a promise that is resolved already (also with one
    /// that is still pending) stays as it is. What the maker of the promise calls afterwards does nothing.
    ///
    /// # Errors
    ///
    /// If the script is ended by the host or by a limit of the engine.
    pub fn resolve_from_host(
        &self,
        resolution: impl Into<JsValue>,
        context: &mut Context,
    ) -> JsResult<()> {
        let functions = self.first_resolving_functions(context)?;
        functions
            .resolve
            .call(&JsValue::undefined(), &[resolution.into()], context)?;
        Ok(())
    }

    /// Rejects this promise with `reason`, whoever made it, as the `reject` function that was made with it
    /// does. See [`JsPromise::resolve_from_host`].
    ///
    /// # Errors
    ///
    /// If the script is ended by the host or by a limit of the engine.
    pub fn reject_from_host(
        &self,
        reason: impl Into<JsValue>,
        context: &mut Context,
    ) -> JsResult<()> {
        let functions = self.first_resolving_functions(context)?;
        functions
            .reject
            .call(&JsValue::undefined(), &[reason.into()], context)?;
        Ok(())
    }
}
