// Programs for `kinds_in_caches.rs`; `SEED` is replaced by a number. The value is a list of all that was seen.
let state = SEED * 2654435 + 1;
const below = n => { state = Math.imul(state ^ (state >>> 15), 0x2c1b3c6d) + 0x9e3779b9 | 0; return ((state ^ (state >>> 13)) >>> 0) % n; };
const one = list => list[below(list.length)];
const log = [];
const see = v => typeof v === 'function' ? 'f' : typeof v === 'object' && v !== null ? 'o' : typeof v === 'string' ? "'" + v + "'" : String(v);
const attempt = f => { try { return see(f()); } catch (e) { return e.constructor.name; } };
// An object that the built-in `C` makes, with the prototype `p`.
const made = (C, args, p) => { const T = function () {}; T.prototype = p; return Reflect.construct(C, args, T); };
const kinds = {
    plain: p => Object.create(p),
    lengthy: p => Object.defineProperty(Object.create(p), 'length', { value: 7, writable: true }),
    fixed: p => Object.defineProperty(Object.create(p), 'length', { value: 7 }),
    array: p => made(Array, [1, 2, 3], p),
    typed: p => made(Uint8Array, [2], p),
    string: p => made(String, ['abc'], p),
    mapped: p => Object.setPrototypeOf((function (a) { return arguments; })(1, 2), p),
    callable: p => Object.setPrototypeOf(a => a, p),
    proxy: p => new Proxy(Object.create(p), {}),
    asked: p => new Proxy(Object.create(p), {
        get(t, k) { log.push('get ' + String(k)); return 'trap'; },
        set(t, k, v) { log.push('set ' + String(k)); return true; },
        has(t, k) { log.push('has ' + String(k)); return true; },
        deleteProperty(t, k) { log.push('delete ' + String(k)); return true; },
    }),
    revoked: p => { const r = Proxy.revocable(Object.create(p), {}); r.revoke(); return r.proxy; },
};
const places = {
    read: n => 'return o.' + n,
    write: n => 'o.' + n + ' = v; return "done"',
    strict: n => '"use strict"; o.' + n + ' = v; return "done"',
    call: n => 'return o.' + n + '()',
    has: n => 'return "' + n + '" in o',
    remove: n => 'return delete o.' + n,
};
for (let round = 0; round < 60; round++) {
    const name = one(['x', 'length', 'length', 'Infinity', 'NaN', 'toString']);
    const p = one([
        () => null,
        () => Object.prototype,
        () => ({}),
        () => ({ [name]: 'inherited' }),
        () => ({ get [name]() { return 'got'; }, set [name](v) { log.push('setter ' + see(v)); } }),
        () => ({ [name]() { return 'called'; } }),
        () => Object.defineProperty({}, name, { value: 'fixed' }),
    ])();
    // Few kinds, or the place gives its cache up.
    const chosen = [one(Object.keys(kinds)), one(Object.keys(kinds)), one(['plain', 'lengthy'])];
    const kind = one(Object.keys(places));
    const place = new Function('o', 'v', places[kind](name));
    log.push('\n' + round + ' ' + kind + ' ' + name);
    let last = one(chosen);
    for (let turn = 0; turn < 10; turn++) {
        // The same kind twice or more: the first one makes the entry.
        if (below(3) === 0) last = one(chosen);
        // `null` as a `prototype` gives the built-in's own.
        const o = p === null ? Object.setPrototypeOf(kinds[last === 'revoked' ? 'proxy' : last](null), null) : kinds[last](p);
        const v = one([1, 0, 5, 'v', -1]);
        log.push(last + ' ' + attempt(() => place(o, v)) + ' ' + attempt(() => o.length) + ' ' +
            attempt(() => Reflect.ownKeys(o).map(String).join()) + ' ' + attempt(() => o[name]));
    }
}
log.join(' | ');
