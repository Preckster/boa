//! `x ** 2`, an exponent of `NaN` and a tagged template with its tag in parentheses, with the optimiser and
//! without it. V8 gives the same answers.

use crate::{Context, Source, optimizer::OptimizerOptions};

/// Runs the scripts with the optimiser off and on, each in a context of its own, and names every one that
/// is wrong.
fn all_true(sources: &[&str]) {
    let mut wrong = Vec::new();
    for options in [OptimizerOptions::empty(), OptimizerOptions::OPTIMIZE_ALL] {
        for source in sources {
            let context = &mut Context::default();
            context.set_optimizer_options(options);
            match context.eval(Source::from_bytes(source)) {
                Ok(value) if value.as_boolean() == Some(true) => {}
                other => wrong.push(format!("{options:?}: {source}\n    {other:?}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_square_is_not_a_product() {
    all_true(&[
        "var x = 3n, r; try { x ** 2 } catch (e) { r = e instanceof TypeError } r === true",
        "var x = 3n, r; try { x ** (2) } catch (e) { r = e instanceof TypeError } r === true",
        "var x = 3n; x ** 2n === 9n",
        "var n = 0, x = { valueOf() { n++; return 3 } }; x ** 2 === 9 && n === 1",
        "var n = 0, r; with ({ get x() { n++; return 3 } }) { r = x ** 2 } r === 9 && n === 1",
        "var x = '3'; x ** 2 === 9",
        "var x = -3; x ** 2 === 9",
        "var x = -0; Object.is(x ** 2, 0)",
        "var x = 1.5; x ** 2 === 2.25",
        "var x = 100000; x ** 2 === 1e10",
        "var x = -Infinity; x ** 2 === Infinity",
        "var x; Number.isNaN(x ** 2)",
        "var x = 3; x **= 2; x === 9",
    ]);
}

#[test]
fn an_exponent_of_nan_gives_nan() {
    all_true(&[
        // Computed while the program runs: integers, doubles and both.
        "var a = 1, b = NaN; Number.isNaN(a ** b)",
        "var a = -1, b = NaN; Number.isNaN(a ** b)",
        "var a = 1.5, b = NaN; Number.isNaN(a ** b)",
        "var a = 1, b; Number.isNaN(a ** b)",
        "var a = true, b = 'a'; Number.isNaN(a ** b)",
        "var a = { valueOf() { return 1 } }, b = NaN; Number.isNaN(a ** b)",
        "var a = 1; a **= NaN; Number.isNaN(a)",
        // Computed by the optimiser.
        "Number.isNaN(1 ** NaN)",
        "Number.isNaN(1 ** undefined)",
        "Number.isNaN(true ** 'a')",
        // What stays as it was.
        "var a = NaN, b = 0; a ** b === 1",
        "var a = 1, b = 5; a ** b === 1",
        "var a = -1, b = Infinity; Number.isNaN(a ** b)",
        "var a = 2, b = -Infinity; a ** b === 0",
    ]);
}

#[test]
fn a_tag_in_parentheses_keeps_its_this() {
    all_true(&[
        "var o = { f() { return this } }; o.f`x` === o",
        "var o = { f() { return this } }; (o.f)`x` === o",
        "var o = { f() { return this } }; ((o['f']))`x` === o",
        "var o = { f() { return this } }; (o?.f)`x` === o",
        "var o = { p: { f() { return this } } }; (o?.p.f)`x` === o.p",
        "class C { #f() { return this } t() { return (this.#f)`x` === this } } new C().t()",
        "class A { f() { return this } } class B extends A { t() { return (super.f)`x` === this } } new B().t()",
        "class A { f() { return this } } class B extends A { t() { return super.f`x` === this } } new B().t()",
        "var o; var r; try { (o?.f)`x` } catch (e) { r = e instanceof TypeError } r === true",
        // Not a reference, so there is no `this`.
        "var o = { f() { 'use strict'; return this } }; (0, o.f)`x` === undefined",
        "var o = { f() { 'use strict'; return this } }; (true && o.f)`x` === undefined",
        "var o = { f() { 'use strict'; return this } }; (true ? o.f : 0)`x` === undefined",
    ]);
}
