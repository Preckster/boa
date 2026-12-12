//! The 64-bit form of a NaN-boxed value, read and rebuilt (the fork's topic `raw-handles`).
//!
//! This is a child module of `nan_boxed` only so that it can reach the private `value` and
//! `from_inner_unchecked`; the public functions are on `JsValue`, in `value::raw_handles`.

use std::ptr;

use super::NanBoxedValue;

impl NanBoxedValue {
    /// The 64 bits of the value: the bits of a number, or the tag and the address of a string,
    /// symbol, big integer or object. Nothing is given up: the value is still owned by `self`.
    ///
    /// The address that the bits hold is exposed, so that [`NanBoxedValue::from_raw_bits`] may
    /// give it its provenance back.
    #[inline]
    pub(crate) fn raw_bits(&self) -> u64 {
        // `expose_provenance` is a no-op at run time; it makes the address one that a pointer
        // made later by `with_exposed_provenance_mut` may use.
        let _ = self.ptr.expose_provenance();
        self.value()
    }

    /// A value from the bits that `raw_bits` gave.
    ///
    /// # Safety
    ///
    /// `bits` must be the bits of a value that is still alive and that this call takes over: a
    /// value that was consumed by `JsValue::into_raw_bits` and not given back since. Bits that
    /// are not a valid value, or that are given back twice, are undefined behaviour when the
    /// result is used or dropped.
    #[inline]
    pub(crate) unsafe fn from_raw_bits(bits: u64) -> Self {
        Self {
            #[cfg(target_pointer_width = "32")]
            half: (bits >> 32) as u32,
            ptr: ptr::with_exposed_provenance_mut(bits as usize),
        }
    }
}
