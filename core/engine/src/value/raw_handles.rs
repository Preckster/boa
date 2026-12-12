//! Raw handles: a [`JsObject`], [`JsSymbol`] or [`JsBigInt`] as a bare pointer and back, and a
//! [`JsValue`] as its 64 bits and back (the fork's topic `raw-handles`).
//!
//! An embedder whose own API hands out pointers to objects (`*mut JSObject`, in the browser's
//! case) needs the pointer to be the object itself, with no box in between. Boa's `NaN`-boxed
//! value has the functions already, as `pub(crate)`; this module offers them, and nothing else
//! changes. The pair on `Gc` (`Gc::into_raw` and `Gc::from_raw`) and on `JsString`
//! (`JsString::into_raw` and `JsString::from_raw`) are public already.
//!
//! The module exists only when the feature `jsvalue-enum` is off, which is the default.
//!
//! # What a pointer is
//!
//! | Handle | The pointer is the address of | Two handles to one thing give |
//! | --- | --- | --- |
//! | [`JsObject`] | the object's allocation in the collector | the same pointer |
//! | [`JsSymbol`] | the symbol's allocation | the same pointer |
//! | [`JsBigInt`] | the big integer's allocation | the same pointer, for clones of one `JsBigInt` |
//!
//! Two `JsBigInt`s that were made apart and are equal as numbers are two allocations and give two
//! pointers; compare them as numbers.
//!
//! # Ownership
//!
//! `*_into_raw` takes a handle and gives a pointer; the handle's count stays where it was, so the
//! thing stays alive (for an object, as a root of the collector) until `*_from_raw` takes the
//! pointer back and the handle it returns is dropped. A pointer that was not given back leaks
//! its thing for the life of the thread.
//!
//! `*_as_raw` takes a reference and gives the same pointer without changing any count. That
//! pointer keeps nothing alive: it is valid for as long as some handle is. `*_ref_from_raw` makes
//! a new handle from a pointer, with one more count, while a handle that you know is alive holds
//! the thing; the pointer stays valid as it was.
//!
//! # Safety
//!
//! Every `*_from_raw` and `*_ref_from_raw` is `unsafe`, as `Gc::from_raw` is: the pointer must
//! be that of the same kind of thing, and for `*_from_raw` it must come from `*_into_raw` and
//! the count that this left must not have been given back already. Nothing here checks it.

use std::{ffi::c_void, mem::ManuallyDrop, ptr::NonNull};

use crate::{JsBigInt, JsObject, JsSymbol, JsValue, value::inner::InnerValue};

/// Takes the handle of an object and gives the address of the object. The count that the handle
/// held is kept, so the object stays alive until [`object_from_raw`] gives it back.
#[inline]
#[must_use]
pub fn object_into_raw(object: JsObject) -> NonNull<c_void> {
    object.into_raw().cast()
}

/// The handle of the object at `raw`, with the count that [`object_into_raw`] left.
///
/// # Safety
///
/// `raw` must come from [`object_into_raw`] and must not have been given back already. A pointer
/// from [`object_as_raw`] left no count to take over: use [`object_ref_from_raw`] for it.
#[inline]
#[must_use]
pub unsafe fn object_from_raw(raw: NonNull<c_void>) -> JsObject {
    // SAFETY: the caller promises that `raw` is the address of a live object.
    unsafe { JsObject::from_raw(raw.cast()) }
}

/// The address of `object`, with no change to any count. The pointer keeps nothing alive.
#[inline]
#[must_use]
pub fn object_as_raw(object: &JsObject) -> NonNull<c_void> {
    let raw = object.clone().into_raw();
    // SAFETY: `raw` came from `into_raw` in the line above, and this gives back its count.
    drop(unsafe { JsObject::from_raw(raw) });
    raw.cast()
}

/// A new handle to the object at `raw`: the object gets one more count, and `raw` is not given
/// back.
///
/// # Safety
///
/// `raw` must be the address of a live object that something holds a handle to: it came from one
/// of the functions of this module, and the object has not been freed.
#[inline]
#[must_use]
pub unsafe fn object_ref_from_raw(raw: NonNull<c_void>) -> JsObject {
    // SAFETY: the caller promises that the object is alive; `ManuallyDrop` keeps the borrowed
    // handle from giving back a count that it never took.
    let borrowed = ManuallyDrop::new(unsafe { object_from_raw(raw) });
    JsObject::clone(&borrowed)
}

/// Takes the handle of a symbol and gives the address of the symbol. The count that the handle
/// held is kept, so the symbol stays alive until [`symbol_from_raw`] gives it back.
#[inline]
#[must_use]
pub fn symbol_into_raw(symbol: JsSymbol) -> NonNull<c_void> {
    symbol.into_raw().cast()
}

/// The handle of the symbol at `raw`, with the count that [`symbol_into_raw`] left.
///
/// # Safety
///
/// As for [`object_from_raw`], for a symbol.
#[inline]
#[must_use]
pub unsafe fn symbol_from_raw(raw: NonNull<c_void>) -> JsSymbol {
    // SAFETY: the caller promises that `raw` is the address of a live symbol.
    unsafe { JsSymbol::from_raw(raw.cast()) }
}

/// The address of `symbol`, with no change to any count. The pointer keeps nothing alive.
#[inline]
#[must_use]
pub fn symbol_as_raw(symbol: &JsSymbol) -> NonNull<c_void> {
    let raw = symbol.clone().into_raw();
    // SAFETY: `raw` came from `into_raw` in the line above, and this gives back its count.
    drop(unsafe { JsSymbol::from_raw(raw) });
    raw.cast()
}

/// A new handle to the symbol at `raw`; `raw` is not given back.
///
/// # Safety
///
/// As for [`object_ref_from_raw`], for a symbol.
#[inline]
#[must_use]
pub unsafe fn symbol_ref_from_raw(raw: NonNull<c_void>) -> JsSymbol {
    // SAFETY: as for `object_ref_from_raw`.
    let borrowed = ManuallyDrop::new(unsafe { symbol_from_raw(raw) });
    JsSymbol::clone(&borrowed)
}

/// Takes the handle of a big integer and gives the address of the number. The count that the
/// handle held is kept, so the number stays alive until [`bigint_from_raw`] gives it back.
#[inline]
#[must_use]
pub fn bigint_into_raw(bigint: JsBigInt) -> NonNull<c_void> {
    bigint.into_raw().cast()
}

/// The handle of the big integer at `raw`, with the count that [`bigint_into_raw`] left.
///
/// # Safety
///
/// As for [`object_from_raw`], for a big integer.
#[inline]
#[must_use]
pub unsafe fn bigint_from_raw(raw: NonNull<c_void>) -> JsBigInt {
    // SAFETY: the caller promises that `raw` is the address of a live big integer.
    unsafe { JsBigInt::from_raw(raw.as_ptr().cast_const().cast()) }
}

/// The address of `bigint`, with no change to any count. The pointer keeps nothing alive.
#[inline]
#[must_use]
pub fn bigint_as_raw(bigint: &JsBigInt) -> NonNull<c_void> {
    let raw = bigint.clone().into_raw();
    // SAFETY: `raw` came from `into_raw` in the line above, and this gives back its count.
    drop(unsafe { JsBigInt::from_raw(raw.as_ptr().cast_const()) });
    raw.cast()
}

/// A new handle to the big integer at `raw`; `raw` is not given back.
///
/// # Safety
///
/// As for [`object_ref_from_raw`], for a big integer.
#[inline]
#[must_use]
pub unsafe fn bigint_ref_from_raw(raw: NonNull<c_void>) -> JsBigInt {
    // SAFETY: as for `object_ref_from_raw`.
    let borrowed = ManuallyDrop::new(unsafe { bigint_from_raw(raw) });
    JsBigInt::clone(&borrowed)
}

impl JsValue {
    /// The 64 bits of the value, as Boa stores it: the bits of a number, or a tag and the address
    /// of a string, symbol, big integer or object. The value keeps what it holds.
    ///
    /// The tags are Boa's, not the browser's, and may change with Boa's own version; read them
    /// back only with [`JsValue::from_raw_bits`] of the same build.
    #[inline]
    #[must_use]
    pub fn raw_bits(&self) -> u64 {
        self.0.raw_bits()
    }

    /// Takes the value and gives its 64 bits. The count that a string, symbol, big integer or
    /// object held is kept, so what it points at stays alive until [`JsValue::from_raw_bits`]
    /// gives the value back.
    #[inline]
    #[must_use]
    pub fn into_raw_bits(self) -> u64 {
        let this = ManuallyDrop::new(self);
        this.0.raw_bits()
    }

    /// The value that `bits` stand for, with the count that [`JsValue::into_raw_bits`] left.
    ///
    /// # Safety
    ///
    /// `bits` must come from [`JsValue::into_raw_bits`] and must not have been given back
    /// already. Bits from [`JsValue::raw_bits`] may be given back only while the value that they
    /// were read from is alive, and then the result must not be dropped (wrap it in
    /// `ManuallyDrop`), or it gives back a count that it did not take.
    #[inline]
    #[must_use]
    pub unsafe fn from_raw_bits(bits: u64) -> JsValue {
        // SAFETY: the caller promises that the bits are those of a live value.
        JsValue::from_inner(unsafe { InnerValue::from_raw_bits(bits) })
    }
}

#[cfg(test)]
mod tests;
