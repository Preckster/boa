//! Tests of the raw handles. The collector is per thread and so are the counters here, and every
//! test runs on a thread of its own.

use std::{cell::Cell, mem::ManuallyDrop};

use boa_gc::{Finalize, Trace, force_collect};

use super::{
    bigint_as_raw, bigint_from_raw, bigint_into_raw, bigint_ref_from_raw, object_as_raw,
    object_from_raw, object_into_raw, object_ref_from_raw, symbol_as_raw, symbol_from_raw,
    symbol_into_raw, symbol_ref_from_raw,
};
use crate::{JsBigInt, JsData, JsObject, JsString, JsSymbol, JsValue};

thread_local! {
    static FREED: Cell<usize> = const { Cell::new(0) };
}

/// The number of `Probe`s that the collector has freed on this thread.
fn freed() -> usize {
    FREED.get()
}

/// An object's data that counts how many were freed.
#[derive(Trace, JsData)]
struct Probe;

// What `Finalize` is for: it runs when the collector frees the object that holds the data.
impl Finalize for Probe {
    fn finalize(&self) {
        FREED.set(FREED.get() + 1);
    }
}

fn probe() -> JsObject {
    JsObject::from_proto_and_data(Option::<JsObject>::None, Probe)
}

// --- Objects ------------------------------------------------------------------------------------

#[test]
fn an_object_comes_back_as_itself() {
    let object = probe();
    let raw = object_into_raw(object.clone());
    // SAFETY: `raw` was just made by `object_into_raw` and is given back once.
    let back = unsafe { object_from_raw(raw) };
    assert!(JsObject::equals(&object, &back));
    assert!(back.is::<Probe>());
}

#[test]
fn clones_of_an_object_have_one_pointer_and_two_objects_have_two() {
    let first = probe();
    let second = probe();
    assert_eq!(object_as_raw(&first), object_as_raw(&first.clone()));
    assert_ne!(object_as_raw(&first), object_as_raw(&second));
}

#[test]
fn the_pointer_of_into_raw_and_of_as_raw_is_the_same() {
    let object = probe();
    let seen = object_as_raw(&object);
    let raw = object_into_raw(object.clone());
    assert_eq!(seen, raw);
    // SAFETY: given back once.
    drop(unsafe { object_from_raw(raw) });
}

#[test]
fn into_raw_keeps_the_object_alive_until_it_is_given_back() {
    let object = probe();
    let raw = object_into_raw(object);
    force_collect();
    assert_eq!(
        freed(),
        0,
        "the pointer holds the count that the handle had"
    );
    // SAFETY: given back once.
    let back = unsafe { object_from_raw(raw) };
    force_collect();
    assert_eq!(freed(), 0, "the handle that came back holds it");
    drop(back);
    force_collect();
    assert_eq!(freed(), 1);
}

#[test]
fn as_raw_keeps_nothing_alive() {
    let object = probe();
    let _raw = object_as_raw(&object);
    drop(object);
    force_collect();
    assert_eq!(freed(), 1, "the pointer made no count of its own");
}

#[test]
fn as_raw_gives_back_the_count_that_it_took() {
    // If `object_as_raw` left a count behind, the object would not be freed after the one
    // handle that we hold is dropped. Many calls: a count that leaks once per call would also
    // overflow nothing, so the check is that the object is freed at all.
    let object = probe();
    for _ in 0..1000 {
        let _ = object_as_raw(&object);
    }
    drop(object);
    force_collect();
    assert_eq!(freed(), 1);
}

#[test]
fn ref_from_raw_makes_a_handle_and_leaves_the_pointer_where_it_was() {
    let object = probe();
    let raw = object_as_raw(&object);
    // SAFETY: `object` is alive and holds the allocation.
    let again = unsafe { object_ref_from_raw(raw) };
    assert!(JsObject::equals(&object, &again));
    drop(object);
    force_collect();
    assert_eq!(freed(), 0, "the new handle holds the object");
    assert_eq!(object_as_raw(&again), raw);
    drop(again);
    force_collect();
    assert_eq!(freed(), 1);
}

#[test]
fn an_object_in_a_value_has_the_address_of_its_pointer_in_its_bits() {
    let object = probe();
    let value = JsValue::from(object.clone());
    let address = object_as_raw(&object).as_ptr() as usize as u64;
    assert_eq!(value.raw_bits() & 0x0000_FFFF_FFFF_FFFF, address);
}

#[test]
fn a_property_set_through_one_handle_is_seen_through_the_other() {
    let object = JsObject::with_null_proto();
    let raw = object_into_raw(object.clone());
    // SAFETY: given back once, at the end.
    let back = unsafe { object_ref_from_raw(raw) };
    let mut context = crate::Context::default();
    object
        .set(crate::js_string!("answer"), 42, true, &mut context)
        .expect("a plain object takes a property");
    assert_eq!(
        back.get(crate::js_string!("answer"), &mut context)
            .expect("the property is there"),
        JsValue::new(42)
    );
    // SAFETY: the count that `object_into_raw` left.
    drop(unsafe { object_from_raw(raw) });
}

// --- Symbols ------------------------------------------------------------------------------------

#[test]
fn a_symbol_comes_back_as_itself() {
    let symbol = JsSymbol::new(Some(JsString::from("probe"))).expect("a symbol");
    let raw = symbol_into_raw(symbol.clone());
    // SAFETY: given back once.
    let back = unsafe { symbol_from_raw(raw) };
    assert_eq!(symbol, back);
    assert_eq!(back.description(), Some(JsString::from("probe")));
}

#[test]
fn clones_of_a_symbol_have_one_pointer_and_two_symbols_have_two() {
    let first = JsSymbol::new(Some(JsString::from("a"))).expect("a symbol");
    let second = JsSymbol::new(Some(JsString::from("a"))).expect("a symbol");
    assert_eq!(symbol_as_raw(&first), symbol_as_raw(&first.clone()));
    assert_ne!(
        symbol_as_raw(&first),
        symbol_as_raw(&second),
        "equal descriptions, two symbols"
    );
    assert_eq!(symbol_into_raw_and_back(&first), symbol_as_raw(&first));
}

fn symbol_into_raw_and_back(symbol: &JsSymbol) -> std::ptr::NonNull<std::ffi::c_void> {
    let raw = symbol_into_raw(symbol.clone());
    // SAFETY: given back once.
    drop(unsafe { symbol_from_raw(raw) });
    raw
}

#[test]
fn a_well_known_symbol_comes_back_as_itself() {
    let symbol = JsSymbol::iterator();
    let raw = symbol_as_raw(&symbol);
    // SAFETY: `symbol` is alive and holds the allocation.
    let again = unsafe { symbol_ref_from_raw(raw) };
    assert_eq!(symbol, again);
    assert_eq!(symbol_as_raw(&JsSymbol::iterator()), raw);
}

// --- Big integers -------------------------------------------------------------------------------

#[test]
fn a_big_integer_comes_back_as_itself() {
    let number = JsBigInt::from(12_345_i32);
    let raw = bigint_into_raw(number.clone());
    // SAFETY: given back once.
    let back = unsafe { bigint_from_raw(raw) };
    assert_eq!(number, back);
    assert_eq!(back.to_string(), "12345");
}

#[test]
fn clones_of_a_big_integer_have_one_pointer_and_separate_numbers_have_two() {
    let first = JsBigInt::from(7_i32);
    let second = JsBigInt::from(7_i32);
    assert_eq!(bigint_as_raw(&first), bigint_as_raw(&first.clone()));
    assert_eq!(first, second, "equal as numbers");
    assert_ne!(
        bigint_as_raw(&first),
        bigint_as_raw(&second),
        "two allocations"
    );
    // SAFETY: `first` is alive and holds the allocation.
    let again = unsafe { bigint_ref_from_raw(bigint_as_raw(&first)) };
    assert_eq!(again, first);
}

// --- The 64 bits of a value ---------------------------------------------------------------------

/// Gives a value back through its bits, as `into_raw_bits` and `from_raw_bits` do.
fn through_bits(value: JsValue) -> JsValue {
    let bits = value.into_raw_bits();
    // SAFETY: the bits were just made by `into_raw_bits` and are given back once.
    unsafe { JsValue::from_raw_bits(bits) }
}

#[test]
fn values_without_a_pointer_come_back_through_their_bits() {
    for value in [
        JsValue::undefined(),
        JsValue::null(),
        JsValue::new(true),
        JsValue::new(false),
        JsValue::new(0),
        JsValue::new(-7),
        JsValue::new(i32::MAX),
        JsValue::new(1.5),
        JsValue::new(-0.0),
        JsValue::new(f64::INFINITY),
    ] {
        let back = through_bits(value.clone());
        assert!(
            JsValue::same_value(&value, &back),
            "{value:?} came back as {back:?}"
        );
        assert_eq!(value.raw_bits(), back.raw_bits());
    }
    assert!(
        through_bits(JsValue::nan())
            .as_number()
            .is_some_and(f64::is_nan)
    );
}

#[test]
fn the_bits_of_a_number_are_its_ieee_bits() {
    assert_eq!(JsValue::new(1.5).raw_bits(), 1.5_f64.to_bits());
    assert_eq!(JsValue::new(-0.0).raw_bits(), (-0.0_f64).to_bits());
}

#[test]
fn values_with_a_pointer_come_back_through_their_bits() {
    let string = JsValue::from(JsString::from("raw bits"));
    let symbol = JsValue::from(JsSymbol::new(Some(JsString::from("s"))).expect("a symbol"));
    let bigint = JsValue::from(JsBigInt::from(99_i32));
    let object = JsValue::from(probe());
    for value in [string, symbol, bigint, object] {
        let before = value.raw_bits();
        let back = through_bits(value.clone());
        assert_eq!(before, back.raw_bits(), "the same allocation");
        assert!(JsValue::strict_equals(&value, &back));
    }
}

#[test]
fn into_raw_bits_keeps_the_object_alive_until_the_value_is_given_back() {
    let bits = JsValue::from(probe()).into_raw_bits();
    force_collect();
    assert_eq!(freed(), 0, "the bits hold the count that the value had");
    // SAFETY: given back once.
    let back = unsafe { JsValue::from_raw_bits(bits) };
    force_collect();
    assert_eq!(freed(), 0, "the value that came back holds it");
    drop(back);
    force_collect();
    assert_eq!(freed(), 1);
}

#[test]
fn raw_bits_takes_nothing_and_a_value_made_from_them_can_be_forgotten() {
    let value = JsValue::from(probe());
    let bits = value.raw_bits();
    // SAFETY: `value` is alive and holds the count, so the result is not dropped.
    let alias = ManuallyDrop::new(unsafe { JsValue::from_raw_bits(bits) });
    assert!(JsValue::strict_equals(&value, &alias));
    drop(value);
    force_collect();
    assert_eq!(freed(), 1, "reading the bits made no count");
}

#[test]
fn bits_from_a_string_read_the_string() {
    let value = JsValue::from(JsString::from("text"));
    let back = through_bits(value);
    assert_eq!(back.as_string().expect("a string"), JsString::from("text"));
}
