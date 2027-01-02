//! TRIAL (issue 2678 of the browser, not for merging): translates functions that only calculate into WebAssembly, from
//! their bytecode and without help.
//!
//! A function is looked at when it is called, with the values of that call at hand ([`flow`]). What is found out is
//! proved from the bytecode, or is checked before each run ([`heap`]): the kinds of arguments, properties, variables
//! and elements. The module ([`emit`]) works on copies. If anything is not as it was taken to be, the copies are
//! thrown away and the interpreter runs the call from its start, so nobody can tell the difference.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    time::{Duration, Instant},
};

use boa_gc::Gc;
use thin_vec::ThinVec;
use wasmtime::{Engine, Linker, Memory, OptLevel, Store, TypedFunc};

use self::{
    emit::{Layout, Module, NO_ROOM},
    flow::Flow,
    heap::{Changed, Entry, Heap, Held, Key, Learned, Live, Reached, Refused, class_of},
    kind::{Class, Form, Kind, is_minus_zero},
    need::Needs,
};
use crate::{
    Context, JsObject, JsResult, JsString, JsValue,
    builtins::function::OrdinaryFunction,
    object::IndexedProperties,
    realm::Realm,
    vm::{CodeBlock, Instruction, InstructionIterator},
};

mod emit;
mod flow;
mod heap;
mod kind;
mod need;
mod settings;

/// How the translator is used.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settings {
    /// From which call on a function is translated.
    pub after: u32,
    /// Only functions that have a loop.
    pub loops_only: bool,
    /// Machine code in place of Pulley. For comparing only.
    pub native: bool,
    /// With Cranelift's optimisations, which the browser leaves off. For comparing only.
    pub optimised: bool,
    /// Look before each run whether the memory is clear, and collect at each way in and out and at each call out.
    pub check: bool,
    /// Write nonsense over the memory of the module after each run, from this seed on. 0: no.
    pub scribble: u64,
    /// Say what is translated and why not.
    pub print: bool,
    /// One of the mistakes that are built in to see whether a comparison finds it, 1 to 13. 0: none.
    /// 99: each address of an element is made anew, which is no mistake.
    pub fault: u32,
}

/// What was done so far.
#[derive(Clone, Debug, Default)]
pub struct Statistics {
    /// Translations, with those that were made again.
    pub translations: u64,
    /// Calls that ran in a module to their end.
    pub runs: u64,
    /// Calls that the module gave back.
    pub given_back: u64,
    /// How often a function went to its body without checks of indexes.
    pub quick: u64,
    /// Calls for which a check before the run failed.
    pub unfit: u64,
    /// Functions that stay with the interpreter.
    pub refused: u64,
    /// The time for looking at functions and for compiling them.
    pub looking: Duration,
    /// See `looking`.
    pub compiling: Duration,
    /// Bytes that were copied in and out.
    pub copied: u64,
    /// How often something was left in the memory by an earlier call. Only with `check`.
    pub not_clear: u64,
    /// Runs whose results were not such as the module may give.
    pub nonsense: u64,
    /// Collections that `check` has made.
    pub collections: u64,
    /// Why calls were given back or functions refused.
    pub reasons: BTreeMap<String, u64>,
}

struct Made {
    /// The only realm whose calls may use the memory.
    realm: Realm,
    heap: Heap,
    layout: Layout,
    reasons: Vec<String>,
    texts: Vec<JsString>,
    /// How many frames and how much of the stack the interpreter would use at most.
    frames: usize,
    stack: usize,
    this: Kind,
    arguments: Vec<Kind>,
    store: Store<()>,
    memory: Memory,
    run: TypedFunc<(), ()>,
}

#[derive(Default)]
struct Hot {
    learned: Learned,
    made: Option<Made>,
    translations: u32,
    runs: u32,
    failures: u32,
}

#[derive(Default)]
struct Translator {
    settings: Option<Settings>,
    engine: Option<Engine>,
    functions: Vec<Option<Box<Hot>>>,
    statistics: Statistics,
}

thread_local! {
    static TRANSLATOR: RefCell<Translator> = RefCell::default();
    static ON: Cell<bool> = const { Cell::new(false) };
    static FAULT: Cell<u32> = const { Cell::new(0) };
    static CHECK: Cell<bool> = const { Cell::new(false) };
    static COLLECTIONS: Cell<u64> = const { Cell::new(0) };
    static SCRIBBLE: Cell<u64> = const { Cell::new(0) };
}

fn fault() -> u32 {
    FAULT.get()
}

/// Everything that nobody holds is freed here, if `check` is on. After many times only now and then.
fn collect() {
    if CHECK.get() {
        let count = COLLECTIONS.get();
        COLLECTIONS.set(count + 1);
        if count < 2000 || count.is_multiple_of(1000) {
            boa_gc::force_collect();
        }
    }
}

/// For [`CodeBlock::hot`]: the function stays with the interpreter.
const REFUSED: u32 = u32::MAX;
/// For [`CodeBlock::hot`]: it is in the list, at the place that the other bits give.
const KNOWN: u32 = 1 << 31;

/// Translates functions on this thread from now on, or stops doing it.
///
/// # Panics
/// If Wasmtime refuses the settings.
pub fn switch(settings: Option<Settings>) {
    ON.set(settings.is_some());
    FAULT.set(settings.map_or(0, |settings| settings.fault));
    CHECK.set(settings.is_some_and(|settings| settings.check));
    SCRIBBLE.set(settings.map_or(0, |settings| settings.scribble));
    COLLECTIONS.set(0);
    TRANSLATOR.with_borrow_mut(|all| {
        *all = Translator {
            settings,
            engine: settings.map(engine),
            ..Translator::default()
        };
    });
}

/// What was done since the last [`switch`].
#[must_use]
pub fn statistics() -> Statistics {
    let mut statistics = TRANSLATOR.with_borrow(|all| all.statistics.clone());
    statistics.collections = COLLECTIONS.get();
    statistics
}

/// Whether the compiler takes this as a module: it checks the bytes as it does those of a page.
#[must_use]
pub fn takes(bytes: &[u8]) -> bool {
    wasmtime::Module::new(&engine(Settings::default()), bytes).is_ok()
}

/// The settings of the browser's compiler for WebAssembly, unless something else is asked for as a comparison.
fn engine(settings: Settings) -> Engine {
    let mut config = settings::config();
    if settings.native {
        let triple = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
        config.target(&triple).expect("this machine's own code");
    }
    if settings.optimised {
        config.cranelift_opt_level(OptLevel::Speed);
    }
    Engine::new(&config).expect("the settings are those of the browser")
}

fn has_loop(code: &CodeBlock) -> bool {
    InstructionIterator::new(&code.bytecode)
        .any(|(_, _, instruction)| matches!(instruction, Instruction::IncrementLoopIteration))
}

/// Runs the call on top of the stack as a module, if the function is translated. `false`: not done.
#[inline]
pub(crate) fn instead(
    function: &JsObject,
    code: &Gc<CodeBlock>,
    argument_count: usize,
    context: &mut Context,
) -> JsResult<bool> {
    if !ON.get() || code.hot.get() == REFUSED {
        return Ok(false);
    }
    Ok(called(function, code, argument_count, context))
}

#[inline(never)]
fn called(
    function: &JsObject,
    code: &Gc<CodeBlock>,
    argument_count: usize,
    context: &mut Context,
) -> bool {
    let mut all = TRANSLATOR.take();
    let value = all.call(function, code, argument_count, context);
    TRANSLATOR.set(all);
    let Some(value) = value else {
        return false;
    };
    context.vm.stack.drop_call(argument_count);
    context.vm.stack.push(value);
    true
}

/// Why a call is not run.
enum Not {
    Refused(Refused),
    /// It has to be translated again.
    Again,
    /// The same again, with more room.
    Room,
}

impl From<Refused> for Not {
    fn from(refused: Refused) -> Self {
        Self::Refused(refused)
    }
}

impl From<Changed> for Not {
    fn from(changed: Changed) -> Self {
        match changed {
            Changed::Learned => Self::Again,
            Changed::No(refused) => Self::Refused(refused),
        }
    }
}

impl Translator {
    fn note(&mut self, reason: Refused) {
        *self.statistics.reasons.entry(reason).or_default() += 1;
    }

    fn call(
        &mut self,
        function: &JsObject,
        code: &Gc<CodeBlock>,
        argument_count: usize,
        context: &mut Context,
    ) -> Option<JsValue> {
        let settings = self.settings?;
        let mut state = code.hot.get();
        if state & KNOWN == 0 {
            if state + 1 < settings.after {
                code.hot.set(state + 1);
                return None;
            }
            if settings.loops_only && !has_loop(code) {
                code.hot.set(REFUSED);
                return None;
            }
            self.functions.push(Some(Box::default()));
            state = KNOWN | (self.functions.len() as u32 - 1);
            code.hot.set(state);
        }
        let at = (state & !KNOWN) as usize;
        // A code block of an earlier translator.
        let Some(mut hot) = self.functions.get_mut(at).and_then(Option::take) else {
            return None;
        };
        let (this, arguments) = context.vm.stack.this_and_arguments(argument_count);
        let (this, arguments) = (this.clone(), arguments.to_vec());
        let realm = function.downcast_ref::<OrdinaryFunction>()?.realm().clone();
        let entry = Entry {
            callee: function,
            this: &this,
            arguments: &arguments,
            realm: &realm,
            string_prototype: &realm.intrinsics().constructors().string().prototype(),
        };
        let value = loop {
            if hot.made.is_none() {
                hot.translations += 1;
                self.statistics.translations += 1;
                let made = if hot.translations > 12 {
                    Err("it was translated too often".into())
                } else {
                    self.translate(&entry, &hot.learned)
                };
                match made {
                    Ok(made) => hot.made = Some(made),
                    Err(reason) => {
                        self.refuse(code, reason, settings);
                        return None;
                    }
                }
            }
            let Some(made) = &mut hot.made else {
                break None;
            };
            if fault() != 8 && !context.has_room_for(made.frames, made.stack) {
                self.statistics.unfit += 1;
                self.note("near the limit of calls".into());
                break None;
            }
            match made.run(&entry, &mut hot.learned, &mut self.statistics) {
                Ok(value) => {
                    hot.runs += 1;
                    self.statistics.runs += 1;
                    break Some(value);
                }
                Err(Not::Again) => hot.made = None,
                Err(Not::Room) => {
                    hot.made = None;
                    hot.learned.room = (hot.learned.room * 4).max(256);
                    if hot.learned.room > 1 << 22 {
                        self.refuse(code, NO_ROOM.into(), settings);
                        return None;
                    }
                }
                Err(Not::Refused(reason)) => {
                    hot.failures += 1;
                    if hot.failures > 20 && hot.failures > hot.runs {
                        self.refuse(code, reason, settings);
                        return None;
                    }
                    self.note(reason);
                    break None;
                }
            }
        };
        self.functions[at] = Some(hot);
        value
    }

    fn refuse(&mut self, code: &CodeBlock, reason: Refused, settings: Settings) {
        if settings.print {
            eprintln!(
                "TRANSLATE {} stays: {reason}",
                code.name().to_std_string_escaped()
            );
        }
        code.hot.set(REFUSED);
        self.statistics.refused += 1;
        self.note(reason);
    }

    fn translate(&mut self, entry: &Entry<'_>, learned: &Learned) -> Result<Made, Refused> {
        let began = Instant::now();
        let settings = self.settings.ok_or("switched off")?;
        let engine = self.engine.as_ref().ok_or("switched off")?;
        let mut flow = Flow::of(entry, learned)?;
        if let Some(flow::End::Bail(reason)) = &flow.instances[0].blocks()[0].end {
            return Err(reason.clone());
        }
        let needs = Needs::of(&mut flow);
        let counts = flow
            .heap
            .elements
            .iter()
            .map(|elements| {
                let Live::Object(array) = &flow.reached.nodes[elements.node] else {
                    return Err("no array".to_owned());
                };
                let (_, count) = heap::elements_of(array).ok_or("holes")?;
                let known = learned.counts.get(&elements.label).copied().unwrap_or(0);
                Ok((count as u32).max(known) + learned.room.max(64))
            })
            .collect::<Result<Vec<u32>, Refused>>()?;
        let Module {
            bytes,
            layout,
            reasons,
            texts,
        } = emit::module(&flow, &needs, &counts)?;
        let looked = Instant::now();
        let wrong = |error: wasmtime::Error| format!("WRONG MODULE: {error:?}");
        let module = wasmtime::Module::new(engine, &bytes).map_err(wrong)?;
        let mut store = Store::new(engine, ());
        store.set_epoch_deadline(1 << 40);
        let mut linker = Linker::new(engine);
        // As `JsValue::rem` does it.
        linker
            .func_wrap("e", "remainder", |a: f64, b: f64| -> f64 {
                collect();
                (a % b).copysign(a)
            })
            .map_err(wrong)?;
        let instance = linker.instantiate(&mut store, &module).map_err(wrong)?;
        let run = instance.get_typed_func(&mut store, "run").map_err(wrong)?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or("no memory")?;
        self.statistics.looking += looked - began;
        self.statistics.compiling += looked.elapsed();
        if settings.print {
            print(&flow, &bytes, &layout, looked - began, looked.elapsed());
        }
        let this = if entry.this.is_object() || entry.this.is_string() {
            Kind::Node(0)
        } else {
            class_of(entry.this).kind()
        };
        Ok(Made {
            realm: entry.realm.clone(),
            // One more for a built-in function.
            frames: flow.deepest + 1,
            stack: flow
                .instances
                .iter()
                .map(|instance| instance.size() + 64)
                .sum(),
            this,
            arguments: flow.instances[0].argument_kinds().to_vec(),
            heap: flow.heap,
            layout,
            reasons,
            texts,
            store,
            memory,
            run,
        })
    }
}

fn print(flow: &Flow<'_>, bytes: &[u8], layout: &Layout, looking: Duration, compiling: Duration) {
    eprintln!(
        "TRANSLATE {} functions, {} bytes, {looking:?} to look, {compiling:?} to compile",
        flow.instances.len(),
        bytes.len()
    );
    for (place, form) in flow.heap.places.iter().zip(&layout.place_forms) {
        let written = if place.written { "written" } else { "read" };
        eprintln!("  {} {:?} {written} as {form:?}", place.label, place.held);
    }
    for (elements, form) in flow.heap.elements.iter().zip(&layout.element_forms) {
        let written = if elements.written { "written" } else { "read" };
        eprintln!(
            "  {} {:?} {written} as {form:?}",
            elements.label, elements.class
        );
    }
    for instance in &flow.instances {
        let mut steps = 0;
        let mut doubles = 0;
        for block in instance.blocks() {
            steps += block.ops.len();
            doubles += block
                .ops
                .iter()
                .filter(|op| matches!(op, flow::Op::Arith(_, Kind::Double, ..)))
                .count();
            if let Some(flow::End::Bail(reason)) = &block.end {
                eprintln!("  gives up where: {reason}");
            }
        }
        eprintln!(
            "  {}({:?}) -> {:?}: {steps} steps, {doubles} with doubles",
            instance.name(),
            instance.argument_kinds(),
            instance.returned
        );
    }
}

/// Whether a value is of a kind that holds no object.
fn is_of(value: &JsValue, kind: &Kind) -> bool {
    match kind {
        Kind::Undefined => value.is_undefined(),
        Kind::Null => value.is_null(),
        Kind::Bool(known, ..) => value
            .as_boolean()
            .is_some_and(|value| known.is_none_or(|known| known == value)),
        #[allow(clippy::cast_precision_loss)]
        Kind::Int(range) => value.as_number().is_some_and(|number| {
            number.trunc() == number
                && number >= range.lo as f64
                && number <= range.hi as f64
                && (range.minus_zero || !is_minus_zero(number))
        }),
        Kind::Double => value.is_number(),
        // The way to it is gone again before each run.
        Kind::Node(_) => value.is_object() || value.is_string(),
        Kind::Unset | Kind::Text(_) | Kind::Mixed => false,
    }
}

fn put(memory: &mut [u8], at: u32, bytes: &[u8]) {
    memory[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);
}

fn take<const N: usize>(memory: &[u8], at: u32) -> [u8; N] {
    let mut bytes = [0; N];
    bytes.copy_from_slice(&memory[at as usize..at as usize + N]);
    bytes
}

fn take_i32(memory: &[u8], at: u32) -> i32 {
    i32::from_le_bytes(take(memory, at))
}

/// Writes a value, which is known to fit, in the form that the module wants.
fn put_value(memory: &mut [u8], at: u32, value: &JsValue, form: Form) {
    let number = || value.as_number().unwrap_or(f64::NAN);
    match form {
        Form::None => {}
        Form::I32 | Form::Low => {
            let low = value
                .as_boolean()
                .map(i32::from)
                .or_else(|| value.as_i32())
                .unwrap_or_else(|| number() as i64 as i32);
            put(memory, at, &low.to_le_bytes());
        }
        Form::I64 => put(memory, at, &(number() as i64).to_le_bytes()),
        Form::F64 => put(memory, at, &number().to_le_bytes()),
    }
}

/// A number as the engine likes it: a whole one that fits is an `i32`.
fn number(value: f64) -> JsValue {
    #[allow(clippy::float_cmp)]
    if f64::from(value as i32) == value && !is_minus_zero(value) {
        JsValue::new(value as i32)
    } else {
        JsValue::new(value)
    }
}

fn take_value(memory: &[u8], at: u32, class: Class, form: Form) -> JsValue {
    match (class, form) {
        (Class::Null, _) => JsValue::null(),
        (Class::Bool, _) => JsValue::new(take_i32(memory, at) != 0),
        (_, Form::I32 | Form::Low) => JsValue::new(take_i32(memory, at)),
        #[allow(clippy::cast_precision_loss)]
        (_, Form::I64) => number(i64::from_le_bytes(take(memory, at)) as f64),
        (_, Form::F64) => number(f64::from_le_bytes(take(memory, at))),
        (_, Form::None) => JsValue::undefined(),
    }
}

impl Made {
    fn run(
        &mut self,
        entry: &Entry<'_>,
        learned: &mut Learned,
        statistics: &mut Statistics,
    ) -> Result<JsValue, Not> {
        if self.realm != *entry.realm {
            // The same code in another realm gets a module and a memory of its own.
            return Err(Not::Again);
        }
        let reached = self.check(entry, learned).inspect_err(|not| {
            if matches!(not, Not::Refused(_)) {
                statistics.unfit += 1;
            }
        })?;
        if CHECK.get() && self.memory.data(&self.store).iter().any(|byte| *byte != 0) {
            statistics.not_clear += 1;
        }
        let (starts, end) = self.copy_in(entry, &reached, learned, statistics)?;
        collect();
        let result = self.run_copied(entry, &reached, &starts, statistics);
        collect();
        if fault() != 10 {
            // Nothing that this call has copied is there for the next one. The module writes nowhere else.
            self.memory.data_mut(&mut self.store)[..end].fill(0);
        }
        result
    }

    /// Runs the module on the copies and takes over what it has made.
    fn run_copied(
        &mut self,
        entry: &Entry<'_>,
        reached: &Reached,
        starts: &[(u32, u32)],
        statistics: &mut Statistics,
    ) -> Result<JsValue, Not> {
        if self.run.call(&mut self.store, ()).is_err() {
            let reason = take_i32(self.memory.data(&self.store), emit::REASON);
            let reason = match reason {
                0 => "the stack is full, or Wasmtime stopped it",
                reason => self.reasons[reason as usize - 1].as_str(),
            };
            if reason == NO_ROOM {
                return Err(Not::Room);
            }
            statistics.given_back += 1;
            return Err(Not::Refused(reason.to_owned()));
        }
        let quick = take_i32(self.memory.data(&self.store), emit::QUICK);
        statistics.quick += u64::from(quick as u32);
        self.scribble();
        if fault() != 11
            && let Err(what) = self.examine(reached, starts)
        {
            statistics.nonsense += 1;
            return Err(Not::Refused(format!("nonsense from the module: {what}")));
        }
        self.copy_out(reached, starts, entry, statistics);
        Ok(self.returned(reached))
    }

    /// For a test: some words of the memory become others, as if the module had been wrong.
    fn scribble(&mut self) {
        let mut state = SCRIBBLE.get();
        if state == 0 {
            return;
        }
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let most = self.layout.end as usize / 4;
        let memory = self.memory.data_mut(&mut self.store);
        for _ in 0..1 + next() % 3 {
            // Mostly where the numbers of things and the lengths are.
            let words = if next() % 4 == 0 { most } else { most.min(64) };
            let at = 4 * (next() as usize % words);
            let word = match next() % 3 {
                0 => next() as u32,
                1 => (next() % 64) as u32,
                _ => ((next() % 8) as u32).wrapping_neg(),
            };
            memory[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        SCRIBBLE.set(state);
    }

    /// Whether everything that names or counts something is in its bounds, before anything outside is changed. The
    /// numbers themselves need no check: each one, whatever its bits are, makes an ordinary value.
    fn examine(&self, reached: &Reached, starts: &[(u32, u32)]) -> Result<(), &'static str> {
        let memory = self.memory.data(&self.store);
        let layout = &self.layout;
        for (i, place) in self
            .heap
            .places
            .iter()
            .enumerate()
            .filter(|(_, place)| place.written)
        {
            let order = take_i32(memory, layout.place(i) + 8);
            let fits = if reached.values[i].is_some() {
                order == -1
            } else {
                place.may_be_absent && (0..=self.heap.places.len() as i32).contains(&order)
            };
            if !fits {
                return Err("the order of a property");
            }
        }
        for (i, _) in self
            .heap
            .elements
            .iter()
            .enumerate()
            .filter(|(_, all)| all.written)
        {
            let count = take_i32(memory, layout.elements(i) + 4) as u32;
            if count < starts[i].1 || count > layout.capacities[i] {
                return Err("the length of an array");
            }
        }
        let index = take_i32(memory, emit::RETURNED) as u32 as usize;
        match take_i32(memory, emit::RETURNED_KIND) {
            emit::UNDEFINED | emit::NULL | emit::BOOL | emit::WHOLE | emit::DOUBLE => Ok(()),
            emit::NODE => match reached.nodes.get(index) {
                Some(Live::Object(_) | Live::Text(_)) => Ok(()),
                _ => Err("the number of an object"),
            },
            emit::TEXT if index < self.texts.len() => Ok(()),
            emit::TEXT => Err("the number of a text"),
            _ => Err("the kind of the result"),
        }
    }

    fn check(&self, entry: &Entry<'_>, learned: &mut Learned) -> Result<Reached, Not> {
        if entry.arguments.len() != self.arguments.len() {
            return Err(Not::Refused("another number of arguments".into()));
        }
        if !is_of(entry.this, &self.this) {
            return Err(Not::Refused("another kind of this".into()));
        }
        let mut wider = false;
        for (i, (value, kind)) in entry.arguments.iter().zip(&self.arguments).enumerate() {
            if is_of(value, kind) {
                continue;
            }
            let label = format!("argument {i}");
            let both = Class::of(kind).join(class_of(value));
            if both == Class::Other {
                return Err(Not::Refused(format!("{label} has several kinds")));
            }
            learned.classes.insert(label, both);
            wider = true;
        }
        if wider {
            return Err(Not::Again);
        }
        Ok(self.heap.reach(entry, learned)?)
    }

    /// Copies everything that the module reads. Returns where each array starts and how long it was, and how much of
    /// the memory is in use.
    fn copy_in(
        &mut self,
        entry: &Entry<'_>,
        reached: &Reached,
        learned: &mut Learned,
        statistics: &mut Statistics,
    ) -> Result<(Vec<(u32, u32)>, usize), Not> {
        let layout = &self.layout;
        let mut end = layout.end as usize;
        let mut starts = Vec::with_capacity(self.heap.elements.len());
        let mut headers = Vec::with_capacity(self.heap.elements.len());
        for (i, elements) in self.heap.elements.iter().enumerate() {
            let Live::Object(array) = &reached.nodes[elements.node] else {
                return Err(Not::Refused("no array".into()));
            };
            let (_, count) = heap::elements_of(array).ok_or("holes".to_owned())?;
            if count > layout.capacities[i] as usize {
                if count > 1 << 24 {
                    return Err(Not::Refused("too much to copy".into()));
                }
                learned
                    .counts
                    .insert(elements.label.clone(), 4 * count as u32);
                return Err(Not::Again);
            }
            starts.push((layout.starts[i], count as u32));
            headers.push([layout.starts[i], count as u32]);
        }
        let mut texts = Vec::with_capacity(layout.text_nodes.len());
        for node in &layout.text_nodes {
            let Live::Text(text) = &reached.nodes[*node] else {
                return Err(Not::Refused("no text".into()));
            };
            texts.push((end as u32, text));
            end = (end + 2 * text.len()).next_multiple_of(16);
        }
        if end > 1 << 30 {
            return Err(Not::Refused("too much to copy".into()));
        }
        let have = self.memory.data_size(&self.store);
        if end > have {
            let pages = (end - have).div_ceil(65536) as u64;
            self.memory
                .grow(&mut self.store, pages)
                .map_err(|error| error.to_string())?;
        }
        let memory = self.memory.data_mut(&mut self.store);
        for (i, (value, form)) in entry
            .arguments
            .iter()
            .zip(&layout.argument_forms)
            .enumerate()
        {
            put_value(memory, emit::ARGUMENTS + 8 * i as u32, value, *form);
        }
        for (i, value) in reached.values.iter().enumerate() {
            let at = layout.place(i);
            if let Some(value) = value {
                put_value(memory, at, value, layout.place_forms[i]);
            }
            put(memory, at + 8, &(-i32::from(value.is_some())).to_le_bytes());
        }
        let mut copied = 16 * reached.values.len();
        for (i, header) in headers.iter().enumerate() {
            let at = layout.elements(i);
            for (word, value) in header.iter().enumerate() {
                put(memory, at + 4 * word as u32, &value.to_le_bytes());
            }
            let form = layout.element_forms[i];
            let Live::Object(array) = &reached.nodes[self.heap.elements[i].node] else {
                continue;
            };
            if form == Form::None {
                continue;
            }
            copied += (header[1] as usize) << emit::size(form);
            let array = array.borrow();
            let size = 1 << emit::size(form);
            let to = &mut memory[header[0] as usize..];
            match (&array.properties().indexed_properties, form) {
                (IndexedProperties::DenseI32(values), Form::I32 | Form::Low) => {
                    for (to, value) in to.chunks_exact_mut(4).zip(values) {
                        to.copy_from_slice(&value.to_le_bytes());
                    }
                }
                (IndexedProperties::DenseI32(values), _) => {
                    for (to, value) in to.chunks_exact_mut(size).zip(values) {
                        put_value(to, 0, &JsValue::new(*value), form);
                    }
                }
                (IndexedProperties::DenseF64(values), Form::Low | Form::I32) => {
                    for (to, value) in to.chunks_exact_mut(4).zip(values) {
                        to.copy_from_slice(&(*value as i64 as i32).to_le_bytes());
                    }
                }
                (IndexedProperties::DenseF64(values), _) => {
                    for (to, value) in to.chunks_exact_mut(size).zip(values) {
                        put_value(to, 0, &JsValue::new(*value), form);
                    }
                }
                (IndexedProperties::DenseElement(values), _) => {
                    for (to, value) in to.chunks_exact_mut(size).zip(values) {
                        put_value(to, 0, value, form);
                    }
                }
                _ => {}
            }
        }
        for (i, (start, text)) in texts.iter().enumerate() {
            put(memory, layout.text(i), &start.to_le_bytes());
            put(
                memory,
                layout.text(i) + 4,
                &(text.len() as u32).to_le_bytes(),
            );
            let to = &mut memory[*start as usize..];
            for (to, unit) in to.chunks_exact_mut(2).zip(text.iter()) {
                to.copy_from_slice(&unit.to_le_bytes());
            }
            copied += 2 * text.len();
        }
        statistics.copied += copied as u64;
        Ok((starts, end))
    }

    fn copy_out(
        &self,
        reached: &Reached,
        starts: &[(u32, u32)],
        entry: &Entry<'_>,
        statistics: &mut Statistics,
    ) {
        let memory = self.memory.data(&self.store);
        let layout = &self.layout;
        let mut added = Vec::new();
        for (i, place) in self
            .heap
            .places
            .iter()
            .enumerate()
            .filter(|(_, place)| place.written)
        {
            let Held::Scalar(class) = place.held else {
                continue;
            };
            let at = layout.place(i);
            let order = take_i32(memory, at + 8);
            if order == 0 {
                continue;
            }
            let value = take_value(memory, at, class, layout.place_forms[i]);
            match (&reached.nodes[place.node], &place.key) {
                (Live::Variables(variables), Key::Variable(index)) => {
                    variables.set(*index, value);
                }
                (Live::Object(object), Key::Name(name)) if order < 0 => {
                    if let heap::Found::Own(_, slot) = heap::find(object, name, entry) {
                        object.borrow_mut().properties_mut().storage[slot.index as usize] = value;
                    }
                }
                (Live::Object(object), Key::Name(name)) => added.push((order, object, name, value)),
                _ => {}
            }
        }
        added.sort_by_key(|(order, ..)| if fault() == 7 { -*order } else { *order });
        for (_, object, name, value) in added {
            object
                .borrow_mut()
                .properties_mut()
                .add_data_property(&name.clone().into(), &value);
        }
        for (i, elements) in self
            .heap
            .elements
            .iter()
            .enumerate()
            .filter(|(_, all)| all.written)
        {
            let (start, before) = starts[i];
            let count = take_i32(memory, layout.elements(i) + 4) as u32;
            let form = layout.element_forms[i];
            let size = 1_usize << emit::size(form);
            statistics.copied += u64::from(count) * size as u64;
            let from = &memory[start as usize..start as usize + count as usize * size];
            let Live::Object(array) = &reached.nodes[elements.node] else {
                continue;
            };
            let mut array = array.borrow_mut();
            let properties = array.properties_mut();
            if let (IndexedProperties::DenseI32(values), Form::I32) =
                (&mut properties.indexed_properties, form)
                && elements.class != Class::Bool
            {
                let mut words = from
                    .chunks_exact(4)
                    .map(|word| i32::from_le_bytes(take(word, 0)));
                for (value, word) in values.iter_mut().zip(&mut words) {
                    *value = word;
                }
                values.extend(words);
            } else {
                let values: ThinVec<JsValue> = (0..count)
                    .map(|i| take_value(from, i * size as u32, elements.class, form))
                    .collect();
                let whole: Option<ThinVec<i32>> = values.iter().map(JsValue::as_i32).collect();
                let numbers: Option<ThinVec<f64>> = values.iter().map(JsValue::as_number).collect();
                properties.indexed_properties = match (whole, numbers) {
                    (Some(whole), _) => IndexedProperties::DenseI32(whole),
                    (None, Some(numbers)) => IndexedProperties::DenseF64(numbers),
                    _ => IndexedProperties::DenseElement(values),
                };
            }
            if count != before {
                properties.storage[0] = JsValue::new(count);
            }
        }
    }

    fn returned(&self, reached: &Reached) -> JsValue {
        let memory = self.memory.data(&self.store);
        let at = emit::RETURNED;
        let index = || take_i32(memory, at) as usize;
        match take_i32(memory, emit::RETURNED_KIND) {
            emit::NULL => JsValue::null(),
            emit::BOOL => JsValue::new(index() != 0),
            emit::WHOLE => take_value(memory, at, Class::Double, Form::I64),
            emit::DOUBLE => take_value(memory, at, Class::Double, Form::F64),
            emit::NODE => reached.nodes[index()].value(),
            emit::TEXT => self.texts[index()].clone().into(),
            _ => {
                debug_assert_eq!(take_i32(memory, emit::RETURNED_KIND), emit::UNDEFINED);
                JsValue::undefined()
            }
        }
    }
}
