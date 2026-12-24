use std::cell::UnsafeCell;

use boa_gc::{Finalize, Trace, custom_trace};

use crate::JsValue;

/// The values of the variables of an environment: `None` for one that is not initialized.
///
/// Reading and writing captured variables is among the most frequent things that a script does. So this has no
/// borrow flag, and no reference to a value ever leaves it: a value is copied out or written over.
#[derive(Debug, Default, Finalize)]
pub(crate) struct BindingList {
    values: UnsafeCell<Vec<Option<JsValue>>>,
}

// SAFETY: All values are marked. The collector runs when something is allocated on its heap, which no method of
// `BindingList` does while it holds a reference to the list, so the list does not change while this reads it.
unsafe impl Trace for BindingList {
    custom_trace!(this, mark, {
        // SAFETY: See above.
        for value in unsafe { &*this.values.get() } {
            mark(value);
        }
    });
}

impl BindingList {
    /// Creates a list of variables that are not initialized, in the memory of an old one. That may be new.
    #[inline]
    pub(crate) fn new(mut memory: Vec<Option<JsValue>>, count: u32) -> Self {
        debug_assert!(memory.is_empty());
        memory.clear();
        // Not `resize`, which clones a value that it cannot know to be `None`.
        memory.extend((0..count).map(|_| None));
        Self {
            values: UnsafeCell::new(memory),
        }
    }

    /// Drops the values and takes the memory of the list, for [`BindingList::new`].
    #[inline]
    pub(crate) fn take_memory(&mut self) -> Vec<Option<JsValue>> {
        let mut values = std::mem::take(self.values.get_mut());
        values.clear();
        values
    }

    /// How many variables there are.
    #[inline]
    pub(crate) fn len(&self) -> usize {
        // SAFETY: The reference ends here, and no other thread has one: `BindingList` is not `Sync`.
        unsafe { &*self.values.get() }.len()
    }

    /// Copies the value of a variable. `None` if it is not initialized or not there.
    #[inline]
    pub(crate) fn get(&self, index: u32) -> Option<JsValue> {
        // SAFETY: Cloning a value counts a reference and calls nothing that could reach this list. The reference
        // to the list ends here.
        unsafe { &*self.values.get() }.get(index as usize)?.clone()
    }

    /// Whether a variable is there and initialized.
    #[inline]
    pub(crate) fn is_initialized(&self, index: u32) -> bool {
        // SAFETY: The reference ends here.
        let values = unsafe { &*self.values.get() };
        matches!(values.get(index as usize), Some(Some(_)))
    }

    /// Writes a variable, or gives the value back if there is none at this index.
    #[inline]
    pub(crate) fn set(&self, index: u32, value: JsValue) -> Result<(), JsValue> {
        // SAFETY: No other reference exists, because none ever leaves a method of this type.
        let values = unsafe { &mut *self.values.get() };
        let Some(slot) = values.get_mut(index as usize) else {
            return Err(value);
        };
        // The old value is dropped when the reference to the list is not used any more.
        let old = slot.replace(value);
        drop(old);
        Ok(())
    }

    /// Makes a variable one that is not initialized.
    pub(crate) fn clear(&self, index: u32) {
        // SAFETY: As in `set`.
        let values = unsafe { &mut *self.values.get() };
        let old = values.get_mut(index as usize).and_then(Option::take);
        drop(old);
    }

    /// Adds variables that are not initialized until there are `count`.
    pub(crate) fn grow(&self, count: usize) {
        // SAFETY: As in `set`. Adding `None` calls nothing that could reach this list.
        let values = unsafe { &mut *self.values.get() };
        while values.len() < count {
            values.push(None);
        }
    }
}
