//! What `new` reads of the constructor: its `prototype`, from the place where it was the last time, and the
//! fields and private methods of a class.

use crate::{Context, Source};

/// Runs the scripts, each in a context of its own, and names every one that is wrong.
fn all_true(sources: &[&str]) {
    let mut wrong = Vec::new();
    for source in sources {
        match Context::default().eval(Source::from_bytes(source)) {
            Ok(value) if value.as_boolean() == Some(true) => {}
            other => wrong.push(format!("{source}\n    {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_prototype_as_it_is_now() {
    all_true(&[
        // A constructor that reads `this` keeps the place of `prototype`; one that does not looks it up.
        "(function () { function F(x) { this.x = x; } var a = new F(1), b = new F(2), first = F.prototype; var other = {}; F.prototype = other; var c = new F(3); F.prototype = 1; return Object.getPrototypeOf(b) === first && Object.getPrototypeOf(c) === other && Object.getPrototypeOf(new F(4)) === Object.prototype; })()",
        "(function () { var all = []; for (var i = 0; i < 12; i++) { var F = function () { this.x = 1; }; for (var j = 0; j < i; j++) F['k' + j] = j; all.push(F); } return [0, 1, 2].every(() => all.every(F => { F.prototype = {}; return Object.getPrototypeOf(new F()) === F.prototype; })); })()",
        "(function () { class A { constructor() { this.a = 1; } } new A(); return Object.getPrototypeOf(new A()) === A.prototype; })()",
        "(function () { function F() {} var first = F.prototype; var a = new F(), b = new F(), c = new F(); var other = {}; F.prototype = other; return Object.getPrototypeOf(c) === first && Object.getPrototypeOf(new F()) === other; })()",
        // No object: the one of `Object`.
        "(function () { function F() {} new F(); new F(); F.prototype = 1; return Object.getPrototypeOf(new F()) === Object.prototype; })()",
        // `name` and `length` are before `prototype`: deleting one moves it.
        "(function () { function F() {} new F(); new F(); var p = F.prototype; F.x = {}; delete F.name; delete F.length; return Object.getPrototypeOf(new F()) === p && Object.getPrototypeOf(new F()) === p; })()",
        "(function () { class A {} new A(); new A(); return Object.getPrototypeOf(new A()) === A.prototype; })()",
        // One constructor code, and more functions of it than the cache takes.
        "(function () { var all = []; for (var i = 0; i < 12; i++) { var F = function () {}; for (var j = 0; j < i; j++) F['k' + j] = j; all.push(F); } return [0, 1, 2].every(() => all.every(F => { F.prototype = {}; return Object.getPrototypeOf(new F()) === F.prototype; })); })()",
        // The `new.target` of a base class is the subclass.
        "(function () { class A {} class B extends A {} class C extends A {} return [0, 1, 2].every(() => [A, B, C].every(K => Object.getPrototypeOf(new K()) === K.prototype)); })()",
        // Another `new.target`: a getter and a proxy run each time. `F` reads `this`, so it keeps a place.
        "(function () { function F() { this.x = 1; } var n = 0, p = {}; var t = new Proxy(F, { get(o, k) { if (k === 'prototype') { n++; return p; } return o[k]; } }); new F(); new F(); var ok = [0, 1].every(() => Object.getPrototypeOf(Reflect.construct(F, [], t)) === p); return ok && n === 2; })()",
        "(function () { function F() { this.x = 1; } var n = 0, p = {}; var bound = F.bind(null); Object.defineProperty(bound, 'prototype', { get() { n++; return p; }, configurable: true }); new F(); new F(); return Object.getPrototypeOf(Reflect.construct(F, [], bound)) === p && n === 1; })()",
    ]);
}

#[test]
fn fields_and_private_methods() {
    all_true(&[
        "(function () { class A { x = 1; } new A(); return new A().x === 1; })()",
        "(function () { class A { #m() { return 2; } read() { return this.#m(); } } new A(); return new A().read() === 2; })()",
        "(function () { class A { get #g() { return 3; } read() { return this.#g; } } return new A().read() === 3; })()",
        "(function () { class A { #f = 4; read() { return this.#f; } } return new A().read() === 4; })()",
        "(function () { class A {} class B extends A { #m() { return 5; } read() { return this.#m(); } } return new B().read() === 5; })()",
        "(function () { class A {} class B extends A { y = 6; } return new B().y === 6; })()",
    ]);
}
