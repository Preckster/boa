//! Measurement hooks for issue Preckster/project-sisu#496 (how much would lazy parsing save).
//!
//! A prototype for a measurement, not for merging. Everything is kept in thread-local tables that
//! the probe program (`tools/lazy-probe`) resets before a script and reads after it. When
//! `enabled()` is false every hook is a single thread-local read.

use std::{cell::RefCell, time::Instant};

/// The braced body of a function, as the parser saw it.
#[derive(Debug, Clone, Copy)]
pub struct ParseRec {
    /// Line and column of the opening brace, of the closing brace's end.
    pub span: [u32; 4],
    /// Code units of the source, start of the opening brace and end of the closing brace.
    pub linear: [usize; 2],
    /// Nanoseconds spent parsing the body, nested functions included.
    pub ns: u64,
}

/// One function, as the byte compiler saw it.
#[derive(Debug, Clone, Copy)]
pub struct CompileRec {
    pub id: u64,
    pub span: [u32; 4],
    /// Nanoseconds spent compiling the function, nested functions included.
    pub ns: u64,
}

#[derive(Default)]
struct State {
    enabled: bool,
    parse: Vec<ParseRec>,
    compile: Vec<CompileRec>,
    called: Vec<u64>,
    scope_ns: u64,
    optimize_ns: u64,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Turns the hooks on and clears every table.
pub fn start() {
    STATE.with(|s| {
        *s.borrow_mut() = State {
            enabled: true,
            ..State::default()
        };
    });
}

/// Is the probe on?
#[must_use]
pub fn enabled() -> bool {
    STATE.with(|s| s.borrow().enabled)
}

/// Clock for the hooks: `None` when the probe is off.
#[must_use]
pub fn clock() -> Option<Instant> {
    if enabled() { Some(Instant::now()) } else { None }
}

/// A function body was parsed.
pub fn parsed(start: Option<Instant>, span: [u32; 4], linear: [usize; 2]) {
    if let Some(start) = start {
        let ns = start.elapsed().as_nanos() as u64;
        STATE.with(|s| s.borrow_mut().parse.push(ParseRec { span, linear, ns }));
    }
}

/// Scope analysis of a script took this long.
pub fn scope_analysed(start: Option<Instant>) {
    if let Some(start) = start {
        let ns = start.elapsed().as_nanos() as u64;
        STATE.with(|s| s.borrow_mut().scope_ns += ns);
    }
}

/// The optimiser pass over a script's tree took this long.
pub fn optimised(start: Option<Instant>) {
    if let Some(start) = start {
        let ns = start.elapsed().as_nanos() as u64;
        STATE.with(|s| s.borrow_mut().optimize_ns += ns);
    }
}

/// A function was compiled.
pub fn compiled(start: Option<Instant>, id: u64, span: [u32; 4]) {
    if let Some(start) = start {
        let ns = start.elapsed().as_nanos() as u64;
        STATE.with(|s| s.borrow_mut().compile.push(CompileRec { id, span, ns }));
    }
}

/// How many parse records and compile records there are so far, and the nanoseconds of scope
/// analysis so far: to tell which belong to which script.
#[must_use]
pub fn marks() -> (usize, usize, u64, u64) {
    STATE.with(|s| {
        let s = s.borrow();
        (s.parse.len(), s.compile.len(), s.scope_ns, s.optimize_ns)
    })
}

/// A frame of the code block with this id was pushed (the function was called, or resumed).
pub fn call(id: u64) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.enabled {
            let index = (id / 64) as usize;
            if s.called.len() <= index {
                s.called.resize(index + 1, 0);
            }
            s.called[index] |= 1 << (id % 64);
        }
    });
}

/// What the probe saw: `(parse records, compile records, scope analysis ns)` and a test for "was called".
pub struct Report {
    pub parse: Vec<ParseRec>,
    pub compile: Vec<CompileRec>,
    pub scope_ns: u64,
    called: Vec<u64>,
}

impl Report {
    /// Was a frame of the code block `id` ever pushed?
    #[must_use]
    pub fn was_called(&self, id: u64) -> bool {
        self.called
            .get((id / 64) as usize)
            .is_some_and(|word| word & (1 << (id % 64)) != 0)
    }
}

/// Takes the tables and turns the probe off.
#[must_use]
pub fn finish() -> Report {
    STATE.with(|s| {
        let s = std::mem::take(&mut *s.borrow_mut());
        Report {
            parse: s.parse,
            compile: s.compile,
            scope_ns: s.scope_ns,
            called: s.called,
        }
    })
}
