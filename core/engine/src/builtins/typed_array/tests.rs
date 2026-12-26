use crate::{JsNativeErrorKind, TestAction, js_string, run_test_actions};

#[test]
fn uint8array_constructor_length() {
    run_test_actions([
        TestAction::run("let a = new Uint8Array(4);"),
        TestAction::assert_eq("a.length", 4),
        TestAction::assert_eq("a.byteLength", 4),
    ]);
}

#[test]
fn uint8array_constructor_from_array() {
    run_test_actions([
        TestAction::run("let a = new Uint8Array([1, 2, 3]);"),
        TestAction::assert_eq("a.length", 3),
        TestAction::assert_eq("a[1]", 2),
    ]);
}

#[test]
fn uint8array_constructor_from_array_buffer() {
    run_test_actions([
        TestAction::run("let buffer = new ArrayBuffer(4); let a = new Uint8Array(buffer);"),
        TestAction::assert_eq("a.length", 4),
    ]);
}

#[test]
fn uint8array_read_write_semantics() {
    run_test_actions([
        TestAction::run("let a = new Uint8Array(2); a[0] = 42;"),
        TestAction::assert_eq("a[0]", 42),
    ]);
}

#[test]
fn uint8array_out_of_bounds_behavior() {
    run_test_actions([
        TestAction::run("let a = new Uint8Array(2);"),
        TestAction::assert("a[10] === undefined"),
        TestAction::run("a[10] = 5;"),
        TestAction::assert_eq("a.length", 2),
    ]);
}

#[test]
fn uint8array_numeric_coercion() {
    run_test_actions([
        TestAction::run("let a = new Uint8Array(1); a[0] = 256;"),
        TestAction::assert_eq("a[0]", 0),
        TestAction::run("a[0] = -1;"),
        TestAction::assert_eq("a[0]", 255),
    ]);
}

#[test]
fn float32array_storage() {
    run_test_actions([
        TestAction::run("let f = new Float32Array(1); f[0] = 1.5;"),
        TestAction::assert_eq("f[0]", 1.5),
    ]);
}

#[test]
fn float32array_nan_behavior() {
    run_test_actions([
        TestAction::run("let f = new Float32Array(1); f[0] = 'hello';"),
        TestAction::assert("Number.isNaN(f[0])"),
    ]);
}

#[test]
fn float32_precision_behavior() {
    run_test_actions([
        TestAction::run("let f = new Float32Array(1); f[0] = 1.337;"),
        TestAction::assert("Math.fround(1.337) === f[0]"),
    ]);
}

#[test]
fn typedarray_prototype_set() {
    run_test_actions([
        TestAction::run("let a = new Uint8Array(4); a.set([1, 2], 1);"),
        TestAction::assert_eq("a[1]", 1),
        TestAction::assert_eq("a[2]", 2),
    ]);
}

#[test]
fn typedarray_prototype_fill() {
    run_test_actions([
        TestAction::run("let a = new Uint8Array(3); a.fill(7);"),
        TestAction::assert_eq("a[2]", 7),
    ]);
}

#[test]
fn typedarray_prototype_subarray_shared_memory() {
    run_test_actions([
        TestAction::run(
            "
        let a = new Uint8Array([1, 2, 3, 4]);
        let b = a.subarray(1, 3);
        b[0] = 99;
        ",
        ),
        TestAction::assert_eq("a[1]", 99),
        TestAction::assert_eq("b[0]", 99),
    ]);
}

#[test]
fn typedarray_conversion_number() {
    run_test_actions([
        TestAction::run("let a = new Int8Array([1, -1, 127]);"),
        TestAction::run("let b = new Float64Array(a);"),
        TestAction::assert_eq("b.length", 3),
        TestAction::assert_eq("b[0]", 1),
        TestAction::assert_eq("b[1]", -1),
        TestAction::assert_eq("b[2]", 127),
    ]);
}

#[test]
fn typedarray_conversion_bigint() {
    run_test_actions([
        TestAction::run("let a = new BigInt64Array([1n, -1n]);"),
        TestAction::run("let b = new BigUint64Array(a);"),
        TestAction::assert_eq("b.length", 2),
        TestAction::assert("b[0] === 1n"),
        TestAction::assert("b[1] === 0xffffffffffffffffn"),
    ]);
}

#[test]
fn typedarray_conversion_clamped() {
    run_test_actions([
        TestAction::run("let a = new Float64Array([255.5, 256.1, -0.5]);"),
        TestAction::run("let b = new Uint8ClampedArray(a);"),
        TestAction::assert_eq("b[0]", 255),
        TestAction::assert_eq("b[1]", 255),
        TestAction::assert_eq("b[2]", 0),
    ]);
}

#[test]
fn typedarray_conversion_mismatch_throws() {
    run_test_actions([
        TestAction::run("let a = new Int8Array([1]);"),
        TestAction::assert_native_error(
            "new BigInt64Array(a)",
            JsNativeErrorKind::Type,
            "Cannot initialize typed array from different content type",
        ),
        TestAction::run("let b = new BigInt64Array([1n]);"),
        TestAction::assert_native_error(
            "new Int8Array(b)",
            JsNativeErrorKind::Type,
            "Cannot initialize typed array from different content type",
        ),
    ]);
}

#[test]
fn typedarray_exotic_prevent_extensions() {
    // ref: https://github.com/tc39/test262/blob/main/test/staging/built-ins/Object/preventExtensions/preventExtensions-variable-length-typed-arrays.js
    run_test_actions([
        TestAction::run("const gsab = new SharedArrayBuffer(4, { maxByteLength: 8 });"),
        TestAction::run("const fixedLength = new Uint8Array(gsab, 0, 4);"),
        TestAction::run("const fixedLengthWithOffset = new Uint8Array(gsab, 2, 2);"),
        TestAction::run("Object.preventExtensions(fixedLength);"),
        TestAction::run("Object.preventExtensions(fixedLengthWithOffset);"),
        TestAction::assert("!Object.isExtensible(fixedLength)"),
        TestAction::assert("!Object.isExtensible(fixedLengthWithOffset)"),
        TestAction::run("const rab = new ArrayBuffer(4);"),
        TestAction::run("const fixedLength1 = new Uint8Array(rab, 0, 4);"),
        TestAction::run("const fixedLengthWithOffset1 = new Uint8Array(rab, 2, 2);"),
        TestAction::run("Object.preventExtensions(fixedLength1);"),
        TestAction::run("Object.preventExtensions(fixedLengthWithOffset1);"),
        TestAction::assert("!Object.isExtensible(fixedLength1)"),
        TestAction::assert("!Object.isExtensible(fixedLengthWithOffset1)"),
    ]);
}

/// Reads and writes of elements in the loop of the machine give what `Reflect.get` and `Reflect.set` give, which go
/// the long way.
#[test]
fn elements_in_the_loop_and_by_reflect() {
    run_test_actions([
        TestAction::run(
            r"
            const kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array,
                           Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array];
            if (typeof Float16Array === 'function') kinds.push(Float16Array);
            const values = [0, -0, 1, -1, 0.5, 1.5, 2.5, 126.5, 127, 128, 254.5, 254.6, 255, 255.5, 256, -128, -129,
                            32767, 32768, 65535, 65536, 2147483647, 2147483648, 4294967295, 4294967296, -2147483648,
                            -2147483649, 1e10, 2 ** 53, 2 ** 63, 2 ** 64, 2 ** 64 + 2 ** 12, -(2 ** 70), 1e300,
                            3.4e38, 3.5e38, 1e-46, 0.1, NaN, Infinity, -Infinity, 5n, -5n, 2n ** 64n + 3n, '7', ' 8 ',
                            'x', '', true, false, null, undefined, Symbol(), {}, [], [9], { valueOf() { return 77; } },
                            { valueOf() { throw new RangeError('no'); } }];
            const keys = [0, 1, 2, 3, 4, 5, -1, -0, 1.5, 2.0, 1e9, 4294967295, 4294967296, NaN, Infinity,
                          '1', '-0', '-1', '1.5', '01', '3', 'NaN', 'Infinity', '+1', '1e1'];
            const get = (a, k) => a[k];
            const set = (a, k, v) => { 'use strict'; a[k] = v; };
            const attempt = f => { try { return f(); } catch (e) { return e.constructor.name; } };
            const same = (x, y) => Object.is(x, y);
            const bytes = a => String(new Uint8Array(a.buffer));
            const wrong = [];
            const compare = (make, name) => {
                for (const key of keys) for (const value of values) {
                    const short = make(), long = make();
                    const one = attempt(() => set(short, key, value));
                    const two = attempt(() => { Reflect.set(long, key, value); });
                    if (!same(one, two) || bytes(short) !== bytes(long)) wrong.push([name, 'set', key, String(value)]);
                    if (!same(attempt(() => get(short, key)), attempt(() => Reflect.get(short, key))))
                        wrong.push([name, 'get', key, String(value)]);
                }
            };
            for (const Kind of kinds) {
                const size = Kind.BYTES_PER_ELEMENT;
                compare(() => new Kind(4), Kind.name);
                compare(() => new Kind(new ArrayBuffer(size * 6), size, 4), Kind.name + ' in the middle');
                compare(() => new Kind(new SharedArrayBuffer(size * 4)), Kind.name + ' shared');
                compare(() => new Kind(new ArrayBuffer(size * 4, { maxByteLength: size * 8 })), Kind.name + ' resizable');
            }
            ",
        ),
        TestAction::assert_eq("wrong.slice(0, 5).join('; ')", js_string!("")),
    ]);
}

/// The bounds are those of the buffer at the time of the access.
#[test]
fn elements_of_a_buffer_that_changes() {
    run_test_actions([
        TestAction::run(
            r"
            const get = (a, k) => a[k];
            const set = (a, k, v) => { a[k] = v; };
            const size = a => a.length;
            const seen = [];
            const look = (...arrays) => { for (const a of arrays) seen.push([size(a), get(a, 0), get(a, 1), get(a, 3)].join()); };
            ",
        ),
        // Shorter, longer again: a fixed view is out of bounds as a whole, one that follows is not.
        TestAction::run(
            r"
            const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
            const fixed = new Uint16Array(buffer, 0, 4), follows = new Uint16Array(buffer), behind = new Uint16Array(buffer, 4);
            for (let i = 0; i < 4; i++) set(fixed, i, i + 1);
            look(fixed, follows, behind);
            buffer.resize(5); look(fixed, follows, behind);
            set(fixed, 0, 9); set(behind, 0, 9); set(follows, 0, 8);
            buffer.resize(2); look(fixed, follows, behind);
            buffer.resize(16); look(fixed, follows, behind);
            ",
        ),
        TestAction::assert_eq(
            "seen.join(' | ')",
            js_string!(
                "4,1,2,4 | 4,1,2,4 | 2,3,4, | 0,,, | 2,1,2, | 0,,, | 0,,, | 1,8,, | 0,,, | \
                 4,8,0,0 | 8,8,0,0 | 6,0,0,0"
            ),
        ),
        // Detached: nothing is read or written, and the conversion of the value still runs.
        TestAction::run(
            r"
            const gone = new Uint8Array(4); set(gone, 0, 1); structure = gone.buffer.transfer(); seen.length = 0;
            let ran = 0; set(gone, 0, 5); set(gone, 0, { valueOf() { ran++; return 1; } }); look(gone);
            ",
        ),
        TestAction::assert_eq("seen.join() + ran", js_string!("0,,,1")),
        // The conversion of a value detaches the buffer it is written to.
        TestAction::run(
            r"
            const own = new Uint8Array(4);
            set(own, 0, { valueOf() { own.buffer.transfer(); return 1; } });
            ",
        ),
        TestAction::assert_eq("size(own)", 0),
        TestAction::assert("get(own, 0) === undefined"),
    ]);
}

/// The elements have no part in the prototypes; the names do.
#[test]
fn elements_names_and_prototypes() {
    run_test_actions([
        TestAction::run(
            r"
            const get = (a, k) => a[k];
            const set = (a, k, v) => { a[k] = v; };
            const a = new Uint8Array([10, 20, 30]);
            Object.prototype[7] = 'seven'; Object.prototype[1.5] = 'x'; Object.prototype['-0'] = 'y';
            Object.prototype.Infinity = 'z'; Object.prototype.INF = 'name'; Object.prototype.N = 'n';
            const inherits = Object.create(a);
            ",
        ),
        TestAction::assert(
            "get(a, 7) === undefined && a[1.5] === undefined && a['-0'] === undefined",
        ),
        TestAction::assert("a.Infinity === undefined && a.INF === 'name' && a.N === 'n'"),
        TestAction::assert(
            "get([], 7) === 'seven' && get(inherits, 1) === 20 && get(inherits, 7) === undefined",
        ),
        TestAction::run("set(inherits, 1, 99); set(inherits, 7, 1);"),
        TestAction::assert("a[1] === 20 && Object.keys(inherits).join() === '1'"),
        TestAction::run(
            "a.name = 'n'; class Sub extends Uint8Array { read(i) { return super[i]; } put(i, v) { super[i] = v; } }",
        ),
        TestAction::run("const sub = new Sub([1, 2, 3]); sub.put(1, 5);"),
        TestAction::assert("a.name === 'n' && sub.read(1) === undefined"),
        TestAction::assert("sub[1] === 5 && sub.length === 3"),
        // `super` is a typed array with elements: a valid index is written to the receiver.
        TestAction::run(
            "const above = new Uint8Array([1, 2]); \
             const o = { __proto__: above, read(i) { return super[i]; }, put(i, v) { super[i] = v; } }; \
             for (let i = 0; i < 3; i++) o.put(0, 9 + i);",
        ),
        TestAction::assert(
            "above[0] === 1 && o[0] === 11 && o.read(0) === 1 && o.read(5) === undefined",
        ),
        TestAction::run(
            "delete Object.prototype[7]; delete Object.prototype[1.5]; delete Object.prototype['-0']; \
             delete Object.prototype.Infinity; delete Object.prototype.INF; delete Object.prototype.N;",
        ),
    ]);
}

/// `length` is a getter two prototypes up: what stands in its way counts, also after it was found often.
#[test]
fn the_length_and_what_hides_it() {
    run_test_actions([
        TestAction::run(
            r"
            const size = a => a.length;
            const often = a => { let n; for (let i = 0; i < 5; i++) n = size(a); return n; };
            const a = new Uint8Array(3), b = new Uint8Array(4), c = new Float32Array(5);
            const log = [often(a), often(b), often(c)];
            Object.defineProperty(a, 'length', { value: 'own' }); log.push(often(a), often(b));
            Object.defineProperty(Uint8Array.prototype, 'length', { value: 'kind', configurable: true });
            log.push(often(a), often(b), often(c));
            delete Uint8Array.prototype.length; log.push(often(b));
            const All = Object.getPrototypeOf(Uint8Array.prototype), old = Object.getOwnPropertyDescriptor(All, 'length');
            Object.defineProperty(All, 'length', { get() { return 'getter ' + (this === b || this === c); } });
            log.push(often(b), often(c));
            Object.defineProperty(All, 'length', old); log.push(often(b));
            Object.setPrototypeOf(b, { __proto__: null, length: 'other' }); log.push(often(b), often(c));
            class Sub extends Uint8Array { get length() { return super.length + 100; } }
            log.push(often(new Sub(2)));
            ",
        ),
        TestAction::assert_eq(
            "log.join()",
            js_string!("3,4,5,own,4,own,kind,5,4,getter true,getter true,4,other,5,102"),
        ),
        TestAction::assert_native_error(
            "size(Uint8Array.prototype)",
            JsNativeErrorKind::Type,
            "`this` is not a typed array object",
        ),
    ]);
}

/// Elements that are stored as integers beside ones that are stored as doubles.
#[test]
fn sort_and_search_elements_of_both_forms() {
    run_test_actions([
        TestAction::assert_eq(
            "[Uint32Array, Float32Array, Float64Array].map(K => { \
                 const a = K.of(4294967040, 1, 2147483648, 0, 2147483520, 7); \
                 return [a.toSorted(), a.toSorted((x, y) => y - x), a.sort()].join('/'); }).join('|')",
            js_string!(
                "0,1,7,2147483520,2147483648,4294967040/4294967040,2147483648,2147483520,7,1,0/\
                 0,1,7,2147483520,2147483648,4294967040|\
                 0,1,7,2147483520,2147483648,4294967040/4294967040,2147483648,2147483520,7,1,0/\
                 0,1,7,2147483520,2147483648,4294967040|\
                 0,1,7,2147483520,2147483648,4294967040/4294967040,2147483648,2147483520,7,1,0/\
                 0,1,7,2147483520,2147483648,4294967040"
            ),
        ),
        // Every order of four, so that each element stands on either side of a comparison.
        TestAction::assert(
            "const all = a => a.length < 2 ? [a] : \
                 a.flatMap((x, i) => all([...a.slice(0, i), ...a.slice(i + 1)]).map(rest => [x, ...rest])); \
             all([0, 7, 2147483648, 4294967040]).every(order => [Uint32Array, Float32Array, Float64Array] \
                 .every(K => K.from(order).sort().join() === '0,7,2147483648,4294967040'))",
        ),
        TestAction::assert_eq(
            "Float64Array.of(3, NaN, -0, 0, 1.5, -Infinity, NaN).sort().join()",
            js_string!("-Infinity,0,0,1.5,3,NaN,NaN"),
        ),
        TestAction::assert(
            "const u = Uint32Array.of(5, 4000000000); u.includes(4e9) && u.indexOf(5) === 0 && \
             u.lastIndexOf(4000000000) === 1 && new Set(u).has(4e9) && new Map([[5, 1]]).get(u[0]) === 1",
        ),
    ]);
}

/// An element that is stored as an integer calculates like the same number that is stored as a double.
#[test]
fn arithmetic_with_elements_of_both_forms() {
    run_test_actions([
        TestAction::run(
            r"
            const numbers = [0, 1, -1, 2, -2, 3, -5, 7, 15, 31, 32, 33, 254, 255, 46341, 65535, 65536, 2147483646,
                             2147483647, -2147483647, -2147483648];
            const two = {
                '+': (x, y) => x + y, '-': (x, y) => x - y, '*': (x, y) => x * y, '/': (x, y) => x / y,
                '%': (x, y) => x % y, '**': (x, y) => x ** y, '&': (x, y) => x & y, '|': (x, y) => x | y,
                '^': (x, y) => x ^ y, '<<': (x, y) => x << y, '>>': (x, y) => x >> y, '>>>': (x, y) => x >>> y,
                '<': (x, y) => x < y, '<=': (x, y) => x <= y, '>': (x, y) => x > y, '>=': (x, y) => x >= y,
                '==': (x, y) => x == y, '===': (x, y) => x === y, 'is': (x, y) => Object.is(x, y),
                'min': (x, y) => Math.min(x, y), 'max': (x, y) => Math.max(x, y), 'pow': (x, y) => Math.pow(x, y),
                'imul': (x, y) => Math.imul(x, y), 'atan2': (x, y) => Math.atan2(x, y),
            };
            const one = {
                '-x': x => -x, '+x': x => +x, '~x': x => ~x, '!x': x => !x, 'x++': x => { x++; return x; },
                'x--': x => { x--; return x; }, 'abs': x => Math.abs(x), 'sign': x => Math.sign(x),
                'text': x => String(x), 'fixed': x => x.toFixed(2), 'hex': x => x.toString(16),
                'json': x => JSON.stringify(x), 'round': x => Math.round(x), 'clz': x => Math.clz32(x),
            };
            const ints = Int32Array.from(numbers), doubles = Float64Array.from(numbers), wrong = [];
            const same = (name, a, b, x, y) => { if (!Object.is(a, b)) wrong.push([name, x, y, a, b].join(' ')); };
            for (let i = 0; i < numbers.length; i++) {
                for (const name in one) same(name, one[name](ints[i]), one[name](doubles[i]), numbers[i]);
                for (let j = 0; j < numbers.length; j++) for (const name in two) {
                    const expected = two[name](doubles[i], doubles[j]);
                    same(name, two[name](ints[i], ints[j]), expected, numbers[i], numbers[j]);
                    same(name, two[name](ints[i], doubles[j]), expected, numbers[i], numbers[j]);
                    same(name, two[name](doubles[i], ints[j]), expected, numbers[i], numbers[j]);
                }
            }
            ",
        ),
        TestAction::assert_eq("wrong.slice(0, 5).join('; ')", js_string!("")),
        // The values themselves, in case both forms are wrong.
        TestAction::assert("Object.is(ints[20] % ints[2], -0) && Object.is(ints[0] / ints[6], -0)"),
        TestAction::assert("-ints[20] === 2147483648 && ints[20] / ints[2] === 2147483648"),
        TestAction::assert("ints[12] ** ints[8] === 1.181695956028124e+36"),
    ]);
}

/// The integer kinds take the lowest bits also of a number above 2^63.
#[test]
fn integers_of_very_large_numbers() {
    run_test_actions([TestAction::assert_eq(
        "[Int8Array, Uint8Array, Int16Array, Uint16Array, Int32Array, Uint32Array] \
             .map(K => [2 ** 63, 2 ** 64, 2 ** 80, -(2 ** 70), 1e300].map(n => K.of(n)[0]).join()).join('|')",
        js_string!("0,0,0,0,0|0,0,0,0,0|0,0,0,0,0|0,0,0,0,0|0,0,0,0,0|0,0,0,0,0"),
    )]);
}
