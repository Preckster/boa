//! How a loop and a block with `using` are left. The cases are in `loop_close.js`, which
//! SpiderMonkey runs too.

use crate::{TestAction, run_test_actions};
use boa_macros::js_str;

fn group(name: &str) {
    run_test_actions([
        TestAction::run(include_str!("loop_close.js")),
        TestAction::run(format!("run({name:?});")),
        TestAction::inspect_context(|context| context.run_jobs().expect("the jobs run")),
        TestAction::assert("finished"),
        TestAction::assert_eq("report.join('\\n')", js_str!("")),
    ]);
}

#[test]
fn a_jump_out_of_a_loop_closes_each_iterator_once() {
    group("leave");
}

#[test]
fn a_generator_that_is_left_closes_the_iterators_of_its_loops() {
    group("generator");
}

#[test]
fn an_error_leaves_the_iterator_of_an_outer_loop_alone() {
    group("error");
}

#[test]
fn using_in_a_block_is_disposed_of() {
    group("block");
}
