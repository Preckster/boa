//! A counted handle from a reference to the value inside a [`Gc`] allocation.
//!
//! This file belongs to the topic `gc-from-ref` of the Preckster fork of Boa (see `PRECK.md`).
//! It is not part of Boa 0.22.0.
//!
//! This file has content on 64-bit targets only. On a 32-bit target the header of a `GcBox` is
//! 8 bytes and the table pointer 4, so the value is 12 bytes into the allocation for alignments 1
//! to 4 and 16 bytes into it for 8 and 16: there is no single offset to find the allocation from a
//! parent type, which the function promises. Rather than offer a weaker function there, the
//! module is empty on 32-bit targets, and `boa_gc` compiles there as it did before.

#![cfg(target_pointer_width = "64")]

use std::ptr::NonNull;

use crate::{
    Gc, Trace, finalizer_safe,
    internals::{GcBox, GcHeader, VTable},
};

/// The largest alignment of a value for which [`Gc::from_ref`] is offered.
const MAX_ALIGN: usize = 16;

/// Rounds `n` up to a multiple of `align`, which must be a power of two.
const fn round_up(n: usize, align: usize) -> usize {
    (n + align - 1) & !(align - 1)
}

/// The offset of the value inside a `GcBox`, which is `#[repr(C)]` with the fields
/// `header: GcHeader`, `vtable: &'static VTable`, `value: T`: the end of the table pointer,
/// rounded up to the alignment of the value.
const fn value_offset(value_align: usize) -> usize {
    let vtable_offset = round_up(size_of::<GcHeader>(), align_of::<&'static VTable>());
    round_up(vtable_offset + size_of::<&'static VTable>(), value_align)
}

/// The offset of the value inside its allocation, for every value of alignment 1 up to
/// [`MAX_ALIGN`]. It is the same for all of them, which is why a value that is reached as its
/// parent type (with a smaller alignment than the whole) can still be found again.
const VALUE_OFFSET: usize = value_offset(MAX_ALIGN);

// If Boa changes the header so that the offset depends on the alignment of the value, the
// function below is wrong. Refuse to compile rather than compute the wrong address.
const _: () = {
    let mut align = 1;
    while align <= MAX_ALIGN {
        assert!(
            value_offset(align) == VALUE_OFFSET,
            "the offset of the value in a GcBox depends on its alignment: Gc::from_ref cannot be used"
        );
        align *= 2;
    }
};

impl<T: Trace + 'static> Gc<T> {
    /// Makes a counted handle to the allocation that `value` is in, as [`Clone`] does for a
    /// `Gc`: the count of owners of the allocation goes up by one, and the new `Gc` is a root
    /// like any other until it is traced from an object in the heap.
    ///
    /// This is for code that holds a `&T` that it got by dereferencing a `Gc<T>`, and needs a
    /// handle again.
    ///
    /// `T` may be the parent type of the type that was allocated, reached through
    /// [`Gc::cast_unchecked`]: a `#[repr(C)]` struct whose first field is a `T`, or a chain of
    /// such structs. The new handle then behaves as the one that `cast_unchecked` gives, since
    /// tracing, finalizing and dropping use the table of the allocated type.
    ///
    /// # Availability
    ///
    /// 64-bit targets only (`target_pointer_width = "64"`). On a 32-bit target the offset of the
    /// value in the allocation depends on its alignment, so this function does not exist there.
    ///
    /// # Compile-time check
    ///
    /// Instantiating this function with a `T` whose alignment is above 16 is a compile error.
    ///
    /// # Safety
    ///
    /// The caller must ensure that:
    ///
    /// - `value` is the value of a live `GcBox`, that is, it was reached by dereferencing a
    ///   `Gc<U>` (or a `Gc<U>` cast with [`Gc::cast_unchecked`]), or is a field at offset 0 of
    ///   such a value. A reference to a copy, to a local, to a `Box` or to a field that is not at
    ///   offset 0 is not.
    /// - the alignment of the type that was allocated is also at most 16. The check above can
    ///   only see `T`, and if the allocated type is more aligned than that, the value is not
    ///   where this function looks for the header.
    /// - the allocation is alive for the whole call. That is the case while the `Gc` that the
    ///   reference came from is alive, and while any other owner is.
    ///
    /// The function writes to the header of the allocation, outside the `T` that the reference
    /// covers, through a pointer made from the reference's address (exposed provenance). This
    /// relies on the layout of `GcBox` (checked by a test and by a compile-time assertion in this
    /// file). It is not valid under the strict aliasing models of Miri (Stacked Borrows, Tree
    /// Borrows), which only allow a reference to reach what it covers; it is no different from the
    /// cast that [`Gc::cast_unchecked`] and `Gc::from_raw` already ask the caller to trust.
    #[must_use]
    pub unsafe fn from_ref(value: &T) -> Self {
        const {
            // The integration test `from_ref_alignment` looks for this text in the compiler's output.
            assert!(
                align_of::<T>() <= MAX_ALIGN,
                "Gc::from_ref: the alignment of T is above 16, so the position of the value in its allocation is not fixed"
            );
        }
        debug_assert!(finalizer_safe());

        // The pointer to the allocation is made from the address of `value`, not by moving the
        // pointer that the reference is. A `&T` is `noalias` and read-only for the compiler, and a
        // write to the header through a pointer derived from it, outside the `T`, is optimised
        // against: the new count was not seen by the caller (found by the test `alignment_*`, in
        // the optimised test profile). A pointer made from an exposed address is not derived from
        // the reference as far as the compiler is concerned.
        let address = std::ptr::from_ref(value).expose_provenance();

        // SAFETY: `value` is the value of a live `GcBox`, so the allocation starts `VALUE_OFFSET`
        // bytes before it, which is not null and is where the `GcBox` is aligned (the caller's
        // promise above).
        let inner_ptr = unsafe {
            NonNull::new_unchecked(std::ptr::with_exposed_provenance_mut::<GcBox<T>>(
                address - VALUE_OFFSET,
            ))
        };

        // SAFETY: the allocation is alive. This is the increment that `Clone` does.
        unsafe {
            inner_ptr.as_ref().inc_ref_count();
            Self::from_raw(inner_ptr)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, ptr::NonNull};

    use crate::{Finalize, Gc, GcBox, Trace, force_collect};

    use super::{VALUE_OFFSET, round_up, value_offset};

    thread_local! {
        static DROPPED: Cell<usize> = const { Cell::new(0) };
    }

    fn dropped() -> usize {
        DROPPED.with(Cell::get)
    }

    /// Runs `test` on a thread of its own, so that it has a collector of its own.
    #[track_caller]
    fn run_test(test: impl FnOnce() + Send + 'static) {
        std::thread::spawn(test).join().unwrap();
    }

    #[derive(Trace, Finalize)]
    struct Align1(u8);

    #[derive(Trace, Finalize)]
    struct Align8(u64);

    #[derive(Trace, Finalize)]
    #[repr(align(16))]
    struct Align16(u8);

    /// Gives the count of owners of the allocation of `gc`.
    fn ref_count<T: Trace>(gc: &Gc<T>) -> u32 {
        // SAFETY: the allocation is alive as long as `gc` is.
        unsafe { gc.inner_ptr.as_ref() }.header.ref_count()
    }

    /// What every alignment has to satisfy: the offset is 16, the handle is the same allocation,
    /// it is counted, and it keeps the value alive through a collection.
    fn check_alignment<T: Trace + 'static>(value: T) {
        assert!(align_of::<T>() <= 16);

        let gc = Gc::new(value);
        assert_eq!(ref_count(&gc), 1);

        // The value is where the offset says it is.
        let raw: NonNull<GcBox<T>> = gc.inner_ptr;
        let value_address = std::ptr::from_ref::<T>(&*gc) as usize;
        assert_eq!(value_address - raw.as_ptr() as usize, VALUE_OFFSET);
        assert_eq!(value_address - raw.as_ptr() as usize, 16);

        // SAFETY: the reference comes from dereferencing `gc`.
        let again = unsafe { Gc::from_ref(&*gc) };
        assert!(Gc::ptr_eq(&gc, &again));
        assert_eq!(ref_count(&gc), 2);

        let third = again.clone();
        assert_eq!(ref_count(&gc), 3);
        drop(third);
        assert_eq!(ref_count(&gc), 2);

        // The new handle alone keeps the allocation through a collection.
        drop(gc);
        assert_eq!(ref_count(&again), 1);
        force_collect();
        assert_eq!(std::ptr::from_ref::<T>(&*again) as usize, value_address);

        drop(again);
        force_collect();
        crate::BOA_GC.with(|current| {
            let gc = current.borrow();
            let is_empty = gc.strongs.is_empty();
            assert!(is_empty);
            assert_eq!(gc.runtime.bytes_allocated, 0);
        });
    }

    #[test]
    fn offset_is_the_same_for_every_alignment_up_to_16() {
        for align in [1, 2, 4, 8, 16] {
            assert_eq!(value_offset(align), 16);
        }
        // Above 16 it is not, which is why `from_ref` refuses such a `T`.
        assert_eq!(value_offset(32), 32);
        assert_eq!(round_up(17, 16), 32);
    }

    #[test]
    fn alignment_1() {
        run_test(|| check_alignment(Align1(7)));
    }

    #[test]
    fn alignment_8() {
        run_test(|| check_alignment(Align8(7)));
    }

    #[test]
    fn alignment_16() {
        run_test(|| check_alignment(Align16(7)));
    }

    #[derive(Trace, Finalize)]
    #[repr(C)]
    struct Parent {
        id: u64,
    }

    /// Counts its own drop, to show that an allocation has been freed.
    struct Canary;

    impl Finalize for Canary {}

    // SAFETY: it holds no `Gc`.
    unsafe impl Trace for Canary {
        crate::empty_trace!();
    }

    impl Drop for Canary {
        fn drop(&mut self) {
            DROPPED.with(|dropped| dropped.set(dropped.get() + 1));
        }
    }

    #[derive(Trace, Finalize)]
    #[repr(C)]
    struct Child {
        parent: Parent,
        name: Align16,
        extra: u32,
        canary: Canary,
    }

    /// The child is `#[repr(C)]` with the parent first, and is more aligned (16) than the parent
    /// (8): the parent's reference leads back to the allocation of the child.
    #[test]
    fn handle_through_the_parent_keeps_the_child_alive() {
        run_test(|| {
            assert_eq!(align_of::<Parent>(), 8);
            assert_eq!(align_of::<Child>(), 16);

            let child = Gc::new(Child {
                parent: Parent { id: 42 },
                name: Align16(1),
                extra: 3,
                canary: Canary,
            });
            let child_address = std::ptr::from_ref::<Child>(&*child) as usize;

            // SAFETY: `Parent` is the first field of the `#[repr(C)]` struct `Child`.
            let parent: Gc<Parent> = unsafe { Gc::cast_unchecked::<Parent>(child) };
            assert_eq!(
                std::ptr::from_ref::<Parent>(&*parent) as usize,
                child_address
            );
            assert_eq!(ref_count(&parent), 1);

            // SAFETY: the reference comes from dereferencing `parent`.
            let from_parent: Gc<Parent> = unsafe { Gc::from_ref(&*parent) };
            assert!(Gc::ptr_eq(&parent, &from_parent));
            assert_eq!(ref_count(&parent), 2);
            assert_eq!(from_parent.id, 42);

            // The original handles are gone; the handle from the reference is all that is left.
            drop(parent);
            assert_eq!(ref_count(&from_parent), 1);
            force_collect();
            force_collect();
            assert_eq!(dropped(), 0, "the child was freed while a handle was held");
            assert_eq!(from_parent.id, 42);

            // Back to the child, through the same allocation.
            // SAFETY: the allocation holds a `Child`, and `Parent` is its first field.
            let again: Gc<Child> = unsafe { Gc::cast_unchecked::<Child>(from_parent) };
            assert_eq!(again.extra, 3);
            assert_eq!(std::ptr::from_ref::<Child>(&*again) as usize, child_address);

            drop(again);
            force_collect();
            assert_eq!(
                dropped(),
                1,
                "the child was not freed after the last handle"
            );
        });
    }

    /// A handle made from a reference is counted as a root, as a clone is: with the original
    /// handle and a heap object that traces another one gone, it alone keeps the target alive.
    #[derive(Trace, Finalize)]
    struct Holder {
        held: Option<Gc<Child>>,
    }

    #[test]
    fn handle_from_ref_is_a_root_like_clone() {
        run_test(|| {
            let child = Gc::new(Child {
                parent: Parent { id: 1 },
                name: Align16(1),
                extra: 1,
                canary: Canary,
            });
            let holder = Gc::new(Holder {
                held: Some(child.clone()),
            });

            // SAFETY: the reference comes from dereferencing `child`.
            let rooted = unsafe { Gc::from_ref(&*child) };
            drop(child);
            drop(holder);
            force_collect();
            assert_eq!(dropped(), 0);

            drop(rooted);
            force_collect();
            assert_eq!(dropped(), 1);
        });
    }
}
