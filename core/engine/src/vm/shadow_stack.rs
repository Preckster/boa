use std::fmt::{self, Display};
use std::rc::Rc;

use boa_gc::{Finalize, Trace};
use boa_string::JsString;
use thin_vec::ThinVec;

use super::{
    CallFrame, Vm,
    source_info::{NativeSourceInfo, SourceMap},
};
use crate::error::ThrownBy;

#[derive(Debug, Default, Clone, Trace, Finalize)]
pub(crate) struct Backtrace {
    // SAFETY: Nothing in `Calls` requires trace, so this is safe.
    #[unsafe_ignore_trace]
    calls: Rc<Calls>,
}

/// What a [`Backtrace`] holds. It is shared, so that a `JsError` stays small.
#[derive(Debug, Default)]
struct Calls {
    stack: ThinVec<ShadowEntry>,
    /// The script of the innermost call that is code of a script; `None` if there was no such call.
    thrown_by: Option<ThrownBy>,
}

impl Backtrace {
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &ShadowEntry> {
        self.calls.stack.iter()
    }

    pub(crate) fn thrown_by(&self) -> Option<&ThrownBy> {
        self.calls.thrown_by.as_ref()
    }
}

#[derive(Debug, Clone, Trace, Finalize)]
pub(crate) enum ErrorStack {
    Position(#[unsafe_ignore_trace] ShadowEntry),
    Backtrace(#[unsafe_ignore_trace] Backtrace),
}

impl ErrorStack {
    pub(crate) fn backtrace(&self) -> Option<&Backtrace> {
        match self {
            Self::Backtrace(bt) => Some(bt),
            Self::Position(_) => None,
        }
    }

    pub(crate) fn position(&self) -> Option<&ShadowEntry> {
        match self {
            Self::Position(position) => Some(position),
            Self::Backtrace(bt) => bt.iter().next(),
        }
    }

    pub(crate) fn is_backtrace(&self) -> bool {
        matches!(self, Self::Backtrace(_))
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ShadowEntry {
    Native {
        function_name: Option<JsString>,
        source_info: NativeSourceInfo,
    },
    Bytecode {
        pc: u32,
        function_name: JsString,
        map: SourceMap,
    },
}

impl ShadowEntry {
    /// Create a display wrapper for this entry.
    ///
    /// # Arguments
    ///
    /// * `show_function_name` - Whether to include the function name in the output.
    pub(crate) fn display(&self, show_function_name: bool) -> DisplayShadowEntry<'_> {
        DisplayShadowEntry {
            entry: self,
            show_function_name,
        }
    }
}

/// Helper struct to format a shadow entry for display.
pub(crate) struct DisplayShadowEntry<'a> {
    entry: &'a ShadowEntry,
    show_function_name: bool,
}

impl Display for DisplayShadowEntry<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.entry {
            ShadowEntry::Native {
                function_name,
                source_info,
            } => {
                if self.show_function_name {
                    if let Some(function_name) = function_name {
                        write!(f, "{}", function_name.to_std_string_escaped())?;
                    } else {
                        f.write_str("<anonymous>")?;
                    }
                }

                if let Some(loc) = source_info.as_location() {
                    write!(
                        f,
                        " (native at {}:{}:{})",
                        loc.file(),
                        loc.line(),
                        loc.column()
                    )?;
                } else {
                    f.write_str(" (native)")?;
                }
            }
            ShadowEntry::Bytecode {
                pc,
                function_name,
                map,
            } => {
                if self.show_function_name {
                    let has_function_name = !function_name.is_empty();
                    if has_function_name {
                        write!(f, "{}", function_name.to_std_string_escaped())?;
                    } else {
                        f.write_str("<main>")?;
                    }
                }
                f.write_str(" (")?;

                map.path().fmt(f)?;

                if let Some(position) = map.find(*pc) {
                    write!(
                        f,
                        ":{}:{}",
                        position.line_number(),
                        position.column_number()
                    )?;
                } else {
                    f.write_str(":?:?")?;
                }
                f.write_str(")")?;
            }
        }
        Ok(())
    }
}

/// A call of a function of the host that has not returned.
#[derive(Debug, Clone)]
struct NativeCall {
    /// How many frames there were when it was called. It stands above the last of them.
    frames: usize,
    function_name: JsString,
    source_info: NativeSourceInfo,
}

/// What a backtrace needs besides the frames of the machine: the calls of functions of the host, which have no
/// frame. A call of a function of the script has nothing to do here.
#[derive(Debug, Default, Clone)]
pub(crate) struct ShadowStack {
    natives: ThinVec<NativeCall>,
}

impl ShadowStack {
    /// The calls of functions of the host that have not returned; those of scripts are the frames.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.natives.len()
    }

    /// Enters a function of the host, called while there are `frames` frames.
    pub(crate) fn push_native(
        &mut self,
        frames: usize,
        function_name: JsString,
        source_info: NativeSourceInfo,
    ) {
        self.patch_last_native(frames, source_info);
        self.natives.push(NativeCall {
            frames,
            function_name,
            source_info,
        });
    }

    /// Leaves the function of the host that was entered last.
    pub(crate) fn pop_native(&mut self) {
        self.natives.pop();
    }

    /// If a function of the host is what runs, this is the place in it that calls something now.
    pub(crate) fn patch_last_native(&mut self, frames: usize, source_info: NativeSourceInfo) {
        if let Some(last) = self.natives.last_mut()
            && last.frames == frames
        {
            last.source_info = source_info;
        }
    }

    /// All calls that have not returned, the last one first. `frames` are those of the machine.
    fn calls<'a>(&'a self, frames: &'a [CallFrame]) -> impl Iterator<Item = ShadowEntry> + 'a {
        let mut natives = self.natives.iter().rev().peekable();
        let mut above = frames.len();
        std::iter::from_fn(move || {
            if let Some(native) = natives.next_if(|native| native.frames >= above) {
                return Some(ShadowEntry::Native {
                    function_name: Some(native.function_name.clone()),
                    source_info: native.source_info,
                });
            }
            // The first frame belongs to no code.
            if above <= 1 {
                return None;
            }
            above -= 1;
            let frame = &frames[above];
            Some(ShadowEntry::Bytecode {
                // NOTE: pc points to the next opcode, so we offset by -1 to put it within range.
                pc: frame.pc.saturating_sub(1),
                function_name: frame.code_block.source_info.function_name().clone(),
                map: frame.code_block.source_info.map().clone(),
            })
        })
    }
}

impl Backtrace {
    /// Puts calls into the order of a backtrace, which begins with the first one.
    fn new(
        at_most: usize,
        calls: impl Iterator<Item = ShadowEntry>,
        thrown_by: Option<ThrownBy>,
    ) -> Self {
        // Room for all at once: a vector that grows would copy them again.
        let mut stack = ThinVec::with_capacity(at_most);
        stack.extend(calls);
        stack.reverse();
        Self {
            calls: Rc::new(Calls { stack, thrown_by }),
        }
    }
}

impl Vm {
    /// Whose code runs now. A function of the host has no frame, so it counts as the code that called it.
    fn thrown_by(&self) -> Option<ThrownBy> {
        // The first frame belongs to no code.
        let frame = self.frames.get(1..)?.last()?;
        Some(ThrownBy::new(frame.script_or_module()))
    }

    /// How many of the last `n` calls there can be.
    fn calls_at_most(&self, n: usize) -> usize {
        n.min(self.frames.len() + self.shadow_stack.natives.len())
    }

    /// The last `n` calls.
    pub(crate) fn backtrace(&self, n: usize) -> Backtrace {
        Backtrace::new(
            self.calls_at_most(n),
            self.shadow_stack.calls(&self.frames).take(n),
            self.thrown_by(),
        )
    }

    /// The last `n` calls, and `value` as one more.
    pub(crate) fn backtrace_and(&self, n: usize, value: ShadowEntry) -> Backtrace {
        let calls = self.shadow_stack.calls(&self.frames).take(n);
        Backtrace::new(
            self.calls_at_most(n) + 1,
            std::iter::once(value).chain(calls),
            self.thrown_by(),
        )
    }

    /// The last `n` calls, without the innermost one if that is a function of the host: the
    /// one that makes an object which is an error.
    pub(crate) fn backtrace_of_host_object(&self, n: usize) -> Backtrace {
        let mut calls = self.shadow_stack.calls(&self.frames).peekable();
        calls.next_if(|call| matches!(call, ShadowEntry::Native { .. }));
        Backtrace::new(self.calls_at_most(n), calls.take(n), self.thrown_by())
    }

    /// The last `n` calls without the function that runs now.
    pub(crate) fn caller_backtrace(&self, n: usize) -> Backtrace {
        Backtrace::new(
            self.calls_at_most(n),
            self.shadow_stack.calls(&self.frames).skip(1).take(n),
            self.thrown_by(),
        )
    }
}
