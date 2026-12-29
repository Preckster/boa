// The classes of `derived_return.rs`. They run in other engines, too.
class Parent {
    constructor() {
        this.x = 1;
    }
}

function outcome(f) {
    try {
        f();
    } catch (e) {
        return e.constructor === TypeError ? 'TypeError' : `another ${e.constructor.name}`;
    }
    return 'no error';
}

const values = [0, 1, NaN, '', 'text', null, true, false, Symbol('s'), 10n];

// Derived constructors that return `v`.
const ways = {
    straight: (v) => class extends Parent { constructor() { super(); return v; } },
    afterReadingThis: (v) => class extends Parent {
        constructor() { super(); this.y = 2; return v; }
    },
    withoutSuper: (v) => class extends Parent { constructor() { return v; } },
    ofNull: (v) => class extends null { constructor() { return v; } },
    ownCatch: (v) => class extends Parent {
        constructor() { super(); try { return v; } catch { return {}; } }
    },
    throughFinally: (v) => class extends Parent {
        constructor() { super(); try { return v; } finally { this.y = 2; } }
    },
    throughCatchAndFinally: (v) => class extends Parent {
        constructor() {
            super();
            try {
                try { return v; } catch { return {}; } finally { this.y = 2; }
            } catch { return {}; }
        }
    },
    fromFinally: (v) => class extends Parent {
        constructor() { super(); try { return {}; } finally { return v; } }
    },
    fromALoop: (v) => class extends Parent {
        constructor() { super(); for (const one of [1, 2]) { return v; } }
    },
    thisInAnArrow: (v) => class extends Parent {
        constructor() { const f = () => this; super(); f(); return v; }
    },
    superInAnArrow: (v) => class extends Parent {
        constructor() { (() => super())(); return v; }
    },
    ofADerivedOne: (v) => class extends (class extends Parent {}) {
        constructor() { super(); return v; }
    },
};

// The names of what does not do as it should.
function wrongWays() {
    const wrong = [];
    for (const [name, way] of Object.entries(ways)) {
        for (const value of values) {
            const got = outcome(() => new (way(value))());
            if (got !== 'TypeError') wrong.push(`${name} ${String(value)}: ${got}`);
        }
        const object = {};
        if (new (way(object))() !== object) wrong.push(`${name}: the object`);
    }
    return wrong.join();
}

// Derived constructors that return no value in the end.
const without = {
    nothing: class extends Parent { constructor() { super(); return; } },
    undefined: class extends Parent { constructor() { super(); return undefined; } },
    throughFinally: class extends Parent { constructor() { super(); try { return; } finally { 5; } } },
    overridden: class extends Parent { constructor() { super(); try { return 1; } finally { return; } } },
    left: class extends Parent { constructor() { super(); a: try { return 1; } finally { break a; } } },
    leftInALoop: class extends Parent {
        constructor() { super(); for (const one of [1, 2]) { try { return one; } finally { continue; } } }
    },
    leftThenReturned: class extends Parent {
        constructor() { super(); a: try { return 1; } finally { break a; } return; }
    },
    implicit: class extends Parent {},
    statements: class extends Parent { constructor() { super(); 1; eval('2'); } },
};

function wrongWithout() {
    return Object.entries(without)
        .filter(([, C]) => outcome(() => new C()) !== 'no error' || new C().x !== 1)
        .map(([name]) => name)
        .join();
}

// Base constructors: what is no object is left out.
class Base { constructor(v) { this.x = 1; return v; } }
class BaseWithFinally { constructor(v) { this.x = 1; try { return v; } finally { this.y = 2; } } }
function Old(v) { this.x = 1; return v; }
class OfBase extends Base {}
const bases = [Base, BaseWithFinally, Old, OfBase];

function wrongBases() {
    return bases
        .filter((C) => !values.every((v) => new C(v).x === 1) || new C(values) !== values)
        .map((C) => C.name)
        .join();
}
