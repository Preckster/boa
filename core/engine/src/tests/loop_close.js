// What happens when a loop is left, and when a block with `using` is left. Each case is a name,
// a function that writes into `log`, and what the log then holds. Issue #1139 of the browser.
//
// The file holds nothing of one engine: `run()` fills `report` with the cases that differ, so
// that the same cases are checked on SpiderMonkey and on Boa.

var log = [];
var report = [];
var cases = [];
var finished = false;

function add(group, name, want, body) {
    cases.push({ group, name, want, body });
}

async function run(group) {
    report = [];
    finished = false;
    for (let index = 0; index < cases.length; index++) {
        const test = cases[index];
        if (group !== undefined && test.group !== group && test.name !== group) continue;
        log = [];
        try {
            await test.body();
        } catch (error) {
            log.push('threw ' + named(error));
        }
        const got = log.join(' ');
        if (got !== test.want) {
            report.push(test.name + ': want [' + test.want + '] got [' + got + ']');
        }
    }
    finished = true;
}

function named(error) {
    return error instanceof Error ? error.name : String(error);
}

function show(result) {
    return JSON.stringify(result);
}

// An iterator over 1..count whose `return()` writes `close-name`.
function it(name, count = 2) {
    let i = 0;
    return {
        [Symbol.iterator]() { return this; },
        next() { return i < count ? { value: ++i, done: false } : { done: true }; },
        return() { log.push('close-' + name); return {}; },
    };
}

// As `it`, and its `return()` then throws its name.
function bad(name, value) {
    let i = 0;
    return {
        [Symbol.iterator]() { return this; },
        next() { i++; return { value: value === undefined ? i : value, done: i > 2 }; },
        return() { log.push('close-' + name); throw name; },
    };
}

// An async iterator whose `return()` rejects.
function abad(name) {
    return {
        [Symbol.asyncIterator]() { return this; },
        next() { return Promise.resolve({ value: null, done: false }); },
        return() { log.push('close-' + name); return Promise.reject(name); },
    };
}

// An iterator to delegate to, whose `return()` ends the delegation.
function delegate(name) {
    return {
        [Symbol.iterator]() { return this; },
        next() { return { value: 'd', done: false }; },
        return(value) { log.push('close-' + name); return { value, done: true }; },
    };
}

function res(name) {
    return { [Symbol.dispose]() { log.push('-' + name); } };
}

function throwing(name) {
    return { [Symbol.dispose]() { log.push('-' + name); throw name; } };
}

function ares(name) {
    return {
        async [Symbol.asyncDispose]() {
            log.push('-' + name);
            await null;
            log.push('/' + name);
        },
    };
}

// ---- The close of an iterator that throws, on a jump out of the loop ----

add('leave', 'return-const', 'close-in 1in close-in 2in close-outer', () => {
    (function () {
        for (const o of it('outer', 3)) {
            try { for (const x of bad('in')) return 1; } catch (e) { log.push(o + e); }
            if (o === 2) break;
        }
    })();
});
add('leave', 'return-using', 'close-in 1in close-in 2in', () => {
    (function () {
        for (const o of it('outer')) {
            try { for (using x of bad('in', null)) return 1; } catch (e) { log.push(o + e); }
        }
    })();
});
add('leave', 'return-var-pattern', 'close-in 1in close-in 2in', () => {
    (function () {
        for (const o of it('outer')) {
            try { for (var [x] of bad('in', [])) return 1; } catch (e) { log.push(o + e); }
        }
    })();
});
add('leave', 'return-uncaught', 'close-in close-outer threw in', () => {
    (function () {
        for (const o of it('outer')) for (const x of bad('in')) return 1;
    })();
});
add('leave', 'return-catch-inside-the-loop', 'close-in threw in', () => {
    (function () {
        for (const x of bad('in')) {
            try { return 1; } catch (e) { log.push('wrong ' + e); }
        }
    })();
});
add('leave', 'return-finally', 'finally close-in threw in', () => {
    (function () {
        for (const x of bad('in')) {
            try { return 1; } finally { log.push('finally'); }
        }
    })();
});
add('leave', 'return-finally-outside', 'close-in finally threw in', () => {
    (function () {
        try { for (const x of bad('in')) return 1; } finally { log.push('finally'); }
    })();
});
add('leave', 'return-value-kept', 'close-b close-a 7', () => {
    log.push((function () {
        for (const x of it('a')) for (const y of it('b')) return 7;
    })());
});
add('leave', 'return-not-an-object', 'threw TypeError', () => {
    (function () {
        for (const x of { [Symbol.iterator]() { return this; }, next: () => ({ done: false }), return: () => 1 }) return 1;
    })();
});
add('leave', 'continue-outer', 'close-in 1in close-in 2in', () => {
    outer: for (const o of it('outer')) {
        try { for (const x of bad('in')) continue outer; } catch (e) { log.push(o + e); }
    }
});
add('leave', 'continue-outer-uncaught', 'close-in close-outer threw in', () => {
    outer: for (const o of it('outer')) for (const x of bad('in')) continue outer;
});
add('leave', 'continue-outer-plain-loop', 'close-0 close-1', () => {
    outer: for (let i = 0; i < 2; i++) for (const x of it(i)) continue outer;
});
add('leave', 'break-outer', 'close-in close-outer after', () => {
    outer: for (const o of it('outer')) for (const x of it('in')) break outer;
    log.push('after');
});
add('leave', 'break-outer-throws', 'close-in close-outer threw in', () => {
    outer: for (const o of it('outer')) for (const x of bad('in')) break outer;
});
add('leave', 'break-outer-plain-loop', 'close-b after', () => {
    outer: for (let i = 0; i < 2; i++) for (const x of it('b')) break outer;
    log.push('after');
});
add('leave', 'break-labelled-block', 'close-a after', () => {
    found: { for (const x of it('a')) break found; }
    log.push('after');
});
add('leave', 'break-first-of-two-labels', 'close-a after', () => {
    a: b: for (const x of it('a')) break a;
    log.push('after');
});
add('leave', 'break-own-throws', 'close-in 1in close-in 2in', () => {
    for (const o of it('outer')) {
        try { for (const x of bad('in')) break; } catch (e) { log.push(o + e); }
    }
});
add('leave', 'for-await-return-rejects', 'close-in 1in close-in 2in', async () => {
    await (async function () {
        for (const o of it('outer')) {
            try { for await (const x of abad('in')) return 1; } catch (e) { log.push(o + e); }
        }
    })();
});
add('leave', 'for-await-continue-outer-rejects', 'close-in 1in close-in 2in', async () => {
    outer: for (const o of it('outer')) {
        try { for await (const x of abad('in')) continue outer; } catch (e) { log.push(o + e); }
    }
});

add('leave', 'two-jumps-finally', 'returned after', () => {
    function f(way) {
        outer: for (let i = 0; i < 1; i++) {
            try { for (const x of [1]) { if (way) return 'returned'; break outer; } } finally { }
        }
        return 'after';
    }
    log.push(f(true), f(false));
});
add('leave', 'two-jumps-finally-for-in', 'returned after', () => {
    function f(way) {
        outer: for (let i = 0; i < 1; i++) {
            try { for (const x in { p: 1 }) { if (way) return 'returned'; break outer; } } finally { }
        }
        return 'after';
    }
    log.push(f(true), f(false));
});
add('leave', 'two-jumps-using-block', 'returned after', () => {
    function f(way) {
        outer: for (let i = 0; i < 1; i++) {
            using r = null;
            for (const x of [1]) { if (way) return 'returned'; break outer; }
        }
        return 'after';
    }
    log.push(f(true), f(false));
});
add('leave', 'two-jumps-nested-finally', 'returned after', () => {
    function f(way) {
        outer: for (let i = 0; i < 1; i++) {
            try { try { if (way) return 'returned'; break outer; } finally { } } finally { }
        }
        return 'after';
    }
    log.push(f(true), f(false));
});

// ---- A generator that is returned from, or thrown into ----

add('generator', 'return-closes', 'close-a {"value":9,"done":true}', () => {
    const g = (function* () { for (const x of it('a')) yield x; })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'return-closes-inner-first', 'close-b close-a {"value":9,"done":true}', () => {
    const g = (function* () { for (const x of it('a')) for (const y of it('b')) yield; })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'return-close-throws', 'close-a threw a', () => {
    const g = (function* () { for (const x of bad('a')) yield; })();
    g.next();
    g.return(9);
});
add('generator', 'return-close-throws-caught', 'close-in caught in {"value":2,"done":false}', () => {
    const g = (function* () {
        for (const o of it('outer')) {
            try {
                if (o === 2) yield o;
                else for (const x of bad('in')) yield;
            } catch (e) { log.push('caught ' + e); }
        }
    })();
    g.next();
    const second = g.return(9);
    log.push(show(second));
});
add('generator', 'return-not-an-object', 'threw TypeError', () => {
    const g = (function* () {
        for (const x of { [Symbol.iterator]() { return this; }, next: () => ({ done: false }), return: () => 1 }) yield;
    })();
    g.next();
    g.return(9);
});
add('generator', 'return-through-finally', 'finally close-a {"value":9,"done":true}', () => {
    const g = (function* () {
        for (const x of it('a')) {
            try { yield; } finally { log.push('finally'); }
        }
    })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'return-through-for-in', 'close-a {"value":9,"done":true}', () => {
    const g = (function* () { for (const x of it('a')) for (const k in { p: 1 }) yield; })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'return-through-using', '-r close-a {"value":9,"done":true}', () => {
    const g = (function* () {
        for (const x of it('a')) { using r = res('r'); yield; }
    })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'return-for-using', '-r close-a {"value":9,"done":true}', () => {
    let done = false;
    const one = {
        [Symbol.iterator]() { return this; },
        next() { return { value: res('r'), done }; },
        return() { log.push('close-a'); return {}; },
    };
    const g = (function* () { for (using x of one) yield; })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'throw-closes', 'close-a threw boom', () => {
    const g = (function* () { for (const x of it('a')) yield; })();
    g.next();
    g.throw('boom');
});
add('generator', 'async-generator-return', 'close-a {"value":9,"done":true}', async () => {
    const g = (async function* () { for (const x of it('a')) yield; })();
    await g.next();
    log.push(show(await g.return(9)));
});
add('generator', 'async-generator-for-await-return', 'closing closed {"value":9,"done":true}', async () => {
    const source = {
        [Symbol.asyncIterator]() { return this; },
        async next() { return { done: false }; },
        async return() { log.push('closing'); await null; log.push('closed'); return {}; },
    };
    const g = (async function* () { for await (const x of source) yield; })();
    await g.next();
    log.push(show(await g.return(9)));
});
add('generator', 'async-generator-for-await-rejects', 'close-a threw a', async () => {
    const g = (async function* () { for await (const x of abad('a')) yield; })();
    await g.next();
    await g.return(9);
});
add('generator', 'delegate-return', 'close-d close-b close-a {"value":9,"done":true}', () => {
    const g = (function* () { for (const x of it('a')) for (const y of it('b')) yield* delegate('d'); })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'delegate-return-finally', 'close-d close-a finally {"value":9,"done":true}', () => {
    const g = (function* () {
        try { for (const x of it('a')) yield* delegate('d'); } finally { log.push('finally'); }
    })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'delegate-return-close-throws', 'close-d close-in caught in close-outer {"done":true}', () => {
    const g = (function* () {
        for (const o of it('outer')) {
            try {
                for (const x of bad('in')) yield* delegate('d');
            } catch (e) { log.push('caught ' + e); break; }
        }
    })();
    g.next();
    log.push(show(g.return(9)));
});
add('generator', 'async-delegate-return', 'close-d close-a {"value":9,"done":true}', async () => {
    const g = (async function* () { for (const x of it('a')) yield* delegate('d'); })();
    await g.next();
    log.push(show(await g.return(9)));
});

// ---- An error that leaves a loop inside of a loop ----

add('error', 'throw-out-of-for-in', '1x 2x', () => {
    for (const o of it('outer')) {
        try { for (const k in { p: 1, q: 2 }) throw 'x'; } catch (e) { log.push(o + e); }
    }
});
add('error', 'leaving-for-in-calls-nothing', 'after', () => {
    Object.prototype.return = function () { log.push('wrong'); return {}; };
    try {
        for (const k in { p: 1 }) break;
        (function () { for (const k in { p: 1 }) return; })();
        outer: for (let i = 0; i < 1; i++) for (const k in { p: 1 }) continue outer;
    } finally {
        delete Object.prototype.return;
    }
    log.push('after');
});
add('error', 'pattern-next-throws', '1n 2n', () => {
    const source = {
        [Symbol.iterator]() {
            return { next() { throw 'n'; }, return() { log.push('wrong'); return {}; } };
        },
    };
    for (const o of it('outer')) {
        try { const [p] = source; } catch (e) { log.push(o + e); }
    }
});
add('error', 'pattern-value-throws', '1v 2v', () => {
    const source = {
        [Symbol.iterator]() {
            return {
                next() { return { done: false, get value() { throw 'v'; } }; },
                return() { log.push('wrong'); return {}; },
            };
        },
    };
    for (const o of it('outer')) {
        try { const [p] = source; } catch (e) { log.push(o + e); }
    }
});

// ---- `using` and `await using` in a block ----

add('block', 'disposes-in-reverse', 'body -b -a after', () => {
    { using a = res('a'), b = res('b'); log.push('body'); }
    log.push('after');
});
add('block', 'name-is-a-constant', 'TypeError TypeError', () => {
    {
        using x = null;
        try { x = 1; } catch (e) { log.push(e.name); }
        try { (() => { x = 2; })(); } catch (e) { log.push(e.name); }
    }
});
add('block', 'name-before-its-declaration', 'ReferenceError', () => {
    {
        const read = () => x;
        try { read(); } catch (e) { log.push(e.name); }
        using x = null;
    }
});
add('block', 'no-dispose-method', '-a threw TypeError', () => {
    { using a = res('a'), b = {}; log.push('wrong'); }
});
add('block', 'break-and-continue', '0 -0 1 -1 after', () => {
    for (let i = 0; i < 5; i++) {
        using r = res(i);
        log.push(i);
        if (i === 1) break;
        continue;
    }
    log.push('after');
});
add('block', 'return', 'body -a value', () => {
    log.push((function () { { using a = res('a'); log.push('body'); return 'value'; } })());
});
add('block', 'throw', '-a threw x', () => {
    { using a = res('a'); throw 'x'; }
});
add('block', 'suppressed', '-b -a SuppressedError a b', () => {
    try {
        { using a = throwing('a'), b = throwing('b'); }
    } catch (e) { log.push(e.name, e.error, e.suppressed); }
});
add('block', 'try-catch-finally', '-t c -c f -f', () => {
    try {
        using t = res('t');
        throw 0;
    } catch (e) {
        using c = res('c');
        log.push('c');
    } finally {
        using f = res('f');
        log.push('f');
    }
});
add('block', 'for-of-body-then-close', '-1 -2 after -1 close-a', () => {
    for (const x of it('a')) { using r = res(x); }
    log.push('after');
    for (const x of it('a')) { using r = res(x); break; }
});
add('block', 'completion-value', '5', () => {
    log.push(eval('{ using a = null; 5 }'));
});
add('block', 'generator-return', 'body -g {"value":9,"done":true}', () => {
    const g = (function* () { { using r = res('g'); log.push('body'); yield; } })();
    g.next();
    log.push(show(g.return(9)));
});
add('block', 'case-clause-is-refused', 'SyntaxError SyntaxError', () => {
    for (const source of ['switch (0) { case 0: using x = null; }', 'switch (0) { default: using x = null; }']) {
        try { eval(source); log.push('taken'); } catch (e) { log.push(e.name); }
    }
});
add('block', 'await-using', 'body -a /a after', async () => {
    { await using a = ares('a'); log.push('body'); }
    log.push('after');
});
add('block', 'await-using-return', '-a /a value', async () => {
    log.push(await (async function () { { await using a = ares('a'); return 'value'; } })());
});
add('block', 'await-using-null-owes-an-await', 'tick -s after tock', async () => {
    {
        using s = res('s');
        await using n = null;
        Promise.resolve().then(() => log.push('tick')).then(() => log.push('tock'));
    }
    log.push('after');
});
add('block', 'plain-using-is-not-awaited', 'tick -s -a /a', async () => {
    const thenable = { [Symbol.dispose]() { log.push('-s'); return { then() { log.push('wrong'); } }; } };
    {
        await using a = ares('a');
        using s = thenable;
        log.push('tick');
    }
});
add('block', 'no-await-without-await-using-reached', '-s after tick', async () => {
    Promise.resolve().then(() => log.push('tick'));
    found: {
        using s = res('s');
        break found;
        await using a = null;
    }
    log.push('after');
    await null;
});
add('block', 'await-using-in-async-generator', '-a /a {"value":9,"done":true}', async () => {
    const g = (async function* () { { await using a = ares('a'); yield; } })();
    await g.next();
    log.push(show(await g.return(9)));
});
