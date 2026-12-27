//! Elements between which the last hole was filled are stored densely again, and a script sees nothing of it.

use crate::{Context, Source, TestAction, object::IndexedProperties, run_test_actions};
use indoc::indoc;

/// How the elements of the object that `source` gives are stored, and how many there are.
fn storage(source: &str) -> (&'static str, usize) {
    let context = &mut Context::default();
    let value = context
        .eval(Source::from_bytes(source))
        .expect("the script runs");
    let object = value.as_object().expect("the script gives an object");
    let object = object.borrow();
    let elements = &object.properties().indexed_properties;
    let kind = match elements {
        IndexedProperties::DenseI32(_) => "integers",
        IndexedProperties::DenseF64(_) => "numbers",
        IndexedProperties::DenseElement(_) => "values",
        IndexedProperties::SparseElement(_) => "sparse",
        IndexedProperties::SparseProperty(_) => "descriptors",
    };
    (kind, object.properties().index_property_keys().count())
}

#[test]
fn a_filled_array_is_dense() {
    // The way in which a widely used SHA-256 script clears its block.
    let block = "let b = []; b[0] = b[4] = b[1] = b[2] = b[3] = 0; b";
    assert_eq!(storage(block), ("integers", 5));

    for (value, kind) in [
        ("i", "integers"),
        ("i / 2", "numbers"),
        ("-0", "numbers"),
        ("i ? i : 'zero'", "values"),
        ("undefined", "values"),
    ] {
        let down =
            format!("let a = new Array(100); for (let i = 99; i >= 0; i--) a[i] = {value}; a");
        assert_eq!(storage(&down), (kind, 100));
    }
    assert_eq!(
        storage("let o = {}; o[1] = 1; o[0] = 0; o"),
        ("integers", 2)
    );
}

#[test]
fn an_array_with_a_hole_is_sparse() {
    assert_eq!(storage("let a = []; a[2] = 2; a[0] = 0; a"), ("sparse", 2));
    assert_eq!(storage("let a = []; a[2] = 2; a[2] = 3; a"), ("sparse", 1));
    // As many elements as the largest index was, but the hole is still there.
    assert_eq!(
        storage("let a = []; a[3] = 3; a[0] = 0; a[1] = 1; delete a[3]; a[4] = 4; a"),
        ("sparse", 3)
    );
    // An element that is not only a value.
    assert_eq!(
        storage("let a = []; a[1] = 1; Object.defineProperty(a, 0, { value: 0 }); a"),
        ("descriptors", 2)
    );
}

#[test]
fn holes_that_come_again_do_not_copy_all_elements_each_time() {
    // Ten elements were dense, so the next change is at twenty.
    let refilled = "let a = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]; delete a[3]; a[3] = 3; ";
    assert_eq!(storage(&format!("{refilled} a")), ("sparse", 10));
    let up_to = |end| format!("{refilled} for (let i = 10; i < {end}; i++) a[i] = i; a");
    assert_eq!(storage(&up_to(19)), ("sparse", 19));
    assert_eq!(storage(&up_to(20)), ("integers", 20));
}

#[test]
fn values_are_right_after_the_change() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            // The same steps on an array and on a list of pairs that knows nothing of elements.
            let seed = 1;
            const random = (n) => (seed = (seed * 48271) % 2147483647) % n;
            const values = [1, 2.5, -0, "text", undefined, NaN, 7, 8, 9];
            function difference() {
                for (let round = 0; round < 300; round++) {
                    const array = [];
                    const model = new Map();
                    let length = 0;
                    const size = 2 + random(12);
                    const kinds = 1 + random(values.length);
                    for (let step = 0; step < 60; step++) {
                        const index = random(size);
                        const value = values[random(kinds)];
                        switch (random(12)) {
                            case 0:
                                delete array[index];
                                model.delete(index);
                                break;
                            case 1:
                                array.push(value);
                                model.set(length++, value);
                                break;
                            case 2:
                                if (length > 0) {
                                    array.length = --length;
                                    model.delete(length);
                                }
                                break;
                            default:
                                array[index] = value;
                                model.set(index, value);
                                length = Math.max(length, index + 1);
                        }
                        const keys = [...model.keys()].sort((a, b) => a - b);
                        if (array.length !== length || Object.keys(array).join() !== keys.join()
                            || !keys.every((key) => Object.is(array[key], model.get(key)))) {
                            return `round ${round}, step ${step}`;
                        }
                    }
                }
                return "none";
            }
        "#}),
        TestAction::assert_eq("difference()", crate::js_str!("none")),
    ]);
}

#[test]
fn a_write_through_super_goes_to_the_receiver() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            const sparse = []; sparse[5] = 5; sparse[4] = 4;
            const filled = []; for (let i = 5; i >= 0; i--) filled[i] = i;
            const dense = [0, 1, 2, 3, 4, 5];
            function right(parent) {
                const before = JSON.stringify(parent);
                const child = { __proto__: parent, write(i, v) { super[i] = v; } };
                child.write(4, "there");
                child.write(6, "behind the end");
                return child[4] === "there" && child[6] === "behind the end"
                    && Object.keys(child).join() === "4,6,write"
                    && JSON.stringify(parent) === before && parent.length === 6;
            }
            // The receiver is an array too, but not the one in which the lookup starts.
            const list = [0, 1];
            ({ __proto__: dense, write(i, v) { super[i] = v; } }).write.call(list, 1, "own");
            // The receiver is the array in which the lookup starts.
            const self = [0, 1, 2];
            ({ __proto__: self, write(i, v) { super[i] = v; } }).write.call(self, 1, "self");
        "#}),
        TestAction::assert("right(sparse)"),
        TestAction::assert("right(filled)"),
        TestAction::assert("right(dense)"),
        TestAction::assert("list[1] === 'own' && dense[1] === 1"),
        TestAction::assert("self[1] === 'self' && self.length === 3"),
    ]);
}

#[test]
fn writes_to_sparse_elements_are_refused_where_they_must_be() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            "use strict";
            const refused = (f) => { try { f(); return false; } catch (e) { return e instanceof TypeError; } };
            const closed = []; closed[2] = 2; Object.preventExtensions(closed);
            const frozen = []; frozen[2] = 2; Object.freeze(frozen);
            closed[2] = 3;
            let written;
            const parent = Object.create(Array.prototype, { 0: { set(v) { written = v; } } });
            const child = []; child[1] = 1; Object.setPrototypeOf(child, parent);
            child[0] = "through the setter";
        "#}),
        TestAction::assert("closed[2] === 3 && refused(() => { 'use strict'; closed[0] = 0; })"),
        TestAction::assert("!(0 in closed) && closed.length === 3"),
        TestAction::assert("refused(() => { 'use strict'; frozen[2] = 3; }) && frozen[2] === 2"),
        TestAction::assert("written === 'through the setter' && !Object.hasOwn(child, 0)"),
    ]);
}
