//! Finalizers that bring dead nodes back to life: the second marking looks only at the nodes that
//! the first one found dead, and has to find all of these.
//!
//! This file belongs to the topic `gc-second-marking` of the Preckster fork of Boa (see
//! `PRECK.md`).

mod miri {
    use std::{
        cell::{Cell, RefCell},
        mem,
        rc::Rc,
    };

    use super::super::{Harness, run_test};
    use crate::{Finalize, Gc, GcRefCell, Trace, WeakGc, force_collect};

    type Outside<T> = Rc<RefCell<Vec<T>>>;

    /// Stores itself outside the heap when it is finalized, as long as `again` is set.
    #[derive(Trace)]
    struct Phoenix {
        child: Gc<u32>,
        me: GcRefCell<Option<WeakGc<Phoenix>>>,
        #[unsafe_ignore_trace]
        again: Rc<Cell<bool>>,
        #[unsafe_ignore_trace]
        outside: Outside<Gc<Phoenix>>,
    }

    impl Finalize for Phoenix {
        fn finalize(&self) {
            if self.again.get() {
                let me = self.me.borrow();
                let me = me.as_ref().expect("was set");
                self.outside
                    .borrow_mut()
                    .push(me.upgrade().expect("is not cleared yet"));
                // The collector takes one from the count of each handle in this value after this
                // call. The value lives on, so its handles go on counting.
                mem::forget(self.child.clone());
                mem::forget(me.clone());
            }
        }
    }

    #[test]
    fn a_node_that_its_finalizer_keeps_lives_with_all_it_holds() {
        run_test(|| {
            let again = Rc::new(Cell::new(true));
            let outside = Outside::default();
            let phoenix = Gc::new(Phoenix {
                child: Gc::new(7),
                me: GcRefCell::new(None),
                again: again.clone(),
                outside: outside.clone(),
            });
            *phoenix.me.borrow_mut() = Some(WeakGc::new(&phoenix));

            drop(phoenix);
            force_collect();

            let phoenix = outside.borrow_mut().pop().expect("was kept");
            assert_eq!(*phoenix.child, 7);
            // The weak handle is still there, and is empty: it was cleared before the marking.
            let me = phoenix.me.borrow().clone();
            assert!(me.expect("is set").upgrade().is_none());

            // It is an ordinary node again: it stays while it is held, and then goes.
            again.set(false);
            force_collect();
            assert_eq!(*phoenix.child, 7);
            drop(phoenix);
            force_collect();
            Harness::assert_empty_gc();
        });
    }

    /// Stores its weak handle outside the heap when it is finalized.
    #[derive(Trace)]
    struct Leaver {
        weak: WeakGc<u32>,
        #[unsafe_ignore_trace]
        outside: Outside<WeakGc<u32>>,
    }

    impl Finalize for Leaver {
        fn finalize(&self) {
            // Two of them, since the count of the handles found in the heap still has the one
            // in this value.
            let mut outside = self.outside.borrow_mut();
            outside.push(self.weak.clone());
            outside.push(self.weak.clone());
        }
    }

    #[test]
    fn a_weak_handle_that_a_finalizer_keeps_lives() {
        run_test(|| {
            let outside = Outside::default();
            let key = Gc::new(1);
            let leaver = Gc::new(Leaver {
                weak: WeakGc::new(&key),
                outside: outside.clone(),
            });

            drop((key, leaver));
            force_collect();

            assert_eq!(outside.borrow().len(), 2);
            assert!(outside.borrow().iter().all(|weak| weak.upgrade().is_none()));

            force_collect();
            assert!(outside.borrow().iter().all(|weak| weak.upgrade().is_none()));

            outside.borrow_mut().clear();
            force_collect();
            Harness::assert_empty_gc();
        });
    }
}
