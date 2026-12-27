//! A method of a text is read from the inline cache like that of an object, and a change to
//! `String.prototype` or to what is behind it is still seen. Each script runs with the inline
//! caches and without them.

use crate::{Context, Source, vm::SWITCHED_OFF};

/// What `script` gives, as text. `read` reads the same names at the same places each time, so
/// that the caches of its reads are filled.
fn run(script: &str, cached: bool) -> String {
    let setup = "function read(s) {
            let out = [];
            for (let i = 0; i < 3; i++) out.push(String(s.charCodeAt(1)), String(s.charAt(1)),
                String(s.slice(1)), String(s.indexOf('b')), String(s.extra));
            return out.slice(10).join();
        }";
    SWITCHED_OFF.set(!cached);
    let mut context = Context::default();
    context
        .eval(Source::from_bytes(setup))
        .expect("the setup runs");
    let result = match context.eval(Source::from_bytes(script)) {
        Ok(value) => value.display().to_string(),
        Err(error) => error.to_string(),
    };
    SWITCHED_OFF.set(false);
    result
}

#[test]
fn a_changed_prototype_of_texts_is_seen() {
    let rows = [
        // Another value in the same place.
        (
            "read('abc'); String.prototype.charAt = () => 'new'; read('abc')",
            "\"98,new,bc,1,undefined\"",
        ),
        // Taken away, and then added again.
        (
            "read('abc'); delete String.prototype.slice; try { read('abc') } catch (e) { e.name }",
            "\"TypeError\"",
        ),
        // A getter, which is called with the text itself.
        (
            "read('abc'); Object.defineProperty(String.prototype, 'indexOf', { configurable: true,
                get() { 'use strict'; const kind = typeof this; return () => kind; } }); read('abc')",
            "\"98,b,bc,string,undefined\"",
        ),
        // A property of `Object.prototype`, then one of `String.prototype` that hides it.
        (
            "Object.prototype.extra = 'far'; read('abc') + '|' + (String.prototype.extra = 'near', read('abc'))",
            "\"98,b,bc,1,far|98,b,bc,1,near\"",
        ),
        // The same site reads from a text, an object of texts and an object of its own.
        (
            "const own = { charCodeAt: () => 1, charAt: () => 2, slice: () => 3, indexOf: () => 4 };
             [read('abc'), read(new String('xbz')), read(own), read('abc')].join('|')",
            "\"98,b,bc,1,undefined|98,b,bz,1,undefined|1,2,3,4,undefined|98,b,bc,1,undefined\"",
        ),
        // A name that a text has of its own.
        (
            "function f(s) { const { length } = s; return length; } [f('abc'), f('abc'), f('abcd')].join()",
            "\"3,3,4\"",
        ),
    ];
    for (script, expected) in rows {
        let cached = run(script, true);
        assert_eq!(cached, expected, "{script}");
        assert_eq!(run(script, false), expected, "without the caches: {script}");
    }
}
