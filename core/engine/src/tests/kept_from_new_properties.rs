//! What `Object.freeze`, `Object.seal` and `Object.preventExtensions` leave behind on a typed array, also when they
//! fail (topic `typed-array-integrity-tests`, see `PRECK.md`).
//!
//! `SetIntegrityLevel` asks for `[[PreventExtensions]]` first. A typed array refuses that if its length can change, and
//! stays as it was. Otherwise it gets no new properties from then on, and the `TypeError` comes at its first element,
//! which cannot be made read-only or fixed; the keys that are no index come later and are not touched.
//!
//! V8 is no measure here: it makes the other properties read-only before it throws, seals an array with elements, and
//! prevents extensions of an array over a resizable buffer.

use super::own_write::all_true;

/// `check(call, make, throws, extensible)`: calls `Object[call]` on the array and asks in every way whether it can get
/// new properties. Gives what is wrong.
const CHECK: &str = r"
    const wrong = [];
    function check(call, make, throws, extensible) {
        const a = make(), say = (what) => wrong.push(call + ' ' + make + ': ' + what);
        let thrown = null;
        try { if (Object[call](a) !== a) say('result'); } catch (e) { thrown = e; }
        if (throws ? !(thrown instanceof TypeError) : thrown !== null) say('threw ' + thrown);
        if (Object.isExtensible(a) !== extensible) say('Object.isExtensible');
        if (Reflect.isExtensible(a) !== extensible) say('Reflect.isExtensible');
        const K = ['computed'];
        a.named = 1;
        a[K[0]] = 1;
        for (const key of ['named', 'computed'])
            if (Object.hasOwn(a, key) !== extensible) say('a write added or refused ' + key);
        if (Reflect.set(a, 'set', 1) !== extensible) say('Reflect.set');
        if (Reflect.defineProperty(a, 'defined', { value: 1 }) !== extensible) say('Reflect.defineProperty');
        if (Reflect.defineProperty(a, Symbol(), { value: 1 }) !== extensible) say('a symbol');
        let strict = false;
        try { (function () { 'use strict'; a.strict = 1; })(); } catch (e) { strict = e instanceof TypeError; }
        if (strict === extensible) say('a strict write');
        if (Reflect.setPrototypeOf(a, null) !== extensible) say('Reflect.setPrototypeOf');
    }
    const resizable = (bytes) => new ArrayBuffer(bytes, { maxByteLength: 16 });
    const growable = (bytes) => new SharedArrayBuffer(bytes, { maxByteLength: 16 });
";

fn all_right(checks: &str) {
    all_true(&[&format!(
        "{CHECK} {checks}; if (wrong.length) throw new Error(wrong.join('; ')); true"
    )]);
}

#[test]
fn with_elements() {
    all_right(
        r"
        for (const make of [() => new Uint8Array(3), () => new Float64Array(2), () => new BigInt64Array(1),
                            () => new Uint8Array(new ArrayBuffer(8), 2, 3), () => new Uint8Array(growable(8), 0, 4)]) {
            check('freeze', make, true, false);
            check('seal', make, true, false);
            check('preventExtensions', make, false, false);
        }",
    );
}

#[test]
fn without_elements() {
    all_right(
        r"
        for (const make of [() => new Uint8Array(0), () => new Uint8Array(new ArrayBuffer(8), 8),
                            () => new Uint8Array(growable(8), 0, 0)])
            for (const call of ['freeze', 'seal', 'preventExtensions']) check(call, make, false, false);",
    );
}

/// The length can change, or the array can go out of bounds: all three are refused, and nothing has changed.
#[test]
fn over_a_buffer_that_changes_its_size() {
    all_right(
        r"
        for (const make of [() => new Uint8Array(resizable(8)), () => new Uint8Array(resizable(8), 2),
                            () => new Uint8Array(resizable(8), 0, 4), () => new Uint8Array(resizable(8), 0, 0),
                            () => new Uint8Array(resizable(0)), () => new Uint8Array(growable(8)),
                            () => new Uint8Array(growable(0))])
            for (const call of ['freeze', 'seal', 'preventExtensions']) check(call, make, true, true);",
    );
}

/// The error comes at element 0, before the array's other properties.
#[test]
fn other_properties_after_a_failure() {
    all_true(&[
        r"const a = new Uint8Array(3); a.x = 1; let thrown = false;
          try { Object.freeze(a); } catch (e) { thrown = e instanceof TypeError; }
          const d = Object.getOwnPropertyDescriptor(a, 'x');
          a.x = 2; a[0] = 7;
          thrown && d.writable && d.configurable && a.x === 2 && a[0] === 7 && delete a.x && !('x' in a)
            && !Reflect.set(a, 'x', 3) && !Object.isFrozen(a) && !Object.isSealed(a)",
        r"const a = new Uint8Array(3); a.x = 1; let thrown = false;
          try { Object.seal(a); } catch (e) { thrown = e instanceof TypeError; }
          thrown && Object.getOwnPropertyDescriptor(a, 'x').configurable && !Object.isSealed(a)",
        r"const a = new Uint8Array(0); a.x = 1; Object.freeze(a);
          const d = Object.getOwnPropertyDescriptor(a, 'x');
          !d.writable && !d.configurable && Object.isFrozen(a)",
    ]);
}
