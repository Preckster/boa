// The sweep of `tests/borrows.rs`: every built-in, with arguments that read and write the objects
// that it works on. `sweep(skip)` returns the number of calls; `__mark` says which one is running.

// One object of each kind. A constructor without one here makes the sweep fail.
const receivers = {
    Object: () => ({ a: 1 }),
    Function: () => function f() {},
    BoundFunction: () => function f() {}.bind(null),
    Class: () => class A {},
    Array: () => [1, 2],
    ArrayLike: () => ({
        get length() { poke(); return 2; },
        get 0() { poke(); return 1; },
        get 1() { poke(); return 2; },
    }),
    ArrayWithGetter: () => Object.defineProperty([1, 2], 0, { get() { poke(); return 1; } }),
    Boolean: () => new Boolean(true),
    Number: () => new Number(1),
    BigInt: () => Object(1n),
    String: () => new String('ab'),
    Symbol: () => Object(Symbol('s')),
    Date: () => new Date(0),
    RegExp: () => /a/g,
    Error: () => new Error('m'),
    AggregateError: () => new AggregateError([], 'm'),
    EvalError: () => new EvalError('m'),
    RangeError: () => new RangeError('m'),
    ReferenceError: () => new ReferenceError('m'),
    SyntaxError: () => new SyntaxError('m'),
    TypeError: () => new TypeError('m'),
    URIError: () => new URIError('m'),
    SuppressedError: () => new SuppressedError(1, 2, 'm'),
    DisposableStack: () => { const s = new DisposableStack(); s.defer(poke); return s; },
    AsyncDisposableStack: () => { const s = new AsyncDisposableStack(); s.defer(poke); return s; },
    Map: () => new Map([[1, 2]]),
    Set: () => new Set([1, 2]),
    WeakMap: () => new WeakMap(),
    WeakSet: () => new WeakSet(),
    WeakRef: () => new WeakRef({}),
    FinalizationRegistry: () => new FinalizationRegistry(() => {}),
    ArrayBuffer: () => new ArrayBuffer(8, { maxByteLength: 16 }),
    SharedArrayBuffer: () => new SharedArrayBuffer(8, { maxByteLength: 16 }),
    DataView: () => new DataView(new ArrayBuffer(8)),
    Promise: () => Promise.resolve(1),
    Iterator: () => Iterator.from({ next() { poke(); return { done: true }; } }),
    ArrayIterator: () => [1, 2].values(),
    ArrayLikeIterator: () => Array.prototype.entries.call(receivers.ArrayLike()),
    MapIterator: () => new Map([[1, 2]]).entries(),
    SetIterator: () => new Set([1]).values(),
    StringIterator: () => 'ab'[Symbol.iterator](),
    RegExpStringIterator: () => 'aa'.matchAll(/a/g),
    IteratorHelper: () => [1, 2].values().map((x) => { poke(); return x; }),
    Generator: () => (function* () { poke(); yield 1; poke(); })(),
    AsyncGenerator: () => (async function* () { poke(); yield 1; })(),
    GeneratorFunction: () => function* () {},
    AsyncFunction: () => async function () {},
    AsyncGeneratorFunction: () => async function* () {},
};
for (const name of ['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array',
    'Int32Array', 'Uint32Array', 'Float16Array', 'Float32Array', 'Float64Array']) {
    if (globalThis[name]) receivers[name] = () => new globalThis[name]([1, 2]);
}
for (const name of ['BigInt64Array', 'BigUint64Array']) {
    receivers[name] = () => new globalThis[name]([1n, 2n]);
}
if (globalThis.Intl) {
    for (const name of ['Collator', 'DateTimeFormat', 'ListFormat', 'NumberFormat',
        'PluralRules', 'RelativeTimeFormat', 'Segmenter', 'DisplayNames', 'DurationFormat']) {
        const C = Intl[name];
        if (C) receivers['Intl.' + name] = () => new C('en', { type: name === 'DisplayNames' ? 'region' : undefined });
    }
    receivers['Intl.Locale'] = () => new Intl.Locale('en-US');
    receivers.Segments = () => new Intl.Segmenter('en').segment('a b');
    receivers.SegmentIterator = () => new Intl.Segmenter('en').segment('a b')[Symbol.iterator]();
    // The functions that the getters `format` and `compare` return.
    receivers.BoundFormat = () => new Intl.NumberFormat('en').format;
}

// What a conversion does: it writes to and reads every object of the call, and calls the method
// once more.
let targets = [];
let again = null;
let poking = false;
function poke() {
    if (poking) return;
    poking = true;
    for (const object of targets) {
        try { object.poked = 1; } catch {}
        try { object.poked; delete object.poked; } catch {}
    }
    if (again) {
        try { again(); } catch {}
    }
    poking = false;
}

const durationUnit = /^(years|months|weeks|days|hours|minutes|seconds)$/;

// A value that is an object with every conversion, protocol and property a built-in may ask for.
function hostile(primitive, callable) {
    const target = callable ? function () {} : {};
    const value = new Proxy(target, {
        get(_, key) {
            poke();
            if (key === Symbol.toPrimitive) return () => { poke(); return primitive; };
            if (key === Symbol.iterator) {
                return function* () { poke(); yield primitive; poke(); };
            }
            if (key === 'length' || key === 'size') return 1;
            if (key === 'prototype') return Object.prototype;
            if (key === 'has') return () => { poke(); return true; };
            if (key === 'keys') {
                return () => ({ next() { poke(); return { done: true }; } });
            }
            if (key === 'flags') return 'g';
            if (key === 'source') return 'a';
            if (key === '0') return primitive;
            if (typeof key === 'string' && durationUnit.test(key)) return 1;
            return undefined;
        },
        apply() { poke(); return primitive; },
        construct() { poke(); return {}; },
    });
    return value;
}

// The argument lists: all hostile, and one hostile after arguments that pass the earlier checks.
function argumentLists(object) {
    const lists = [];
    for (const primitive of [0, 1, 'a', 'day', 1n]) {
        for (const callable of [true, false]) {
            const h = () => hostile(primitive, callable);
            lists.push([h(), h(), h(), h()]);
        }
    }
    for (const plain of [0, 'day', object]) {
        for (const primitive of [0, 'day', 1n]) {
            const h = () => hostile(primitive, false);
            lists.push([plain, h(), h(), h()], [plain, plain, h(), h()]);
        }
    }
    return lists;
}

function sweep(skip) {
    let calls = 0;
    const call = (label, objects, run, repeat) => {
        if (skip.has(label)) return;
        __mark(label);
        targets = objects;
        again = repeat ? run : null;
        try { run(); } catch {}
        targets = [];
        again = null;
        calls++;
    };
    // The species of the object, asked for by the methods that make a new one.
    const hook = (object) => {
        try {
            const original = object.constructor;
            Object.defineProperty(object, 'constructor', {
                get() { poke(); return original; },
                configurable: true,
            });
        } catch {}
        return object;
    };

    const covered = new Set();
    for (const [kind, make] of Object.entries(receivers)) {
        const seen = new Set();
        for (let proto = make(); proto !== null; proto = Object.getPrototypeOf(proto)) {
            covered.add(proto);
            for (const key of Reflect.ownKeys(proto)) {
                if (seen.has(key)) continue;
                seen.add(key);
                const descriptor = Reflect.getOwnPropertyDescriptor(proto, key);
                const label = `${kind}.${String(key)}`;
                if (descriptor.get) {
                    // Getters such as `format` return functions: call what they return too.
                    const object = hook(make());
                    let result;
                    call(`get ${label}`, [object], () => { result = descriptor.get.call(object); }, true);
                    if (typeof result === 'function') {
                        for (const args of argumentLists(object)) {
                            call(`${label}()`, [object, result], () => result(...args), true);
                        }
                    }
                }
                const method = descriptor.set ?? descriptor.value;
                if (typeof method !== 'function' || key === 'constructor') continue;
                for (const args of argumentLists(make())) {
                    const object = hook(make());
                    call(label, [object], () => method.apply(object, args), true);
                }
            }
        }
    }

    // Every constructor and namespace that the global object leads to.
    const namespaces = [['globalThis', globalThis]];
    for (const name of Reflect.ownKeys(globalThis)) {
        const value = globalThis[name];
        if (value === globalThis || Object.values(receivers).includes(value)) continue;
        if (name === '__mark' || name === 'sweep' || name === 'poke') continue;
        if ((typeof value === 'function' || typeof value === 'object') && value !== null
            && /^[A-Z]/.test(String(name))) {
            namespaces.push([String(name), value]);
        }
    }
    namespaces.push(['TypedArray', Object.getPrototypeOf(Int8Array)]);
    if (globalThis.Intl) {
        for (const name of Object.getOwnPropertyNames(Intl)) {
            if (typeof Intl[name] === 'function') namespaces.push([`Intl.${name}`, Intl[name]]);
        }
    }

    const instances = ['Object', 'Array', 'Int32Array', 'BigInt64Array', 'ArrayBuffer',
        'SharedArrayBuffer', 'Function'];
    for (const [name, namespace] of namespaces) {
        if (typeof namespace === 'function' && typeof namespace.prototype === 'object'
            && !covered.has(namespace.prototype)) {
            throw new Error(`${name} has no object in \`receivers\``);
        }
        const functions = Reflect.ownKeys(namespace)
            .map((key) => [key, Reflect.getOwnPropertyDescriptor(namespace, key).value])
            .filter(([key, value]) => typeof value === 'function'
                && (namespace !== globalThis || /^[a-z]/.test(String(key))))
            // `Atomics.wait` blocks for as long as its arguments say.
            .filter(([key]) => !(name === 'Atomics' && key === 'wait'))
            .filter(([key]) => !['sweep', 'poke', 'hostile', 'argumentLists'].includes(key));
        for (const [key, method] of functions) {
            const label = `${name}.${String(key)}`;
            for (const args of argumentLists(namespace)) {
                call(label, [namespace], () => method.apply(namespace, args), true);
            }
            for (const kind of instances) {
                for (const primitive of [0, 1, 'a']) {
                    const object = hook(receivers[kind]());
                    const h = () => hostile(primitive, false);
                    call(label, [object], () => method.call(namespace, object, h(), h(), h()), true);
                }
            }
        }
        if (typeof namespace !== 'function') continue;
        for (const args of argumentLists(namespace)) {
            call(`new ${name}`, [namespace], () => new namespace(...args), false);
            call(`${name}()`, [namespace], () => namespace(...args), false);
            const newTarget = hostile(0, true);
            call(`construct ${name}`, [namespace, newTarget],
                () => Reflect.construct(namespace, args, newTarget), false);
        }
        for (const kind of instances) {
            const object = hook(receivers[kind]());
            const h = () => hostile(1, false);
            call(`new ${name}`, [object], () => new namespace(object, h(), h()), false);
        }
    }
    return calls;
}
