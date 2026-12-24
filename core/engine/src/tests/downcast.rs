//! `downcast_ref` and `downcast_mut` borrow the object as its own type (topic `downcast-borrow`, see
//! `PRECK.md`). Miri checks with Stacked Borrows that the borrow reaches all of the data.

use crate::{JsData, JsObject};
use boa_gc::{Finalize, Trace};

/// Data that is much larger than the erased form of an object, which has none.
#[derive(Debug, Trace, Finalize, JsData)]
struct Large([u64; 8]);

fn large() -> JsObject {
    JsObject::from_proto_and_data(None, Large([1, 2, 3, 4, 5, 6, 7, 8]))
}

#[test]
fn downcast_ref_reaches_all_of_the_data() {
    let object = large();
    let data = object.downcast_ref::<Large>().expect("a `Large`");
    assert_eq!(data.0, [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn downcast_mut_reaches_all_of_the_data() {
    let object = large();
    object.downcast_mut::<Large>().expect("a `Large`").0[7] = 9;
    let data = object.downcast_mut::<Large>().expect("a `Large`");
    assert_eq!(data.0, [1, 2, 3, 4, 5, 6, 7, 9]);
}

#[test]
#[should_panic(expected = "Object already mutably borrowed")]
fn downcast_ref_of_a_mutably_borrowed_object_panics() {
    let object = large();
    let _first = object.downcast_mut::<Large>();
    let _second = object.downcast_ref::<Large>();
}

#[test]
#[should_panic(expected = "Object already borrowed")]
fn downcast_mut_of_a_borrowed_object_panics() {
    let object = large();
    let _first = object.downcast_ref::<Large>();
    let _second = object.downcast_mut::<Large>();
}
