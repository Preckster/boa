//! An array has no element at its `length` or after it, also when script adds elements while a
//! built-in that makes it shorter is under way (topic `shorter-arrays`).

use crate::{TestAction, run_test_actions};
use indoc::indoc;

/// `check(a, length, places)`: `a` has that length and the elements at those places, and making
/// it longer again brings no old element back.
const HELPERS: &str = indoc! {r#"
    function check(a, length, places) {
        if (a.length !== length || Object.keys(a).join() !== places) {
            return false;
        }
        a.length = length + 20;
        return Object.keys(a).join() === places;
    }
    // An element at `index` with a getter that runs `then` once.
    function getter(a, index, then) {
        var value = a[index];
        var done = false;
        Object.defineProperty(a, index, {
            get() {
                if (!done) {
                    done = true;
                    then();
                }
                return value;
            },
            set(new_value) { value = new_value; },
            enumerable: true,
            configurable: true,
        });
    }
"#};

#[test]
fn splice_that_script_adds_elements_to() {
    run_test_actions([
        TestAction::run(HELPERS),
        TestAction::run(indoc! {r#"
            var a = [1, 2, 3];
            a.splice(0, { valueOf() { a.push(4, 5, 6); return 1; } });
            var b = [1, 2, 3];
            b.splice({ valueOf() { b.push(4, 5, 6); return 0; } }, 1);
            // With a hole, and an element far behind.
            var c = [1, 2, 3];
            c.splice(0, { valueOf() { c[10] = 4; return 1; } });
            // With a hole, and fewer places to ask than there are elements.
            var d = [0, 1, 2, 3, 4, 5, 6, 7];
            d.splice(0, { valueOf() { delete d[3]; d.push(8); return 1; } });
            // The one element too many stands right at the new length: in an array without a
            // hole, and with one, far from the old end and close to it.
            var e = [1, 2, 3];
            e.splice(0, { valueOf() { e.push(4); return 0; } });
            var f = [1, 2, 3];
            f.splice(0, { valueOf() { delete f[1]; f[3] = 4; f.length = 20; return 0; } });
            var g = [0, 1, 2, 3, 4, 5, 6, 7];
            g.splice(0, { valueOf() { delete g[3]; g.push(8); return 0; } });
        "#}),
        TestAction::assert("check(a, 2, '0,1')"),
        TestAction::assert("check(b, 2, '0,1')"),
        TestAction::assert("check(c, 2, '0,1')"),
        TestAction::assert("check(d, 7, '0,1,3,4,5,6')"),
        TestAction::assert("check(e, 3, '0,1,2')"),
        TestAction::assert("check(f, 3, '0,2')"),
        TestAction::assert("check(g, 8, '0,1,2,4,5,6,7')"),
    ]);
}

#[test]
fn splice_that_cannot_delete_an_added_element() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var a = [1, 2, 3];
            var thrown;
            try {
                a.splice(0, { valueOf() {
                    Object.defineProperty(a, 4, { value: 5, enumerable: true });
                    return 1;
                } });
            } catch (error) {
                thrown = error;
            }
        "#}),
        TestAction::assert("thrown instanceof TypeError"),
        TestAction::assert("a.length === 5 && Object.keys(a).join() === '0,1,4'"),
    ]);
}

#[test]
fn pop_shift_and_unshift_that_script_adds_elements_to() {
    run_test_actions([
        TestAction::run(HELPERS),
        TestAction::run(indoc! {r#"
            var a = [1, 2];
            getter(a, 1, () => a.push(3));
            var popped = a.pop();
            var b = [1, 2];
            getter(b, 0, () => b.push(3));
            var shifted = b.shift();
            var c = [1];
            getter(c, 0, () => c.push(2, 3));
            c.unshift(0);
        "#}),
        TestAction::assert("popped === 2 && check(a, 1, '0')"),
        TestAction::assert("shifted === 1 && check(b, 1, '0')"),
        TestAction::assert("check(c, 2, '0,1')"),
    ]);
}

#[test]
fn a_built_in_that_gets_an_array_with_elements_to_write_into() {
    run_test_actions([
        TestAction::run(HELPERS),
        TestAction::run(indoc! {r#"
            function Filled() { return [7, 8, 9]; }
            var from = Array.from.call(Filled, []);
            var of = Array.of.call(Filled, 1);
            var a = [1];
            a.constructor = { [Symbol.species]: Filled };
            var spliced = a.splice(0, 0);
        "#}),
        TestAction::assert("check(from, 0, '')"),
        TestAction::assert("check(of, 1, '0')"),
        TestAction::assert("check(spliced, 0, '')"),
    ]);
}

// These did not have the fault: they make no array shorter, or do it with the full write of
// `length`.
#[test]
fn sort_copy_within_and_a_write_of_length() {
    run_test_actions([
        TestAction::run(HELPERS),
        TestAction::run(indoc! {r#"
            var a = [3, 2, 1];
            a.sort((x, y) => { if (a.length === 3) a.push(4, 5); return x - y; });
            var b = [1, 2, 3];
            b.copyWithin(0, { valueOf() { b.length = 1; return 1; } });
            var c = [1, 2, 3];
            c.length = { valueOf() { if (c.length === 3) c.push(4, 5); return 1; } };
        "#}),
        TestAction::assert("check(a, 5, '0,1,2,3,4')"),
        TestAction::assert("check(b, 1, '')"),
        TestAction::assert("check(c, 1, '0')"),
    ]);
}

#[test]
fn test_and_exec_after_last_index_compiled_the_expression_again() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function recompiled(flags, last_index) {
                var re = /a/;
                re.lastIndex = { valueOf() { re.compile('b', flags); return last_index; } };
                return re;
            }
        "#}),
        TestAction::assert("recompiled('', 0).test('b')"),
        TestAction::assert("!recompiled('', 0).test('a')"),
        TestAction::assert("recompiled('', 0).exec('b')[0] === 'b'"),
        // The flags are those of the new expression too.
        TestAction::assert("recompiled('y', 1).exec('bbc').index === 1"),
        TestAction::assert("recompiled('g', 0).exec('cb').index === 1"),
        TestAction::assert("var re = recompiled('g', 0); re.test('cbc') && re.lastIndex === 2"),
        TestAction::assert("recompiled('d', 0).exec('cb').indices[0].join() === '1,2'"),
    ]);
}
