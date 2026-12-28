use std::{
    any::TypeId,
    borrow::{Cow, ToOwned},
    cell::{Cell, OnceCell},
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, LinkedList, VecDeque},
    hash::{BuildHasher, Hash},
    marker::PhantomData,
    num::{
        NonZeroI8, NonZeroI16, NonZeroI32, NonZeroI64, NonZeroI128, NonZeroIsize, NonZeroU8,
        NonZeroU16, NonZeroU32, NonZeroU64, NonZeroU128, NonZeroUsize,
    },
    path::{Path, PathBuf},
    sync::atomic,
    time::{Instant, SystemTime},
};

use crate::{GcErasedPointer, internals::GcHeader};

/// What a [`Tracer`] does with the handles that it is given.
enum Mode {
    /// Marks their targets, and all that those hold: a collection.
    Mark,
    /// Queues them. [`Tracer::settling`] then counts them in their targets, if those are old: the first
    /// slices of a full collection.
    Count,
    /// Queues them too. [`Tracer::settling`] sets the bit "reached" on their targets, if those are old,
    /// and leaves only those that did not have it in the queue: the next slices.
    Reach,
    /// Takes them out of their targets' counts of handles found in the heap, and counts those
    /// that were not in there.
    #[cfg(debug_assertions)]
    Compare(usize),
}

/// A queue used to trace [`crate::Gc<T>`] non-recursively.
#[doc(hidden)]
#[allow(missing_debug_implementations)]
pub struct Tracer {
    queue: VecDeque<GcErasedPointer>,
    mode: Mode,
}

impl Tracer {
    fn with_mode(mode: Mode) -> Self {
        Self {
            queue: VecDeque::new(),
            mode,
        }
    }

    pub(crate) fn new() -> Self {
        Self::with_mode(Mode::Mark)
    }

    /// The tracer of the slices that count. Its queue is empty after [`Tracer::settling`].
    pub(crate) fn counting() -> Self {
        Self::with_mode(Mode::Count)
    }

    /// The tracer of the slices that mark. Its queue holds old nodes only.
    pub(crate) fn reaching() -> Self {
        Self::with_mode(Mode::Reach)
    }

    /// A tracer that marks and queues nothing. It takes each handle that it is given out of the
    /// target's count of handles found in the heap.
    #[cfg(debug_assertions)]
    pub(crate) fn comparing() -> Self {
        Self::with_mode(Mode::Compare(0))
    }

    /// How many handles a [`Tracer::comparing`] was given beyond those in the counts.
    #[cfg(debug_assertions)]
    pub(crate) fn not_counted(&self) -> usize {
        match self.mode {
            Mode::Compare(not_counted) => not_counted,
            _ => 0,
        }
    }

    /// Deals with a handle to the node of `header`. Returns whether the node has to be traced.
    ///
    /// A slice looks at the target while its holder is alive, and not when it comes out of the queue: a
    /// new node may be freed until then.
    fn found(&mut self, header: &GcHeader) -> bool {
        match &mut self.mode {
            Mode::Mark => true,
            Mode::Count => {
                header.inc_old_non_root_count();
                false
            }
            Mode::Reach => header.reach(),
            #[cfg(debug_assertions)]
            Mode::Compare(not_counted) => {
                *not_counted += usize::from(!header.take_from_non_root_count());
                false
            }
        }
    }

    /// Deals with a handle to an ephemeron.
    pub(crate) fn found_ephemeron(&mut self, header: &GcHeader) {
        if matches!(self.mode, Mode::Mark) {
            header.mark();
        } else {
            self.found(header);
        }
    }

    /// Whether the node of `header` is marked, or reached if this is the tracer of a slice.
    pub(crate) fn has_seen(&self, header: &GcHeader) -> bool {
        if matches!(self.mode, Mode::Reach) {
            header.is_reached()
        } else {
            header.is_marked()
        }
    }

    pub(crate) fn enqueue(&mut self, node: GcErasedPointer) {
        #[cfg(debug_assertions)]
        if matches!(self.mode, Mode::Compare(_)) {
            // SAFETY: the target of a handle is valid while the collector traces.
            self.found(unsafe { &node.as_ref().header });
            return;
        }

        // Nothing about slices is asked here: this runs for every handle in every collection.
        self.queue.push_back(node);
    }

    /// Runs `trace` with the tracer of a slice, and deals with the handles that it was given before
    /// anything can free their targets.
    pub(crate) fn settling<R>(&mut self, trace: impl FnOnce(&mut Self) -> R) -> R {
        let from = self.queue.len();
        let result = trace(self);
        let mut kept = from;
        for i in from..self.queue.len() {
            let node = self.queue[i];
            // SAFETY: the handle was found in a live node just now, so its target is valid.
            if self.found(unsafe { &node.as_ref().header }) {
                self.queue[kept] = node;
                kept += 1;
            }
        }
        self.queue.truncate(kept);
        result
    }

    /// Traces through all the queued nodes until the queue is empty.
    ///
    /// # Safety
    ///
    /// All the pointers inside of the queue must point to valid memory.
    pub(crate) unsafe fn trace_until_empty(&mut self) {
        while let Some(node) = self.queue.pop_front() {
            let node_ref = unsafe { node.as_ref() };
            if node_ref.is_marked() {
                continue;
            }
            node_ref.header.mark();
            let trace_fn = node_ref.trace_fn();

            // SAFETY: The function pointer is appropriate for this node type because we extract it from it's VTable.
            // Additionally, the node pointer is valid per the caller's guarantee.
            unsafe { trace_fn(node, self) }
        }
    }

    /// Traces through the next queued node, for a [`Tracer::reaching`]. Returns `false` if there is
    /// none.
    ///
    /// # Safety
    ///
    /// As for [`Tracer::trace_until_empty`].
    pub(crate) unsafe fn trace_next(&mut self) -> bool {
        let Some(node) = self.queue.pop_front() else {
            return false;
        };
        // SAFETY: the caller guarantees that the node is valid.
        let trace_fn = unsafe { node.as_ref() }.trace_fn();
        // SAFETY: as above, and the function is of this node's type.
        self.settling(|tracer| unsafe { trace_fn(node, tracer) });
        true
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

/// Substitute for the [`Drop`] trait for garbage collected types.
pub trait Finalize {
    /// Cleanup logic for a type.
    ///
    /// It may keep a dead value: if after it a handle to the value is somewhere else than in what
    /// dies with it, the value and all that it holds stay, with their ephemerons. Their finalizers
    /// have run, and run again when they die the next time.
    ///
    /// It must not allocate in the heap (no `Gc::new`, `WeakGc::new` or `Ephemeron::new`), and
    /// must not drop a handle that this value does not own. A panic in it ends the process, as
    /// one in `Drop` or [`Trace`] does while a collection runs.
    fn finalize(&self) {}

    /// Whether [`Finalize::finalize`] does nothing. If no finalizer of the dead values does
    /// anything, the collector does not look for what one may have kept.
    ///
    /// Leave it out beside a `finalize` of your own. `#[derive(Finalize)]` and
    /// [`empty_finalize!`][crate::empty_finalize] write both.
    #[inline]
    fn finalize_is_empty(&self) -> bool {
        false
    }
}

thread_local!(static FINALIZED: Cell<bool> = const { Cell::new(false) });

/// Runs [`Finalize::finalize`] on this value alone, and notes for the collector that a finalizer
/// ran. A [`Trace::run_finalizer`] that is written by hand calls this.
#[inline]
pub fn finalize_one<T: Finalize + ?Sized>(value: &T) {
    if !value.finalize_is_empty() {
        FINALIZED.set(true);
        value.finalize();
    }
}

/// Whether [`finalize_one`] has run a finalizer since the last call of this.
pub(crate) fn take_finalized() -> bool {
    FINALIZED.replace(false)
}

/// Writes the methods of [`Finalize`] for a type that has nothing to do there.
#[macro_export]
macro_rules! empty_finalize {
    () => {
        #[inline]
        fn finalize(&self) {}
        #[inline]
        fn finalize_is_empty(&self) -> bool {
            true
        }
    };
}

/// The Trace trait, which needs to be implemented on garbage-collected objects.
///
/// # Safety
///
/// - An incorrect implementation of the trait can result in heap overflows, data corruption,
///   use-after-free, or Undefined Behaviour in general.
///
/// - Calling any of the functions marked as `unsafe` outside of the context of the garbage collector
///   can result in Undefined Behaviour.
pub unsafe trait Trace: Finalize {
    /// Marks all contained `Gc`s.
    ///
    /// # Safety
    ///
    /// See [`Trace`].
    unsafe fn trace(&self, tracer: &mut Tracer);

    /// Trace handles located in GC heap, and mark them as non root.
    ///
    /// # Safety
    ///
    /// See [`Trace`].
    unsafe fn trace_non_roots(&self);

    /// Runs [`Finalize::finalize`] on this object and all
    /// contained subobjects.
    ///
    /// By [`finalize_one`][crate::finalize_one]: the collector looks for values that a finalizer
    /// has kept only if one was run by that.
    fn run_finalizer(&self);
}

/// Utility macro to define an empty implementation of [`Trace`].
///
/// Use this for marking types as not containing any `Trace` types.
#[macro_export]
macro_rules! empty_trace {
    () => {
        #[inline]
        unsafe fn trace(&self, _tracer: &mut $crate::Tracer) {}
        #[inline]
        unsafe fn trace_non_roots(&self) {}
        #[inline]
        fn run_finalizer(&self) {
            $crate::finalize_one(self)
        }
    };
}

/// Utility macro to manually implement [`Trace`] on a type.
///
/// You define a `this` parameter name and pass in a body, which should call `mark` on every
/// traceable element inside the body. The mark implementation will automatically delegate to the
/// correct method on the argument.
///
/// # Safety
///
/// Misusing the `mark` function may result in Undefined Behaviour.
#[macro_export]
macro_rules! custom_trace {
    ($this:ident, $marker:ident, $body:expr) => {
        #[inline]
        unsafe fn trace(&self, tracer: &mut $crate::Tracer) {
            let mut $marker = |it: &dyn $crate::Trace| {
                // SAFETY: The implementor must ensure that `trace` is correctly implemented.
                unsafe {
                    $crate::Trace::trace(it, tracer);
                }
            };
            let $this = self;
            $body
        }
        #[inline]
        unsafe fn trace_non_roots(&self) {
            fn $marker<T: $crate::Trace + ?Sized>(it: &T) {
                // SAFETY: The implementor must ensure that `trace` is correctly implemented.
                unsafe {
                    $crate::Trace::trace_non_roots(it);
                }
            }
            let $this = self;
            $body
        }
        #[inline]
        fn run_finalizer(&self) {
            fn $marker<T: $crate::Trace + ?Sized>(it: &T) {
                $crate::Trace::run_finalizer(it);
            }
            $crate::finalize_one(self);
            let $this = self;
            $body
        }
    };
}

impl<T: ?Sized> Finalize for &'static T {
    crate::empty_finalize!();
}
// SAFETY: 'static references don't need to be traced, since they live indefinitely.
unsafe impl<T: ?Sized> Trace for &'static T {
    empty_trace!();
}

macro_rules! simple_empty_finalize_trace {
    ($($T:ty),*) => {
        $(
            impl Finalize for $T {
                crate::empty_finalize!();
            }

            // SAFETY:
            // Primitive types and string types don't have inner nodes that need to be marked.
            unsafe impl Trace for $T { empty_trace!(); }
        )*
    }
}

simple_empty_finalize_trace![
    (),
    bool,
    isize,
    usize,
    i8,
    u8,
    i16,
    u16,
    i32,
    u32,
    i64,
    u64,
    i128,
    u128,
    f32,
    f64,
    char,
    TypeId,
    String,
    str,
    Path,
    PathBuf,
    Instant,
    SystemTime,
    NonZeroIsize,
    NonZeroUsize,
    NonZeroI8,
    NonZeroU8,
    NonZeroI16,
    NonZeroU16,
    NonZeroI32,
    NonZeroU32,
    NonZeroI64,
    NonZeroU64,
    NonZeroI128,
    NonZeroU128
];

#[cfg(not(target_family = "wasm"))]
simple_empty_finalize_trace![
    std::fs::File,
    std::fs::FileType,
    std::net::TcpStream,
    std::net::UdpSocket
];

#[cfg(target_has_atomic = "8")]
simple_empty_finalize_trace![atomic::AtomicBool, atomic::AtomicI8, atomic::AtomicU8];

#[cfg(target_has_atomic = "16")]
simple_empty_finalize_trace![atomic::AtomicI16, atomic::AtomicU16];

#[cfg(target_has_atomic = "32")]
simple_empty_finalize_trace![atomic::AtomicI32, atomic::AtomicU32];

#[cfg(target_has_atomic = "64")]
simple_empty_finalize_trace![atomic::AtomicI64, atomic::AtomicU64];

#[cfg(target_has_atomic = "ptr")]
simple_empty_finalize_trace![atomic::AtomicIsize, atomic::AtomicUsize];

impl<T: Trace, const N: usize> Finalize for [T; N] {
    crate::empty_finalize!();
}
// SAFETY:
// All elements inside the array are correctly marked.
unsafe impl<T: Trace, const N: usize> Trace for [T; N] {
    custom_trace!(this, mark, {
        for v in this {
            mark(v);
        }
    });
}

macro_rules! fn_finalize_trace_one {
    ($ty:ty $(,$args:ident)*) => {
        impl<Ret $(,$args)*> Finalize for $ty {
            crate::empty_finalize!();
        }
        // SAFETY:
        // Function pointers don't have inner nodes that need to be marked.
        unsafe impl<Ret $(,$args)*> Trace for $ty { empty_trace!(); }
    }
}
macro_rules! fn_finalize_trace_group {
    () => {
        fn_finalize_trace_one!(extern "Rust" fn () -> Ret);
        fn_finalize_trace_one!(extern "C" fn () -> Ret);
        fn_finalize_trace_one!(unsafe extern "Rust" fn () -> Ret);
        fn_finalize_trace_one!(unsafe extern "C" fn () -> Ret);
    };
    ($($args:ident),*) => {
        fn_finalize_trace_one!(extern "Rust" fn ($($args),*) -> Ret, $($args),*);
        fn_finalize_trace_one!(extern "C" fn ($($args),*) -> Ret, $($args),*);
        fn_finalize_trace_one!(extern "C" fn ($($args),*, ...) -> Ret, $($args),*);
        fn_finalize_trace_one!(unsafe extern "Rust" fn ($($args),*) -> Ret, $($args),*);
        fn_finalize_trace_one!(unsafe extern "C" fn ($($args),*) -> Ret, $($args),*);
        fn_finalize_trace_one!(unsafe extern "C" fn ($($args),*, ...) -> Ret, $($args),*);
    }
}

macro_rules! tuple_finalize_trace {
    () => {}; // This case is handled above, by simple_finalize_empty_trace!().
    ($($args:ident),*) => {
        impl<$($args),*> Finalize for ($($args,)*) {
            crate::empty_finalize!();
        }
        // SAFETY:
        // All elements inside the tuple are correctly marked.
        unsafe impl<$($args: $crate::Trace),*> Trace for ($($args,)*) {
            custom_trace!(this, mark, {
                #[allow(non_snake_case, unused_unsafe, unused_mut)]
                let mut avoid_lints = |&($(ref $args,)*): &($($args,)*)| {
                    // SAFETY: The implementor must ensure a correct implementation.
                    unsafe { $(mark($args);)* }
                };
                avoid_lints(this)
            });
        }
    }
}

macro_rules! type_arg_tuple_based_finalize_trace_impls {
    ($(($($args:ident),*);)*) => {
        $(
            fn_finalize_trace_group!($($args),*);
            tuple_finalize_trace!($($args),*);
        )*
    }
}

type_arg_tuple_based_finalize_trace_impls![
    ();
    (A);
    (A, B);
    (A, B, C);
    (A, B, C, D);
    (A, B, C, D, E);
    (A, B, C, D, E, F);
    (A, B, C, D, E, F, G);
    (A, B, C, D, E, F, G, H);
    (A, B, C, D, E, F, G, H, I);
    (A, B, C, D, E, F, G, H, I, J);
    (A, B, C, D, E, F, G, H, I, J, K);
    (A, B, C, D, E, F, G, H, I, J, K, L);
];

impl<T: Trace + ?Sized> Finalize for Box<T> {
    crate::empty_finalize!();
}
// SAFETY: The inner value of the `Box` is correctly marked.
unsafe impl<T: Trace + ?Sized> Trace for Box<T> {
    #[inline]
    unsafe fn trace(&self, tracer: &mut Tracer) {
        // SAFETY: The implementor must ensure that `trace` is correctly implemented.
        unsafe {
            Trace::trace(&**self, tracer);
        }
    }
    #[inline]
    unsafe fn trace_non_roots(&self) {
        // SAFETY: The implementor must ensure that `trace_non_roots` is correctly implemented.
        unsafe {
            Trace::trace_non_roots(&**self);
        }
    }
    #[inline]
    fn run_finalizer(&self) {
        finalize_one(self);
        Trace::run_finalizer(&**self);
    }
}

impl<T: Trace> Finalize for Box<[T]> {
    crate::empty_finalize!();
}
// SAFETY: All the inner elements of the `Box` array are correctly marked.
unsafe impl<T: Trace> Trace for Box<[T]> {
    custom_trace!(this, mark, {
        for e in &**this {
            mark(e);
        }
    });
}

impl<T: Trace> Finalize for Vec<T> {
    crate::empty_finalize!();
}
// SAFETY: All the inner elements of the `Vec` are correctly marked.
unsafe impl<T: Trace> Trace for Vec<T> {
    custom_trace!(this, mark, {
        for e in this {
            mark(e);
        }
    });
}

#[cfg(feature = "thin-vec")]
impl<T: Trace> Finalize for thin_vec::ThinVec<T> {
    crate::empty_finalize!();
}

#[cfg(feature = "thin-vec")]
// SAFETY: All the inner elements of the `Vec` are correctly marked.
unsafe impl<T: Trace> Trace for thin_vec::ThinVec<T> {
    custom_trace!(this, mark, {
        for e in this {
            mark(e);
        }
    });
}

#[cfg(feature = "arrayvec")]
impl<T: Trace, const N: usize> Finalize for arrayvec::ArrayVec<T, N> {
    crate::empty_finalize!();
}

#[cfg(feature = "arrayvec")]
// SAFETY: All the inner elements of the `ArrayVec` are correctly marked.
unsafe impl<T: Trace, const N: usize> Trace for arrayvec::ArrayVec<T, N> {
    custom_trace!(this, mark, {
        for e in this {
            mark(e);
        }
    });
}

impl<T: Trace> Finalize for Option<T> {
    crate::empty_finalize!();
}
// SAFETY: The inner value of the `Option` is correctly marked.
unsafe impl<T: Trace> Trace for Option<T> {
    custom_trace!(this, mark, {
        if let Some(ref v) = *this {
            mark(v);
        }
    });
}

impl<T: Trace, E: Trace> Finalize for Result<T, E> {
    crate::empty_finalize!();
}
// SAFETY: Both inner values of the `Result` are correctly marked.
unsafe impl<T: Trace, E: Trace> Trace for Result<T, E> {
    custom_trace!(this, mark, {
        match *this {
            Ok(ref v) => mark(v),
            Err(ref v) => mark(v),
        }
    });
}

impl<T: Ord + Trace> Finalize for BinaryHeap<T> {
    crate::empty_finalize!();
}
// SAFETY: All the elements of the `BinaryHeap` are correctly marked.
unsafe impl<T: Ord + Trace> Trace for BinaryHeap<T> {
    custom_trace!(this, mark, {
        for v in this {
            mark(v);
        }
    });
}

impl<K: Trace, V: Trace> Finalize for BTreeMap<K, V> {
    crate::empty_finalize!();
}
// SAFETY: All the elements of the `BTreeMap` are correctly marked.
unsafe impl<K: Trace, V: Trace> Trace for BTreeMap<K, V> {
    custom_trace!(this, mark, {
        for (k, v) in this {
            mark(k);
            mark(v);
        }
    });
}

impl<T: Trace> Finalize for BTreeSet<T> {
    crate::empty_finalize!();
}
// SAFETY: All the elements of the `BTreeSet` are correctly marked.
unsafe impl<T: Trace> Trace for BTreeSet<T> {
    custom_trace!(this, mark, {
        for v in this {
            mark(v);
        }
    });
}

impl<K: Eq + Hash + Trace, V: Trace, S: BuildHasher> Finalize
    for hashbrown::hash_map::HashMap<K, V, S>
{
    crate::empty_finalize!();
}
// SAFETY: All the elements of the `HashMap` are correctly marked.
unsafe impl<K: Eq + Hash + Trace, V: Trace, S: BuildHasher> Trace
    for hashbrown::hash_map::HashMap<K, V, S>
{
    custom_trace!(this, mark, {
        for (k, v) in this {
            mark(k);
            mark(v);
        }
    });
}

impl<K: Eq + Hash + Trace, V: Trace, S: BuildHasher> Finalize for HashMap<K, V, S> {
    crate::empty_finalize!();
}
// SAFETY: All the elements of the `HashMap` are correctly marked.
unsafe impl<K: Eq + Hash + Trace, V: Trace, S: BuildHasher> Trace for HashMap<K, V, S> {
    custom_trace!(this, mark, {
        for (k, v) in this {
            mark(k);
            mark(v);
        }
    });
}

impl<T: Eq + Hash + Trace, S: BuildHasher> Finalize for HashSet<T, S> {
    crate::empty_finalize!();
}
// SAFETY: All the elements of the `HashSet` are correctly marked.
unsafe impl<T: Eq + Hash + Trace, S: BuildHasher> Trace for HashSet<T, S> {
    custom_trace!(this, mark, {
        for v in this {
            mark(v);
        }
    });
}

impl<T: Eq + Hash + Trace> Finalize for LinkedList<T> {
    crate::empty_finalize!();
}
// SAFETY: All the elements of the `LinkedList` are correctly marked.
unsafe impl<T: Eq + Hash + Trace> Trace for LinkedList<T> {
    custom_trace!(this, mark, {
        #[allow(clippy::explicit_iter_loop)]
        for v in this.iter() {
            mark(v);
        }
    });
}

impl<T> Finalize for PhantomData<T> {
    crate::empty_finalize!();
}
// SAFETY: A `PhantomData` doesn't have inner data that needs to be marked.
unsafe impl<T> Trace for PhantomData<T> {
    empty_trace!();
}

impl<T: Trace> Finalize for VecDeque<T> {
    crate::empty_finalize!();
}
// SAFETY: All the elements of the `VecDeque` are correctly marked.
unsafe impl<T: Trace> Trace for VecDeque<T> {
    custom_trace!(this, mark, {
        for v in this {
            mark(v);
        }
    });
}

impl<T: ToOwned + Trace + ?Sized> Finalize for Cow<'static, T> {
    crate::empty_finalize!();
}
// SAFETY: 'static references don't need to be traced, since they live indefinitely, and the owned
// variant is correctly marked.
unsafe impl<T: ToOwned + Trace + ?Sized> Trace for Cow<'static, T>
where
    T::Owned: Trace,
{
    custom_trace!(this, mark, {
        if let Cow::Owned(v) = this {
            mark(v);
        }
    });
}

impl<T: Trace> Finalize for Cell<T> {
    crate::empty_finalize!();
}
// SAFETY: A `Cell` is not `Sync`, and nothing that runs while the collector traces a value takes the
// `Cell`'s contents out or replaces them (a `Trace` impl must not, and no other code runs then), so
// the reference taken here is the only access to them. The contents are not taken out and put back
// as before (`T: Default`): that needed a `Default` of every type of a cell, and the browser has
// cells of `Copy` enums and handles that have none. See `std_types.rs` of the topic `gc-std-types`.
unsafe impl<T: Trace> Trace for Cell<T> {
    custom_trace!(this, mark, {
        // SAFETY: Please see the note above.
        mark(unsafe { &*this.as_ptr() });
    });
}

impl<T: Trace> Finalize for OnceCell<T> {
    crate::empty_finalize!();
}
// SAFETY: We only trace the inner cell if the cell has a value.
unsafe impl<T: Trace> Trace for OnceCell<T> {
    custom_trace!(this, mark, {
        if let Some(v) = this.get() {
            mark(v);
        }
    });
}

#[cfg(feature = "icu")]
mod icu {
    use icu_locale_core::{LanguageIdentifier, Locale};

    use crate::{Finalize, Trace};

    impl Finalize for LanguageIdentifier {
        crate::empty_finalize!();
    }

    // SAFETY: `LanguageIdentifier` doesn't have any traceable data.
    unsafe impl Trace for LanguageIdentifier {
        empty_trace!();
    }

    impl Finalize for Locale {
        crate::empty_finalize!();
    }

    // SAFETY: `LanguageIdentifier` doesn't have any traceable data.
    unsafe impl Trace for Locale {
        empty_trace!();
    }
}

#[cfg(feature = "boa_string")]
mod boa_string_trace {
    use crate::{Finalize, Trace};

    // SAFETY: `boa_string::JsString` doesn't have any traceable data.
    unsafe impl Trace for boa_string::JsString {
        empty_trace!();
    }

    impl Finalize for boa_string::JsString {
        crate::empty_finalize!();
    }
}
#[cfg(feature = "either")]
mod either_trace {
    use crate::{Finalize, Trace};

    impl<L: Trace, R: Trace> Finalize for either::Either<L, R> {
        crate::empty_finalize!();
    }

    unsafe impl<L: Trace, R: Trace> Trace for either::Either<L, R> {
        custom_trace!(this, mark, {
            match this {
                either::Either::Left(l) => mark(l),
                either::Either::Right(r) => mark(r),
            }
        });
    }
}
