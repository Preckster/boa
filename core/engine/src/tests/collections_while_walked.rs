//! A `Map` or `Set` that is changed while something walks it (topic `collections-while-walked`).

use crate::{
    Context, JsValue, Source, TestAction,
    builtins::{map::ordered_map::OrderedMap, set::ordered_set::OrderedSet},
    js_string,
    object::builtins::{JsMap, JsSet},
    run_test_actions,
};

#[test]
fn an_iterator_meets_what_is_added_after_clear() {
    run_test_actions([
        TestAction::run(
            r#"
            function walked(collection, add) {
                const iterator = collection.keys();
                const met = [iterator.next().value];
                collection.clear();
                add(collection, "x");
                met.push(iterator.next().value);
                collection.clear();
                collection.clear();
                add(collection, "y");
                add(collection, "z");
                met.push(iterator.next().value, iterator.next().value, iterator.next().done);
                add(collection, "late");
                met.push(iterator.next().done, collection.size, [...collection.keys()].join("+"));
                return met.join();
            }
            const toMap = (map, key) => map.set(key, 1);
            const toSet = (set, key) => set.add(key);
            "#,
        ),
        TestAction::assert_eq(
            "walked(new Map([[1, 1], [2, 2]]), toMap)",
            js_string!("1,x,y,z,true,true,3,y+z+late"),
        ),
        TestAction::assert_eq(
            "walked(new Set([1, 2]), toSet)",
            js_string!("1,x,y,z,true,true,3,y+z+late"),
        ),
    ]);
}

#[test]
fn for_each_meets_what_is_added_after_clear() {
    run_test_actions([
        TestAction::run(
            r#"
            function met(collection, add) {
                const met = [];
                collection.forEach((_, key) => {
                    met.push(key);
                    if (key === 1) {
                        collection.clear();
                        add(3);
                        add(4);
                    }
                });
                return met.join();
            }
            const map = new Map([[1, 1], [2, 2]]);
            const set = new Set([1, 2]);
            "#,
        ),
        TestAction::assert_eq("met(map, key => map.set(key, 1))", js_string!("1,3,4")),
        TestAction::assert_eq("met(set, key => set.add(key))", js_string!("1,3,4")),
    ]);
}

#[test]
fn a_cleared_collection_is_empty_for_everybody_else() {
    run_test_actions([
        TestAction::run(
            r#"
            const set = new Set([1, 2, 3]);
            const open = set.values();
            open.next();
            set.delete(2);
            set.clear();
            "#,
        ),
        TestAction::assert_eq("set.size", 0),
        TestAction::assert_eq("[...set].length", 0),
        TestAction::assert_eq("set.union(new Set([7])).size", 1),
        TestAction::assert_eq("set.isSubsetOf(new Set())", true),
        TestAction::assert_eq("set.isDisjointFrom(new Set([1]))", true),
        TestAction::assert_eq("open.next().done", true),
    ]);
}

#[test]
fn has_may_change_the_set() {
    run_test_actions([
        TestAction::run(
            r#"
            function seen(method, change, answer) {
                const set = new Set([1, 2, 3]);
                const seen = [];
                const result = set[method]({
                    size: 100,
                    has(value) { change(set, value, seen); seen.push(value); return answer; },
                    keys() { throw new Error("not asked for"); },
                });
                return seen.join() + (result instanceof Set ? "|" + [...result].join() : "");
            }
            const remove = (set, value) => set.delete(value);
            const again = (set, value, seen) => {
                if (value === 2 && !seen.includes(2)) { set.delete(2); set.add(2); }
            };
            const add = (set, value) => { if (value === 3) set.add(4); };
            const clear = (set, value) => { if (value === 1) { set.clear(); set.add(9); } };
            "#,
        ),
        TestAction::assert_eq(
            "seen('intersection', remove, true)",
            js_string!("1,2,3|1,2,3"),
        ),
        TestAction::assert_eq(
            "seen('intersection', again, true)",
            js_string!("1,2,3,2|1,2,3"),
        ),
        TestAction::assert_eq("seen('intersection', add, false)", js_string!("1,2,3,4|")),
        TestAction::assert_eq("seen('intersection', clear, true)", js_string!("1,9|1,9")),
        TestAction::assert_eq("seen('isSubsetOf', remove, true)", js_string!("1,2,3")),
        TestAction::assert_eq("seen('isSubsetOf', again, true)", js_string!("1,2,3,2")),
        TestAction::assert_eq("seen('isSubsetOf', add, true)", js_string!("1,2,3,4")),
        TestAction::assert_eq("seen('isDisjointFrom', remove, false)", js_string!("1,2,3")),
        TestAction::assert_eq(
            "seen('isDisjointFrom', again, false)",
            js_string!("1,2,3,2"),
        ),
        TestAction::assert_eq("seen('isDisjointFrom', add, false)", js_string!("1,2,3,4")),
        TestAction::assert_eq(
            "seen('difference', remove, false)",
            js_string!("1,2,3|1,2,3"),
        ),
    ]);
}

#[test]
fn a_native_walk_goes_past_an_empty_place() {
    let context = &mut Context::default();
    context
        .eval(Source::from_bytes(
            "const map = new Map([[1, 'a'], [2, 'b'], [3, 'c']]);
             const set = new Set([1, 2, 3]);
             const open = [map.keys(), set.keys()];
             for (const iterator of open) iterator.next();
             map.delete(2);
             set.delete(1);",
        ))
        .unwrap();
    let mut get = |name: &str| {
        let value = context.eval(Source::from_bytes(name)).unwrap();
        value.as_object().unwrap()
    };
    let (map, set) = (get("map"), get("set"));

    let mut met = Vec::new();
    JsMap::from_object(map)
        .unwrap()
        .for_each_native(|key, _| {
            assert!(met.len() < 3);
            met.push(key);
            Ok(())
        })
        .unwrap();
    assert_eq!(met, [JsValue::from(1), JsValue::from(3)]);

    let mut met = Vec::new();
    JsSet::from_object(set)
        .unwrap()
        .for_each_native(|value| {
            assert!(met.len() < 3);
            met.push(value);
            Ok(())
        })
        .unwrap();
    assert_eq!(met, [JsValue::from(2), JsValue::from(3)]);
}

#[test]
fn a_copy_is_walked_by_nobody() {
    let mut map = OrderedMap::new();
    let mut set = OrderedSet::new();
    for i in 0..3 {
        map.insert(JsValue::from(i), i);
        set.add(JsValue::from(i));
    }
    map.lock();
    set.lock();
    map.remove(&JsValue::from(0));
    set.delete(&JsValue::from(0));

    let (mut map_copy, mut set_copy) = (map.clone(), set.clone());
    assert_eq!((map.full_len(), set.full_len()), (3, 3));
    assert_eq!((map_copy.full_len(), set_copy.full_len()), (2, 2));
    map_copy.remove(&JsValue::from(1));
    set_copy.delete(&JsValue::from(1));
    assert_eq!((map_copy.full_len(), set_copy.full_len()), (1, 1));
    assert_eq!(map_copy.get_index(0), Some((&JsValue::from(2), &2)));
    assert_eq!(set_copy.get_index(0), Some(&JsValue::from(2)));
}

#[test]
fn clear_makes_no_entries() {
    let mut map = OrderedMap::new();
    let mut set = OrderedSet::new();
    map.lock();
    set.lock();
    for i in 0..1000 {
        map.insert(JsValue::from(i), i);
        set.add(JsValue::from(i));
        map.clear();
        set.clear();
        assert_eq!((map.len(), set.len()), (0, 0));
        assert!(map.is_empty() && set.is_empty());
        assert_eq!((map.iter().count(), set.iter().count()), (0, 0));
    }
    assert_eq!((map.first_index(), set.first_index()), (1000, 1000));
    assert_eq!((map.full_len(), set.full_len()), (1000, 1000));
    assert_eq!((map.get_index(999), set.get_index(999)), (None, None));
    map.unlock();
    set.unlock();
    assert_eq!((map.full_len(), set.full_len()), (0, 0));

    // An empty place is no element either.
    map.lock();
    set.lock();
    map.insert(JsValue::from(1), 1);
    set.add(JsValue::from(1));
    map.remove(&JsValue::from(1));
    set.delete(&JsValue::from(1));
    assert_eq!((map.full_len(), set.full_len()), (1, 1));
    assert!(map.is_empty() && set.is_empty());
}
