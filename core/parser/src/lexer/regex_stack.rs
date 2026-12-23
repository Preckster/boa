//! A stack for `regress` that is large enough for the pattern.
//!
//! `regress` makes a list of alternatives into a chain of nodes as deep as the list is long, and walks
//! and drops that chain by recursion. `'a|'.repeat(100000)` overflows the stack of its caller, which
//! ends the process. Groups add to the same depth.
//!
//! This file belongs to the topic `regexp-stack` of the Preckster fork of Boa (see `PRECK.md`). It is
//! not part of Boa 0.22.0.

/// A pattern with at most so many `|` and `(` is compiled on the stack of the caller.
const DIRECT: usize = 128;

/// A pattern with more `|` and `(` than this is refused: its stack would be too large.
const MOST: usize = 1 << 18;

/// The stack of a thread for a pattern, before what each `|` and `(` adds.
#[cfg(not(target_family = "wasm"))]
const BASE: usize = 4 << 20;

/// What each `|` and `(` adds to the stack. Only the pages that are used take memory.
#[cfg(not(target_family = "wasm"))]
const EACH: usize = 1 << 10;

/// Runs `compile`, which gives `pattern` to `regress`, where the stack is large enough for it.
///
/// Whatever `compile` makes of the pattern and does not return is dropped on the same stack.
///
/// # Errors
///
/// The pattern is too large, or there is no memory for the stack.
pub fn with_stack_for<T: Send>(
    pattern: &[u32],
    compile: impl FnOnce() -> T + Send,
) -> Result<T, &'static str> {
    // An upper bound of the depth: one that is escaped or in a class counts too.
    let deep = pattern
        .iter()
        .filter(|&&c| c == u32::from('|') || c == u32::from('('))
        .count();
    if deep <= DIRECT {
        return Ok(compile());
    }
    if deep > MOST {
        return Err("too many alternatives and groups");
    }
    on_thread(deep, compile)
}

#[cfg(not(target_family = "wasm"))]
fn on_thread<T: Send>(deep: usize, compile: impl FnOnce() -> T + Send) -> Result<T, &'static str> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("regexp".into())
            .stack_size(BASE + deep * EACH)
            .spawn_scoped(scope, compile)
            .map_err(|_| "no memory to compile the pattern")?;
        Ok(thread
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    })
}

/// There are no threads here: as in Boa 0.22.0.
#[cfg(target_family = "wasm")]
fn on_thread<T: Send>(_: usize, compile: impl FnOnce() -> T + Send) -> Result<T, &'static str> {
    Ok(compile())
}
