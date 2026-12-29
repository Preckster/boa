// The cases of `odd_prototypes.rs`. They run in other engines, too.
function outcome(f) {
    try {
        return String(f());
    } catch (e) {
        return e instanceof Error ? e.constructor.name : `no Error: ${e}`;
    }
}

// The names of the cases whose outcome is another than `right`.
function wrong(cases, right) {
    return Object.keys(cases)
        .map((name) => [name, outcome(cases[name])])
        .filter(([, found]) => found !== right)
        .map(([name, found]) => `${name}: ${found}`)
        .join('; ');
}

// Classes whose prototype is no constructor any more.
const without = () => class extends Object {};
const straight = () => class extends Object { constructor() { super(); } };
const spread = () => class extends Object { constructor(...all) { super(...all); } };
function cut(C, prototype = null) {
    Object.setPrototypeOf(C, prototype);
    return C;
}

const noParent = {
    without: () => new (cut(without()))(),
    withArguments: () => new (cut(without()))(1, 2, 3),
    straight: () => new (cut(straight()))(),
    spread: () => new (cut(spread()))(1, 2),
    anObject: () => new (cut(without(), {}))(),
    anArrow: () => new (cut(without(), () => 1))(),
    aProxyOfAnObject: () => new (cut(without(), new Proxy({}, {})))(),
    construct: () => Reflect.construct(cut(without()), []),
    constructFor: () => Reflect.construct(cut(without()), [], Array),
    aClassBelow: () => new (class extends cut(without()) {})(),
    bound: () => new (cut(without()).bind(null))(),
    proxy: () => new (new Proxy(cut(without()), {}))(),
    extendsNull: () => new (class extends null {})(),
    superRead: () => cut({ f() { return super.x; } }).f(),
    superReadByKey: () => cut({ f() { return super['x' + 1]; } }).f(),
    superCall: () => cut({ f() { return super.x(); } }).f(),
    superWrite: () => cut({ f() { super.x = 1; } }).f(),
};

const otherParent = {
    aClass: () => new (cut(without(), class { constructor() { this.x = 5; } }))().x,
    aProxy: () => new (cut(without(), new Proxy(class { constructor() { this.x = 5; } }, {})))().x,
    onlyNewTarget: () => typeof Reflect.construct(Object, [], cut(without())) === 'object' && 5,
    putBack: () => {
        const C = cut(without());
        try { new C(); } catch {}
        cut(C, Object);
        return new C() instanceof C && 5;
    },
    noFieldIsMade: () => {
        let made = 5;
        class C extends Object { x = made++; }
        cut(C);
        try { new C(); } catch {}
        return made;
    },
};

function goesOn(f, kind) {
    let caught = 0;
    let after = 0;
    for (let i = 0; i < 20; i++) {
        try { f(); } catch (e) { caught += e instanceof kind; } finally { after++; }
    }
    return `${caught} ${after}`;
}

// Chains of prototypes that come back to where they began.
const circles = {
    object() {
        const object = {};
        Object.setPrototypeOf(object, new Proxy(object, {}));
        return object;
    },
    proxy() {
        return Object.getPrototypeOf(circles.object());
    },
    below() {
        return Object.create(Object.create(circles.object()));
    },
    ofTwo() {
        const a = {};
        const b = Object.create(new Proxy(a, {}));
        Object.setPrototypeOf(a, new Proxy(b, {}));
        return a;
    },
    array() {
        const array = [];
        Object.setPrototypeOf(array, new Proxy(array, {}));
        return array;
    },
    aFunction() {
        const f = function () {};
        Object.setPrototypeOf(f, new Proxy(f, {}));
        return f;
    },
};

// Chains that only `[[GetPrototypeOf]]` finds endless.
const endless = {
    itself() {
        const proxy = new Proxy({}, { getPrototypeOf: () => proxy });
        return proxy;
    },
    alwaysNew() {
        const make = () => new Proxy({}, { getPrototypeOf: make });
        return make();
    },
};

const walks = {
    instanceOf: (c) => c instanceof Map,
    hasInstance: (c) => Function.prototype[Symbol.hasInstance].call(Map, c),
    isPrototypeOf: (c) => Map.prototype.isPrototypeOf(c),
    lookupGetter: (c) => Object.prototype.__lookupGetter__.call(c, 'nothing'),
    lookupSetter: (c) => Object.prototype.__lookupSetter__.call(c, 'nothing'),
    forIn: (c) => { for (const key in c); },
};

const lookUps = {
    read: (c) => c.nothing,
    readText: (c) => c['noth' + 'ing'],
    readIndex: (c) => c[77],
    readSymbol: (c) => c[Symbol.split],
    call: (c) => c.nothing(),
    isIn: (c) => 'nothing' in c,
    indexIsIn: (c) => 77 in c,
    write: (c) => { c.nothing = 1; },
    writeIndex: (c) => { c[77] = 1; },
    get: (c) => Reflect.get(c, 'nothing'),
    has: (c) => Reflect.has(c, 'nothing'),
    set: (c) => Reflect.set(c, 'nothing', 1),
    superRead: (c) => cut({ f() { return super.nothing; } }, c).f(),
    superWrite: (c) => cut({ f() { super.nothing = 1; } }, c).f(),
    inWith: (c) => new Function('c', 'with (c) { return nothing; }')(c),
    ofNewObject: (c) => {
        function F() {}
        F.prototype = c;
        return Reflect.construct(Object, [], F).nothing;
    },
};

function over(chains, ways) {
    const cases = {};
    for (const chain of Object.keys(chains)) {
        for (const way of Object.keys(ways)) {
            cases[`${chain}, ${way}`] = () => ways[way](chains[chain]());
        }
    }
    return cases;
}

// `count` times two objects, a proxy and what inherits from it, above `Object.prototype`.
function proxies(count) {
    let object = {};
    for (let i = 0; i < count; i++) object = Object.create(new Proxy(object, {}));
    return object;
}

function ordinary(count) {
    let object = {};
    for (let i = 0; i < count; i++) object = Object.create(object);
    return object;
}
