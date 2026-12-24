//! `sort` puts in order, keeps equal elements in theirs, and survives any comparison.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Source};

fn holds(script: &str) {
    let mut context = Context::default();
    let prelude = "var seed = 1;
        function random(n) { seed = (seed * 48271) % 2147483647; return seed % n; }";
    context.eval(Source::from_bytes(prelude)).expect("runs");
    let result = context.eval(Source::from_bytes(script)).expect("runs");
    assert_eq!(result.as_boolean(), Some(true), "{script}");
}

#[test]
fn in_order_and_stable() {
    holds(
        "let good = true;
         for (let length = 0; length < 300; length++) {
             const made = [
                 i => random(7),
                 i => random(100000),
                 i => i,
                 i => length - i,
             ];
             for (const key of made) {
                 const a = Array.from({ length }, (_, at) => ({ key: key(at), at }));
                 a.sort((x, y) => x.key - y.key);
                 good &&= a.length === length && a.every((x, i) =>
                     i === 0 || a[i - 1].key < x.key || (a[i - 1].key === x.key && a[i - 1].at < x.at));
             }
         }
         good",
    );
}

#[test]
fn input_in_order_takes_few_comparisons() {
    holds(
        "let n = 0;
         Array.from({ length: 10000 }, (_, i) => i).sort((x, y) => { n++; return x - y });
         n < 11000",
    );
}

/// A comparison that is no order: the elements are all still there, and nothing panics.
#[test]
fn a_comparison_that_contradicts_itself() {
    holds(
        "let good = true;
         for (let length = 2; length < 3000; length += 1 + (length >> 5)) {
             for (let t = 0; t < 10; t++) {
                 const a = Array.from({ length }, (_, i) => i);
                 a.sort(() => random(3) - 1);
                 good &&= new Set(a).size === length;
             }
         }
         good",
    );
}

/// A comparison that answers zero means "equal" for typed arrays too: such elements keep their order.
#[test]
fn a_typed_array_keeps_equal_elements_in_order() {
    holds(
        "let good = true;
         const compare = (a, b) => (a / 4 | 0) - (b / 4 | 0);
         for (const length of [2, 8, 11, 128]) {
             for (const zero of [compare, (a, b) => compare(a, b) || -0]) {
                 const a = Int32Array.from({ length }, (_, i) => length - 1 - i);
                 for (const s of [a.toSorted(zero), a.sort(zero)]) {
                     good &&= s.every((x, i) =>
                         i === 0 || (s[i - 1] >> 2) < (x >> 2) || ((s[i - 1] >> 2) === (x >> 2) && s[i - 1] > x));
                 }
             }
         }
         good",
    );
}

/// A comparison that throws half way: the error arrives, the array is as it was, nothing panics.
#[test]
fn a_comparison_that_throws() {
    holds(
        "let good = true;
         for (let length = 2; length < 3000; length += 1 + (length >> 5)) {
             for (let t = 0; t < 20; t++) {
                 const a = Array.from({ length }, () => random(t % 2 ? 10 : 100000));
                 const before = a.join();
                 const stop = 1 + random(length * 12);
                 let n = 0;
                 try {
                     a.sort((x, y) => { if (++n >= stop) throw 'out'; return x - y });
                 } catch (e) {
                     good &&= e === 'out' && n === stop && a.join() === before;
                 }
             }
         }
         good",
    );
}
