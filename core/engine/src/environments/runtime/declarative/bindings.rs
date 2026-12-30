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

/// Tells the collector about the memory of a list whose capacity was `before`, if the list has got new memory.
/// Memory that is used again is not reported again. (Topic `gc-growth` of the Preckster fork: the values are
/// outside the collector's heap.)
#[inline]
fn report_new_memory(before: usize, capacity: usize) {
    if capacity != before {
        boa_gc::external_memory::allocated(capacity * size_of::<Option<JsValue>>());
    }
}

impl BindingList {
    /// Creates a list of variables that are not initialized, in the memory of an old one. That may be new.
    #[inline]
    pub(crate) fn new(mut memory: Vec<Option<JsValue>>, count: u32) -> Self {
        debug_assert_eq!(memory.len(), 0);
        let before = memory.capacity();
        memory.clear();
        // Not `resize`, which clones a value that it cannot know to be `None`.
        memory.extend((0..count).map(|_| None));
        report_new_memory(before, memory.capacity());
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

    #[inline]
    pub(crate) fn get_there(&self, index: u32) -> Option<JsValue> {
        // SAFETY: Only for the measurement. A module has an empty list.
        let values = unsafe { &*self.values.get() };
        if values.is_empty() {
            return None;
        }
        unsafe { values.get_unchecked(index as usize) }.clone()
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
        let before = values.capacity();
        while values.len() < count {
            values.push(None);
        }
        // The reference to the list is not used any more after this line.
        let capacity = values.capacity();
        report_new_memory(before, capacity);
    }
}

#[cfg(test)]
mod tests {
    use boa_gc::{Gc, control};

    use super::BindingList;
    use crate::JsValue;

    /// So many variables take 20 `MiB`, more than what the collector waits for at first.
    const MANY: u32 = ((20 << 20) / size_of::<Option<JsValue>>()) as u32;

    /// Whether the next allocation on the heap of the collector starts a collection.
    fn next_allocation_collects() -> bool {
        let before = control::collections();
        drop(Gc::new(0_u64));
        control::collections() != before
    }

    #[test]
    fn new_memory_is_reported_once() {
        assert!(!next_allocation_collects());
        let mut list = BindingList::new(Vec::new(), MANY);
        assert!(next_allocation_collects());

        // The same memory again, with as many variables and with fewer.
        for count in [MANY, 1, MANY] {
            list = BindingList::new(list.take_memory(), count);
            assert!(!next_allocation_collects());
        }
    }

    #[test]
    fn memory_of_a_list_that_grows_is_reported() {
        let list = BindingList::default();
        list.grow(1);
        assert!(!next_allocation_collects());
        list.grow(MANY as usize);
        assert!(next_allocation_collects());
        // Nothing is added.
        list.grow(MANY as usize);
        assert!(!next_allocation_collects());
    }
}
