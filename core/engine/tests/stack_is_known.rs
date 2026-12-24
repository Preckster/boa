//! The checks against the stack do nothing where the stack that is left is unknown, so a target or a
//! sandbox where that is so has to be seen.
#![allow(
    unused_crate_dependencies,
    clippy::print_stdout,
    reason = "a test without the harness lists itself on stdout"
)]

use boa_engine::ast::stack;

fn main() {
    // What `cargo nextest` asks of a test without the harness.
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.iter().any(|a| a == "--list") {
        if !arguments.iter().any(|a| a == "--ignored") {
            println!("remaining_stack_is_known: test");
        }
        return;
    }
    assert!(stack::remaining().is_some(), "unknown on the main thread");
    std::thread::spawn(|| assert!(stack::remaining().is_some(), "unknown on a spawned thread"))
        .join()
        .expect("the spawned thread");
}
