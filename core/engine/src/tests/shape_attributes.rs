//! A changed `writable`, `enumerable` or `configurable` stays when a shared shape is built again:
//! after a `delete`, and after a value became a getter or setter or the other way round. All
//! values are those of V8.

use crate::{TestAction, run_test_actions};

/// Every script makes its own object and ends with a comparison that is true.
fn all_hold(scripts: &[&str]) {
    for script in scripts {
        run_test_actions([TestAction::assert(format!("{{ {script} }}"))]);
    }
}

/// `d` is what the descriptor of a property of `p` says, and `keys` all that `p` has, in order.
const LOOK: &str = "const d = k => { const x = Object.getOwnPropertyDescriptor(p, k); \
     return ('value' in x ? String(x.value) + (x.writable ? 'w' : '-') : 'acc') \
     + (x.enumerable ? 'e' : '-') + (x.configurable ? 'c' : '-'); }; \
     const keys = () => Reflect.ownKeys(p).map(k => String(k) + ':' + d(k)).join();";

fn all_hold_and_look(scripts: &[&str]) {
    for script in scripts {
        run_test_actions([TestAction::assert(format!("{{ {LOOK} {script} }}"))]);
    }
}

#[test]
fn a_delete_keeps_changed_attributes() {
    all_hold(&[
        "const p = { a: 1, b: 2 }; Object.defineProperty(p, 'a', { writable: false }); \
         delete p.b; p.a = 5; p.a === 1",
        "const p = { a: 1, b: 2, c: 3 }; Object.defineProperty(p, 'a', { enumerable: false }); \
         delete p.b; Object.keys(p).join() === 'c'",
        "const p = { a: 1, b: 2 }; Object.defineProperty(p, 'a', { configurable: false }); \
         delete p.b; delete p.a === false && p.a === 1",
    ]);
}

#[test]
fn a_delete_keeps_the_order_and_every_attribute() {
    all_hold_and_look(&[
        // Changed before the deleted one.
        "const p = { a: 1, b: 2, c: 3 }; Object.defineProperty(p, 'a', { writable: false }); \
         delete p.b; keys() === 'a:1-ec,c:3wec'",
        // Changed after the deleted one, and not the last.
        "const p = { a: 1, b: 2, c: 3, d: 4 }; Object.defineProperty(p, 'c', { enumerable: false }); \
         delete p.b; keys() === 'a:1wec,c:3w-c,d:4wec'",
        // Both, one of them twice, and the first property goes.
        "const p = { z: 0, a: 1, b: 2, c: 3 }; Object.defineProperty(p, 'c', { writable: false }); \
         Object.defineProperty(p, 'a', { enumerable: false }); \
         Object.defineProperty(p, 'c', { enumerable: false }); delete p.z; \
         keys() === 'a:1w-c,b:2wec,c:3--c'",
        // Changed before the deleted one was there: no change of attributes lies on the way.
        "const p = { a: 1 }; Object.defineProperty(p, 'a', { writable: false }); p.b = 2; \
         p.c = 3; delete p.b; keys() === 'a:1-ec,c:3wec'",
        // All go, one by one, the first first.
        "const p = { a: 1, b: 2, c: 3 }; Object.defineProperty(p, 'c', { writable: false }); \
         delete p.a; const two = keys(); delete p.b; const one = keys(); delete p.c; \
         two === 'b:2wec,c:3-ec' && one === 'c:3-ec' && keys() === ''",
        // The changed one is deleted and comes again.
        "const p = { a: 1, b: 2 }; Object.defineProperty(p, 'a', { writable: false }); \
         delete p.a; p.a = 3; keys() === 'b:2wec,a:3wec'",
        // A new prototype between the changes.
        "const p = { a: 1, b: 2, c: 3 }; Object.defineProperty(p, 'a', { writable: false }); \
         Object.setPrototypeOf(p, { q: 9 }); Object.defineProperty(p, 'c', { enumerable: false }); \
         delete p.b; keys() === 'a:1-ec,c:3w-c' && p.q === 9",
        // Symbols and accessors, which take two places of the storage.
        "const s = Symbol('s'); const p = { get g() { return 7; }, [s]: 1, b: 2, c: 3 }; \
         Object.defineProperty(p, 'g', { enumerable: false }); \
         Object.defineProperty(p, s, { writable: false }); delete p.b; \
         keys() === 'g:acc-c,c:3wec,Symbol(s):1-ec' && p.g === 7 && p[s] === 1 && p.c === 3",
    ]);
}

#[test]
fn a_frozen_or_sealed_object_stays_so_after_a_failing_delete() {
    all_hold_and_look(&[
        "const p = { a: 1, b: 2 }; Object.freeze(p); const gone = delete p.b; p.a = 5; \
         !gone && Object.isFrozen(p) && keys() === 'a:1-e-,b:2-e-'",
        "const p = { a: 1, b: 2, c: 3 }; Object.defineProperty(p, 'a', { writable: false, \
         configurable: false }); delete p.b; const gone = delete p.a; p.a = 5; \
         !gone && keys() === 'a:1-e-,c:3wec'",
        "const p = { a: 1, b: 2 }; Object.seal(p); delete p.b; p.a = 5; \
         Object.isSealed(p) && keys() === 'a:5we-,b:2we-'",
    ]);
}

#[test]
fn a_value_and_an_accessor_keep_the_attributes_of_the_others() {
    all_hold_and_look(&[
        // A value becomes a getter.
        "const p = { a: 1, b: 2, c: 3 }; Object.defineProperty(p, 'a', { writable: false }); \
         Object.defineProperty(p, 'c', { enumerable: false }); \
         Object.defineProperty(p, 'b', { get() { return 8; } }); p.a = 5; \
         keys() === 'a:1-ec,b:accec,c:3w-c' && p.b === 8 && p.c === 3",
        // The last property becomes a getter.
        "const p = { a: 1, b: 2 }; Object.defineProperty(p, 'a', { writable: false }); \
         Object.defineProperty(p, 'b', { get() { return 8; } }); p.a = 5; \
         keys() === 'a:1-ec,b:accec'",
        // A getter becomes a value.
        "const p = { a: 1, get b() { return 2; }, c: 3 }; \
         Object.defineProperty(p, 'a', { writable: false }); \
         Object.defineProperty(p, 'c', { configurable: false }); \
         Object.defineProperty(p, 'b', { value: 4 }); p.a = 5; \
         keys() === 'a:1-ec,b:4-ec,c:3we-'",
        // The changed property itself becomes a getter and a value again.
        "const p = { a: 1, b: 2 }; Object.defineProperty(p, 'a', { enumerable: false }); \
         Object.defineProperty(p, 'a', { get() { return 6; } }); \
         Object.defineProperty(p, 'a', { value: 7 }); keys() === 'a:7--c,b:2wec'",
    ]);
}
