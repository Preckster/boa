//! The job that cleans up a `FinalizationRegistry`.

use std::cell::RefCell;
use std::fmt::Debug;

use boa_gc::WeakGc;

use super::FinalizationRegistry;
use crate::{
    Context, JsObject, JsResult, JsValue,
    job::{BoxedFuture, Job},
    object::{JsFunction, VTableObject},
    realm::Realm,
};

/// The job that calls the callback of one `FinalizationRegistry` for its objects that were collected.
///
/// A registry enqueues it when it is made, and the job enqueues itself again each time it has run, so
/// there is always one for each registry. It holds the registry weakly.
///
/// An executor that runs futures awaits [`call`][Self::call]. One that belongs to an event loop of the
/// host keeps the job, asks it [`is_ready`][Self::is_ready] after script has run, and then
/// [`run`][Self::run]s it in a task of its own.
pub struct FinalizationRegistryCleanupJob {
    registry: WeakGc<VTableObject<FinalizationRegistry>>,
    /// Gets a message when an object of the registry is collected; closed when the registry is.
    signal: async_channel::Receiver<()>,
}

impl Debug for FinalizationRegistryCleanupJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FinalizationRegistryCleanupJob")
            .field("ready", &self.is_ready())
            .field("dead", &self.is_dead())
            .finish_non_exhaustive()
    }
}

impl FinalizationRegistryCleanupJob {
    pub(super) fn new(
        registry: WeakGc<VTableObject<FinalizationRegistry>>,
        signal: async_channel::Receiver<()>,
    ) -> Self {
        Self { registry, signal }
    }

    fn registry(&self) -> Option<JsObject<FinalizationRegistry>> {
        self.registry.upgrade().map(JsObject::from_inner)
    }

    /// Whether an object of the registry was collected since the job was enqueued.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.signal.is_empty()
    }

    /// Whether the registry itself was collected: the job will never have anything to do, and can be
    /// dropped.
    #[must_use]
    pub fn is_dead(&self) -> bool {
        self.signal.is_closed()
    }

    /// The `[[Realm]]` of the registry, or `None` if the registry was collected.
    #[must_use]
    pub fn realm(&self) -> Option<Realm> {
        self.registry()
            .map(|registry| registry.borrow().data().realm.clone())
    }

    /// The function that the registry was made with, or `None` if the registry was collected.
    #[must_use]
    pub fn callback(&self) -> Option<JsFunction> {
        self.registry()
            .map(|registry| registry.borrow().data().callback.callback().clone())
    }

    /// Calls the callback for each object that was collected, and enqueues the job again.
    ///
    /// # Errors
    ///
    /// What the callback throws. The objects after the one that it threw for are left for the next run,
    /// for which the job is ready at once.
    pub fn run(self, context: &mut Context) -> JsResult<()> {
        let Some(registry) = self.registry() else {
            return Ok(());
        };
        // Taken before the callbacks run: what is collected while they do is for the next run.
        let _ = self.signal.try_recv();
        let result = FinalizationRegistry::cleanup(&registry, context);
        if result.is_err() {
            // An error means that the channel is full: the job is ready already.
            let _ = registry.borrow().data().cleanup_notifier.try_send(());
        }
        context.enqueue_job(Job::FinalizationRegistryCleanupJob(self));
        result
    }

    /// Waits until the job is ready, and [`run`][Self::run]s it. Ends without a call if the registry is
    /// collected first.
    #[must_use]
    pub fn call<'a>(self, context: &'a RefCell<&mut Context>) -> BoxedFuture<'a> {
        Box::pin(async move {
            if self.signal.recv().await.is_ok() {
                self.run(&mut context.borrow_mut())?;
            }
            Ok(JsValue::undefined())
        })
    }
}
