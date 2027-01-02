//! Finds out what kinds the values of a function and of the functions that it calls have, and writes the functions down
//! in steps of which each one knows the kinds of its operands.
//!
//! Every value starts as nothing and only ever gets wider, until nothing changes any more. What the engine holds
//! (properties, variables, elements) has one kind for the whole run: the one that it has before the call, and those
//! that the functions store. An instruction that the translator does not know, or a value of several kinds, becomes a
//! step that gives the call back to the interpreter.

use std::rc::Rc;

use boa_ast::scope::BindingLocatorScope;
use boa_gc::Gc;
use boa_string::JsString;
use rustc_hash::FxHashMap;

use super::{
    heap::{
        Builtin, Entry, Heap, Held, Key, Learned, Live, Reached, Refused, Route, What, class_of,
    },
    kind::{Class, EXACT, Facts, I32_MAX, I32_MIN, Kind, Range, U32_MAX},
};
use crate::{
    js_string,
    vm::{
        CodeBlock,
        opcode::{Instruction, InstructionIterator, RegisterOperand},
    },
};

/// How many values a function may have on the stack.
const STACK: usize = 24;
const MOST_INSTANCES: usize = 64;
const MOST_NODES: usize = 256;
const MOST_STEPS: usize = 20_000;

/// A register and what is known of its value where it is read.
#[derive(Clone, Debug)]
pub(super) struct Use {
    pub(super) at: usize,
    pub(super) kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bits {
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Ushr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Compare {
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Equal,
    NotEqual,
}

/// One step of a function. The place of a result comes first, then its kind.
#[derive(Clone, Debug)]
pub(super) enum Op {
    Copy(usize, Kind, Use),
    Double(usize, f64),
    Arith(usize, Kind, Arith, Use, Use),
    Bits(usize, Kind, Bits, Use, Use),
    Compare(usize, Kind, Compare, Use, Use),
    /// Whether the value is true, or is not.
    Truth(usize, Kind, Use, bool),
    Neg(usize, Kind, Use),
    LoadPlace(usize, Kind, usize),
    StorePlace(usize, Use),
    /// The number of elements.
    Length(usize, Kind, usize),
    TextLength(usize, Kind, usize),
    CharCode(usize, Kind, usize, Use),
    LoadElement(usize, Kind, usize, Use),
    StoreElement(usize, Use, Use),
    Push(usize, Kind, usize, Use),
    Call(usize, Kind, usize, Vec<Use>),
    Math(usize, Kind, Builtin, Vec<Use>),
    Bail(String),
}

#[derive(Clone, Debug)]
pub(super) enum Test {
    Truth(Use),
    Compare(Compare, Use, Use),
}

#[derive(Clone, Debug)]
pub(super) enum End {
    Jump(usize),
    If(Test, usize, usize),
    Switch(Use, i32, Vec<usize>, usize),
    Return(Use),
    Bail(String),
}

impl Op {
    /// The register that gets the result.
    pub(super) fn written(&self) -> Option<usize> {
        match self {
            Self::Double(to, _)
            | Self::Copy(to, ..)
            | Self::Arith(to, ..)
            | Self::Bits(to, ..)
            | Self::Compare(to, ..)
            | Self::Truth(to, ..)
            | Self::Neg(to, ..)
            | Self::LoadPlace(to, ..)
            | Self::Length(to, ..)
            | Self::TextLength(to, ..)
            | Self::CharCode(to, ..)
            | Self::LoadElement(to, ..)
            | Self::Push(to, ..)
            | Self::Call(to, ..)
            | Self::Math(to, ..) => Some(*to),
            Self::StorePlace(..) | Self::StoreElement(..) | Self::Bail(_) => None,
        }
    }
}

impl End {
    pub(super) fn targets(&self) -> Vec<usize> {
        match self {
            Self::Jump(target) => vec![*target],
            Self::If(_, yes, no) => vec![*yes, *no],
            Self::Switch(_, _, targets, other) => {
                let mut all = targets.clone();
                all.push(*other);
                all
            }
            Self::Return(_) | Self::Bail(_) => Vec::new(),
        }
    }
}

/// What is known at one point of a function.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct State {
    /// The registers, then the stack, the return value, the arguments and the variables that closures could see.
    pub(super) kinds: Vec<Kind>,
    stack: usize,
    /// How many environments there are.
    depth: u32,
    /// The names that a compound assignment has looked up.
    locators: Vec<usize>,
}

/// A run of instructions with one way in.
#[derive(Clone, Default)]
pub(super) struct Block {
    pub(super) before: Option<State>,
    /// A way leads back to it. Only there bounds are widened: every loop has such a block.
    is_back: bool,
    visits: u32,
    pub(super) ops: Vec<Op>,
    pub(super) end: Option<End>,
}

struct Decoded {
    at: usize,
    next: usize,
    instruction: Instruction,
}

/// For which call of a function it is translated: each object among the arguments has its own one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Called {
    function: usize,
    this: Option<usize>,
    arguments: Vec<Option<usize>>,
}

pub(super) struct Instance {
    called: Called,
    code: Gc<CodeBlock>,
    instructions: Rc<Vec<Decoded>>,
    /// The first instruction of each block.
    starts: Rc<Vec<usize>>,
    blocks: Vec<Block>,
    this: Kind,
    arguments: Vec<Kind>,
    argument_visits: u32,
    pub(super) returned: Option<Kind>,
    /// Where the variables that closures could see are kept: by environment and index.
    variables: FxHashMap<(u32, u32), usize>,
    /// How many environments the function sees when it starts.
    outer: u32,
    registers: usize,
    size: usize,
}

impl Instance {
    fn stack_at(&self, slot: usize) -> usize {
        self.registers + slot
    }

    fn returned_at(&self) -> usize {
        self.registers + STACK
    }

    pub(super) fn argument_at(&self, index: usize) -> usize {
        self.registers + STACK + 1 + index
    }

    pub(super) fn argument_kinds(&self) -> &[Kind] {
        &self.arguments
    }

    pub(super) fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub(super) fn size(&self) -> usize {
        self.size
    }

    pub(super) fn name(&self) -> String {
        self.code.name().to_std_string_escaped()
    }

    fn block_at(&self, address: usize) -> Option<usize> {
        self.starts.binary_search(&address).ok()
    }
}

pub(super) struct Flow<'a> {
    pub(super) heap: Heap,
    pub(super) reached: Reached,
    pub(super) instances: Vec<Instance>,
    entry: &'a Entry<'a>,
    learned: &'a Learned,
    /// Something outside the block that is looked at has become wider.
    changed: bool,
    steps: usize,
    /// How many calls lie in each other at most.
    pub(super) deepest: usize,
}

/// What an instruction does next.
enum Next {
    Go,
    End(End, Vec<(usize, State)>),
    /// The call that it makes has not returned in any way seen so far.
    Wait,
}

type Stepped = Result<Next, Refused>;

impl<'a> Flow<'a> {
    /// Looks at the whole of a function and at what it calls.
    pub(super) fn of(entry: &'a Entry<'a>, learned: &'a Learned) -> Result<Self, Refused> {
        let mut flow = Self {
            heap: Heap::default(),
            reached: Reached {
                nodes: Vec::new(),
                values: Vec::new(),
            },
            instances: Vec::new(),
            entry,
            learned,
            changed: true,
            steps: 0,
            deepest: 0,
        };
        let callee = Live::Object(entry.callee.clone());
        let function = flow.heap.node(
            Route::Callee,
            &callee,
            || "function".into(),
            &mut flow.reached,
        );
        let mut kind = |route, value: &crate::JsValue, label: String| match class_of(value) {
            Class::Other => {
                let live = value
                    .as_object()
                    .map(Live::Object)
                    .or_else(|| value.as_string().map(Live::Text))
                    .ok_or_else(|| format!("{label} is a symbol or a BigInt"))?;
                let node = flow.heap.node(route, &live, || label, &mut flow.reached);
                Ok(Kind::Node(node))
            }
            class => {
                let known = learned.classes.get(&label);
                Ok::<_, Refused>(known.map_or(class, |known| class.join(*known)).kind())
            }
        };
        let this = kind(Route::This, entry.this, "this".into())?;
        let arguments = entry
            .arguments
            .iter()
            .enumerate()
            .map(|(i, value)| kind(Route::Argument(i), value, format!("argument {i}")))
            .collect::<Result<Vec<_>, _>>()?;
        flow.instance(function, this, arguments)?;
        while flow.changed {
            flow.changed = false;
            let mut index = 0;
            while index < flow.instances.len() {
                flow.look_at(index, false)?;
                index += 1;
            }
        }
        for index in 0..flow.instances.len() {
            flow.look_at(index, true)?;
        }
        if flow.changed {
            return Err("the kinds do not come to rest".into());
        }
        flow.deepest = flow.depth_from(0, &mut Vec::new())?;
        if flow.heap.is_written_behind(&flow.reached) {
            return Err("a property is written on a prototype".into());
        }
        Ok(flow)
    }

    /// How many calls lie in each other at most. The interpreter has a limit for it, so a function that calls itself is
    /// not translated.
    fn depth_from(&self, index: usize, above: &mut Vec<usize>) -> Result<usize, Refused> {
        if above.contains(&index) {
            return Err("a function that calls itself".into());
        }
        above.push(index);
        let mut deepest = 0;
        let mut seen = Vec::new();
        for op in self.instances[index]
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
        {
            if let Op::Call(_, _, called, _) = op
                && !seen.contains(called)
            {
                seen.push(*called);
                deepest = deepest.max(self.depth_from(*called, above)?);
            }
        }
        above.pop();
        Ok(deepest + 1)
    }

    /// The instance of a function for these arguments. Its arguments get at least these kinds.
    fn instance(
        &mut self,
        function: usize,
        this: Kind,
        arguments: Vec<Kind>,
    ) -> Result<usize, Refused> {
        let node = |kind: &Kind| match kind {
            Kind::Node(node) => Some(*node),
            _ => None,
        };
        let called = Called {
            function,
            this: node(&this),
            arguments: arguments.iter().map(node).collect(),
        };
        let clean = |kind: Kind| match kind {
            Kind::Bool(value, ..) => Kind::Bool(value, Facts::default(), Facts::default()),
            kind => kind,
        };
        if let Some(index) = self
            .instances
            .iter()
            .position(|instance| instance.called == called)
        {
            let instance = &mut self.instances[index];
            let visits = instance.argument_visits;
            let mut wider = false;
            let mut widen = |old: &mut Kind, new: Kind| {
                let mut joined = old.join(&clean(new));
                if joined != *old {
                    if visits > 4 {
                        joined = joined.widened(old);
                    }
                    *old = joined;
                    wider = true;
                }
            };
            widen(&mut instance.this, this);
            for (old, new) in instance.arguments.iter_mut().zip(arguments) {
                widen(old, new);
            }
            if wider {
                instance.argument_visits += 1;
                self.changed = true;
            }
            return Ok(index);
        }
        if self.instances.len() >= MOST_INSTANCES {
            return Err("too many functions".into());
        }
        let What::Function(code) = &self.heap.nodes[function].what else {
            return Err("not a function".into());
        };
        let code = code.clone();
        let name = || code.name().to_std_string_escaped();
        if code.late.is_some() {
            return Err(format!("{} has not run yet", name()));
        }
        if code.is_async()
            || code.is_generator()
            || code.is_class_constructor()
            || code.below_direct_eval()
        {
            return Err(format!("{} is of another kind", name()));
        }
        let Live::Object(object) = &self.reached.nodes[function] else {
            return Err("not a function".into());
        };
        let outer = object
            .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
            .map_or(0, |function| function.environments.len() as u32);

        let (instructions, starts) = decode(&code);
        let registers = code.register_count as usize;
        let mut size = registers + STACK + 1 + arguments.len();
        let mut variables = FxHashMap::default();
        for binding in &code.bindings {
            if let BindingLocatorScope::Stack(scope) = binding.scope()
                && scope >= outer
            {
                variables
                    .entry((scope, binding.binding_index()))
                    .or_insert_with(|| {
                        size += 1;
                        size - 1
                    });
            }
        }
        let count = starts.len();
        self.instances.push(Instance {
            called,
            code,
            instructions: Rc::new(instructions),
            starts: Rc::new(starts),
            blocks: vec![Block::default(); count],
            this: clean(this),
            arguments: arguments.into_iter().map(clean).collect(),
            argument_visits: 0,
            returned: None,
            variables,
            outer,
            registers,
            size,
        });
        self.changed = true;
        Ok(self.instances.len() - 1)
    }

    fn first_state(&self, index: usize) -> State {
        let instance = &self.instances[index];
        let mut kinds = vec![Kind::Undefined; instance.size];
        for (i, kind) in instance.arguments.iter().enumerate() {
            kinds[instance.argument_at(i)] = kind.clone();
        }
        for at in instance.variables.values() {
            kinds[*at] = Kind::Unset;
        }
        let code = &instance.code;
        let mut depth = instance.outer;
        if code.has_binding_identifier() {
            if let Some(at) = instance.variables.get(&(depth, 0)) {
                kinds[*at] = Kind::Node(instance.called.function);
            }
            depth += 1;
        }
        if code.has_function_scope() {
            depth += 1;
        }
        State {
            kinds,
            stack: 0,
            depth,
            locators: Vec::new(),
        }
    }

    /// Goes through the blocks of a function until nothing in it changes. `write`: the kinds are at rest, and the steps
    /// are kept.
    fn look_at(&mut self, index: usize, write: bool) -> Result<(), Refused> {
        let count = self.instances[index].blocks.len();
        let first = self.first_state(index);
        self.enter(index, 0, first, false);
        // What is outside of the function may have changed, so each block is looked at once at least.
        let mut dirty = vec![true; count];
        while let Some(block) = dirty.iter().position(|dirty| *dirty) {
            dirty[block] = false;
            let Some(state) = self.instances[index].blocks[block].before.clone() else {
                continue;
            };
            self.steps += 1;
            if self.steps > MOST_STEPS {
                return Err("too large".into());
            }
            let (ops, end, edges) = self.block(index, block, state);
            for (target, state) in edges {
                let target = self.instances[index]
                    .block_at(target)
                    .ok_or("a jump into an instruction")?;
                if self.enter(index, target, state, target <= block) {
                    if write {
                        return Err("the kinds do not come to rest".into());
                    }
                    dirty[target] = true;
                    // Another way into the block can say something new now, so everything is looked at once more.
                    self.changed = true;
                }
            }
            if write {
                let block = &mut self.instances[index].blocks[block];
                block.ops = ops;
                block.end = Some(end);
            }
        }
        Ok(())
    }

    /// Adds a way into a block. Whether that made its state wider.
    fn enter(&mut self, index: usize, block: usize, state: State, back: bool) -> bool {
        let block = &mut self.instances[index].blocks[block];
        block.is_back |= back;
        let Some(before) = &block.before else {
            block.before = Some(state);
            return true;
        };
        let joined = join(before, &state, block.visits, block.is_back);
        if joined == *before {
            return false;
        }
        block.visits += 1;
        block.before = Some(joined);
        true
    }

    fn block(
        &mut self,
        index: usize,
        block: usize,
        mut state: State,
    ) -> (Vec<Op>, End, Vec<(usize, State)>) {
        let instructions = self.instances[index].instructions.clone();
        let starts = self.instances[index].starts.clone();
        let mut ops = Vec::new();
        let first = instructions
            .binary_search_by_key(&starts[block], |decoded| decoded.at)
            .unwrap_or(0);
        for decoded in &instructions[first..] {
            if decoded.at != starts[block] && starts.binary_search(&decoded.at).is_ok() {
                let edges = vec![(decoded.at, state)];
                let target = self.instances[index].block_at(decoded.at).unwrap_or(0);
                return (ops, End::Jump(target), edges);
            }
            let next = match self.step(index, decoded, &mut state, &mut ops) {
                Ok(next) => next,
                Err(reason) => {
                    let name = self.instances[index].name();
                    let reason = format!("{name} at {:06x}: {reason}", decoded.at);
                    return (ops, End::Bail(reason), Vec::new());
                }
            };
            match next {
                Next::Go => {}
                Next::Wait => return (ops, End::Bail("a call that never returns".into()), vec![]),
                Next::End(mut end, edges) => {
                    let number = |target: &mut usize| {
                        *target = self.instances[index].block_at(*target).unwrap_or(0);
                    };
                    match &mut end {
                        End::Jump(target) => number(target),
                        End::If(_, yes, no) => {
                            number(yes);
                            number(no);
                        }
                        End::Switch(_, _, targets, other) => {
                            targets.iter_mut().for_each(number);
                            *other = self.instances[index].block_at(*other).unwrap_or(0);
                        }
                        End::Return(_) | End::Bail(_) => {}
                    }
                    return (ops, end, edges);
                }
            }
        }
        (ops, End::Bail("the end of the code".into()), Vec::new())
    }

    /// The property `name` of a value.
    fn property(&mut self, object: &Kind, name: &JsString) -> Result<usize, Refused> {
        let Kind::Node(node) = object else {
            return Err(format!("a property of {object:?}"));
        };
        if self.heap.nodes.len() > MOST_NODES {
            return Err("too many objects".into());
        }
        self.heap.place(
            *node,
            &Key::Name(name.clone()),
            || name.to_std_string_escaped(),
            self.entry,
            &mut self.reached,
            self.learned,
        )
    }

    /// Where a variable is: in the function (`Ok`), or outside (`Err`).
    fn variable(&mut self, index: usize, binding: usize) -> Result<Result<usize, usize>, Refused> {
        let instance = &self.instances[index];
        let locator = instance.code.bindings[binding].clone();
        let (route, label) = match locator.scope() {
            BindingLocatorScope::Stack(scope) if scope >= instance.outer => {
                return Ok(Ok(instance.variables[&(scope, locator.binding_index())]));
            }
            BindingLocatorScope::Stack(scope) => {
                let function = instance.called.function;
                let label = format!("{}'s {scope}", self.heap.nodes[function].label);
                let Live::Object(object) = &self.reached.nodes[function] else {
                    return Err("not a function".into());
                };
                let variables = object
                    .downcast_ref::<crate::builtins::function::OrdinaryFunction>()
                    .and_then(|function| function.environments.unchanged_at(scope as usize))
                    .ok_or("variables that an eval or a with can change")?;
                let node = self.heap.node(
                    Route::Variables(function, scope as usize),
                    &Live::Variables(variables),
                    || label,
                    &mut self.reached,
                );
                return self
                    .heap
                    .place(
                        node,
                        &Key::Variable(locator.binding_index()),
                        || locator.name().to_std_string_escaped(),
                        self.entry,
                        &mut self.reached,
                        self.learned,
                    )
                    .map(Err);
            }
            BindingLocatorScope::GlobalDeclarative | BindingLocatorScope::GlobalObject => {
                let declared = self.entry.realm.find_declared_name(locator.name());
                match declared {
                    Some(at) => (Ok(at), "let"),
                    None => (Err(()), "global"),
                }
            }
        };
        let name = || locator.name().to_std_string_escaped();
        let (node, key) = match route {
            Ok(at) => {
                let live = Live::Variables(self.entry.realm.environment().clone());
                let route = Route::GlobalVariables;
                let node = self
                    .heap
                    .node(route, &live, || label.into(), &mut self.reached);
                (node, Key::Variable(at))
            }
            Err(()) => {
                let live = Live::Object(self.entry.realm.global_object().clone());
                let route = Route::GlobalObject;
                let node = self
                    .heap
                    .node(route, &live, || label.into(), &mut self.reached);
                (node, Key::Name(locator.name().clone()))
            }
        };
        let place = self.heap.place(
            node,
            &key,
            name,
            self.entry,
            &mut self.reached,
            self.learned,
        )?;
        if self.heap.places[place].may_be_absent {
            return Err(format!("{} is not defined", name()));
        }
        Ok(Err(place))
    }

    fn load(&mut self, place: usize, to: usize, state: &mut State, ops: &mut Vec<Op>) {
        let place_kind = match self.heap.places[place].held {
            Held::Node(node) => Kind::Node(node),
            Held::Scalar(class) => class.kind(),
        };
        ops.push(Op::LoadPlace(to, place_kind.clone(), place));
        state.set(to, place_kind);
    }

    fn store(&mut self, place: usize, value: Use, ops: &mut Vec<Op>) -> Result<(), Refused> {
        let held = &mut self.heap.places[place];
        let label = &held.label;
        if held.inherited {
            return Err(format!("{label} is stored and is on a prototype"));
        }
        if let (Route::GlobalVariables, Key::Variable(at)) =
            (&self.heap.nodes[held.node].route, &held.key)
            && self.entry.realm.global_names().is_immutable(*at)
        {
            return Err(format!("{label} is a const"));
        }
        let Held::Scalar(class) = held.held else {
            return Err(format!("{label} holds an object and is stored"));
        };
        let both = class.join(Class::of(&value.kind));
        if both == Class::Other {
            return Err(format!("{label} gets another kind: {:?}", value.kind));
        }
        if both != class || !held.written {
            held.held = Held::Scalar(both);
            held.written = true;
            self.changed = true;
        }
        ops.push(Op::StorePlace(place, value));
        Ok(())
    }

    /// The number of elements of an array: the analysis knows no better bound than that of an array.
    fn get_by_name(
        &mut self,
        object: &Kind,
        name: &JsString,
        to: usize,
        state: &mut State,
        ops: &mut Vec<Op>,
    ) -> Result<(), Refused> {
        if let Kind::Node(node) = object
            && *name == js_string!("length")
        {
            match self.heap.nodes[*node].what {
                What::Array => {
                    self.heap.elements(*node, &self.reached, self.learned)?;
                    let kind = Kind::int(0, 1 << 28);
                    ops.push(Op::Length(to, kind.clone(), *node));
                    state.set(to, kind);
                    return Ok(());
                }
                What::Text => {
                    let kind = Kind::int(0, 1 << 30);
                    ops.push(Op::TextLength(to, kind.clone(), *node));
                    state.set(to, kind);
                    return Ok(());
                }
                _ => {}
            }
        }
        let place = self.property(object, name)?;
        self.load(place, to, state, ops);
        Ok(())
    }

    fn get_by_value(
        &mut self,
        object: &Kind,
        key: &Use,
        to: usize,
        state: &mut State,
        ops: &mut Vec<Op>,
    ) -> Result<(), Refused> {
        if let Kind::Text(name) = &key.kind {
            return self.get_by_name(object, name, to, state, ops);
        }
        let Kind::Node(node) = object else {
            return Err(format!("an element of {object:?}"));
        };
        if !matches!(key.kind, Kind::Int(_) | Kind::Double) {
            return Err(format!("the element {:?}", key.kind));
        }
        let elements = self.heap.elements(*node, &self.reached, self.learned)?;
        let kind = self.heap.elements[elements].class.kind();
        if kind == Kind::Mixed {
            return Err(format!(
                "{} are not numbers",
                self.heap.elements[elements].label
            ));
        }
        ops.push(Op::LoadElement(to, kind.clone(), elements, key.clone()));
        state.set(to, kind);
        Ok(())
    }

    fn set_by_value(
        &mut self,
        object: &Kind,
        key: Use,
        value: Use,
        ops: &mut Vec<Op>,
    ) -> Result<(), Refused> {
        if let Kind::Text(name) = &key.kind {
            if *name == js_string!("length") {
                return Err("the length of an array is stored".into());
            }
            let place = self.property(object, name)?;
            return self.store(place, value, ops);
        }
        let Kind::Node(node) = object else {
            return Err(format!("an element of {object:?}"));
        };
        if !matches!(key.kind, Kind::Int(_) | Kind::Double) {
            return Err(format!("the element {:?}", key.kind));
        }
        let index = self.element_to_store(*node, &value)?;
        ops.push(Op::StoreElement(index, key, value));
        Ok(())
    }

    /// The elements of an array that gets this value.
    fn element_to_store(&mut self, node: usize, value: &Use) -> Result<usize, Refused> {
        let index = self.heap.elements(node, &self.reached, self.learned)?;
        let elements = &mut self.heap.elements[index];
        let both = elements.class.join(Class::of(&value.kind));
        if both == Class::Other {
            return Err(format!("{} get {:?}", elements.label, value.kind));
        }
        if both != elements.class || !elements.written {
            elements.class = both;
            elements.written = true;
            self.changed = true;
        }
        Ok(index)
    }

    fn call(
        &mut self,
        index: usize,
        count: usize,
        state: &mut State,
        ops: &mut Vec<Op>,
    ) -> Stepped {
        let instance = &self.instances[index];
        if state.stack < count + 2 {
            return Err("a call without its function".into());
        }
        let base = state.stack - count - 2;
        let at = |slot: usize| instance.stack_at(base + slot);
        let this = state.get(at(0));
        let function = state.get(at(1));
        let arguments: Vec<Use> = (0..count).map(|i| state.get(at(2 + i))).collect();
        let to = at(0);
        state.stack = base + 1;
        let Kind::Node(node) = function.kind else {
            return Err(format!("a call of {:?}", function.kind));
        };
        let kind = match self.heap.nodes[node].what.clone() {
            What::Function(_) => {
                let kinds = arguments.iter().map(|value| value.kind.clone()).collect();
                let called = self.instance(node, this.kind, kinds)?;
                let Some(kind) = self.instances[called].returned.clone() else {
                    return Ok(Next::Wait);
                };
                ops.push(Op::Call(to, kind.clone(), called, arguments));
                kind
            }
            What::Builtin(Builtin::CharCodeAt) => {
                let Kind::Node(text) = this.kind else {
                    return Err(format!("charCodeAt of {:?}", this.kind));
                };
                if !matches!(self.heap.nodes[text].what, What::Text) {
                    return Err("charCodeAt of an object".into());
                }
                let Some(place) = arguments
                    .into_iter()
                    .next()
                    .filter(|value| matches!(value.kind, Kind::Int(_)))
                else {
                    return Err("charCodeAt without a whole number".into());
                };
                let kind = Kind::int(0, 65535);
                ops.push(Op::CharCode(to, kind.clone(), text, place));
                kind
            }
            What::Builtin(Builtin::Push) => {
                let (Kind::Node(array), [value]) = (&this.kind, arguments.as_slice()) else {
                    return Err("push of something else than one value".into());
                };
                let elements = self.element_to_store(*array, value)?;
                let kind = Kind::int(0, 1 << 28);
                ops.push(Op::Push(to, kind.clone(), elements, value.clone()));
                kind
            }
            What::Builtin(builtin) => {
                let kind = math(builtin, &arguments)?;
                ops.push(Op::Math(to, kind.clone(), builtin, arguments));
                kind
            }
            _ => {
                let label = &self.heap.nodes[node].label;
                return Err(format!("a call of {label}"));
            }
        };
        state.set(to, kind);
        Ok(Next::Go)
    }

    #[allow(clippy::too_many_lines)]
    fn step(
        &mut self,
        index: usize,
        decoded: &Decoded,
        state: &mut State,
        ops: &mut Vec<Op>,
    ) -> Stepped {
        use Instruction as I;
        let r = |register: &RegisterOperand| usize::from(*register);
        let constant = |state: &mut State, ops: &mut Vec<Op>, to: usize, kind: Kind| {
            // A double that is always the same is kept like any other.
            if matches!(kind, Kind::Double) {
                return Err("a constant without a value".to_owned());
            }
            // It comes from no register: the old value of this one is not read.
            let value = Use {
                at: usize::MAX,
                kind: kind.clone(),
            };
            ops.push(Op::Copy(to, kind.clone(), value));
            state.set(to, kind);
            Ok(Next::Go)
        };
        let go = |target: u32| target as usize;
        macro_rules! arith {
            ($op:expr, $dst:expr, $lhs:expr, $rhs:expr) => {{
                let (a, b) = ($lhs, $rhs);
                let kind = arith($op, &a.kind, &b.kind)?;
                ops.push(Op::Arith(r($dst), kind.clone(), $op, a, b));
                state.set(r($dst), kind);
                Ok(Next::Go)
            }};
        }
        macro_rules! bits {
            ($op:expr, $dst:expr, $lhs:expr, $rhs:expr) => {{
                let (a, b) = ($lhs, $rhs);
                let kind = bits($op, &a.kind, &b.kind)?;
                ops.push(Op::Bits(r($dst), kind.clone(), $op, a, b));
                state.set(r($dst), kind);
                Ok(Next::Go)
            }};
        }
        macro_rules! compare {
            ($op:expr, $dst:expr, $lhs:expr, $rhs:expr) => {{
                let (a, b) = (state.get(r($lhs)), state.get(r($rhs)));
                comparable(&a.kind, &b.kind)?;
                let (yes, no) = facts($op, &a, &b);
                let value = match (&yes, &no) {
                    (None, _) => Some(false),
                    (_, None) => Some(true),
                    _ => None,
                };
                let kind = Kind::Bool(value, yes.unwrap_or_default(), no.unwrap_or_default());
                ops.push(Op::Compare(r($dst), kind.clone(), $op, a, b));
                state.set(r($dst), kind);
                Ok(Next::Go)
            }};
        }
        macro_rules! equality {
            ($dst:expr, $lhs:expr, $rhs:expr, $strict:expr, $not:expr) => {{
                let (a, b) = (state.get(r($lhs)), state.get(r($rhs)));
                match self.known_equal(&a.kind, &b.kind, $strict)? {
                    Some(equal) => constant(state, ops, r($dst), Kind::known_bool(equal != $not)),
                    None if $not => compare!(Compare::NotEqual, $dst, $lhs, $rhs),
                    None => compare!(Compare::Equal, $dst, $lhs, $rhs),
                }
            }};
        }
        macro_rules! jump_unless {
            ($op:expr, $address:expr, $lhs:expr, $rhs:expr) => {{
                let (a, b) = (state.get(r($lhs)), state.get(r($rhs)));
                comparable(&a.kind, &b.kind)?;
                let (yes, no) = facts($op, &a, &b);
                Ok(branch(
                    state,
                    Test::Compare($op, a, b),
                    (decoded.next, yes),
                    (go(u32::from(*$address)), no),
                ))
            }};
        }
        let number = |value: u32| Use {
            at: usize::MAX,
            kind: Kind::int(i64::from(value as i32), i64::from(value as i32)),
        };
        match &decoded.instruction {
            I::IncrementLoopIteration | I::CheckReturn => Ok(Next::Go),
            I::StoreZero { dst } => constant(state, ops, r(dst), Kind::int(0, 0)),
            I::StoreOne { dst } => constant(state, ops, r(dst), Kind::int(1, 1)),
            I::StoreInt8 { dst, value } => constant(
                state,
                ops,
                r(dst),
                Kind::int((*value).into(), (*value).into()),
            ),
            I::StoreInt16 { dst, value } => constant(
                state,
                ops,
                r(dst),
                Kind::int((*value).into(), (*value).into()),
            ),
            I::StoreInt32 { dst, value } => constant(
                state,
                ops,
                r(dst),
                Kind::int((*value).into(), (*value).into()),
            ),
            I::StoreFloat { dst, value } => self.double(f64::from(*value), r(dst), state, ops),
            I::StoreDouble { dst, value } => self.double(*value, r(dst), state, ops),
            I::StoreNan { dst } => self.double(f64::NAN, r(dst), state, ops),
            I::StorePositiveInfinity { dst } => self.double(f64::INFINITY, r(dst), state, ops),
            I::StoreNegativeInfinity { dst } => self.double(f64::NEG_INFINITY, r(dst), state, ops),
            I::StoreNull { dst } => constant(state, ops, r(dst), Kind::Null),
            I::StoreUndefined { dst } => constant(state, ops, r(dst), Kind::Undefined),
            I::StoreTrue { dst } => constant(state, ops, r(dst), Kind::known_bool(true)),
            I::StoreFalse { dst } => constant(state, ops, r(dst), Kind::known_bool(false)),
            I::StoreLiteral { dst, index: at } => {
                let constants = &self.instances[index].code.constants;
                let crate::vm::Constant::String(text) = &constants[usize::from(*at)] else {
                    return Err("a BigInt".into());
                };
                let kind = Kind::Text(text.clone());
                constant(state, ops, r(dst), kind)
            }
            I::Move { dst, src } => self.copy(state.get(r(src)), r(dst), state, ops),
            I::SetAccumulator { src } => {
                let to = self.instances[index].returned_at();
                self.copy(state.get(r(src)), to, state, ops)
            }
            I::SetRegisterFromAccumulator { dst } => {
                let from = self.instances[index].returned_at();
                self.copy(state.get(from), r(dst), state, ops)
            }
            I::PushFromRegister { src } | I::PushTemporary { src } => {
                if state.stack == STACK {
                    return Err("too much on the stack".into());
                }
                let to = self.instances[index].stack_at(state.stack);
                state.stack += 1;
                self.copy(state.get(r(src)), to, state, ops)
            }
            I::PopIntoRegister { dst } => {
                state.stack = state.stack.checked_sub(1).ok_or("an empty stack")?;
                let from = self.instances[index].stack_at(state.stack);
                self.copy(state.get(from), r(dst), state, ops)
            }
            I::Pop => {
                state.stack = state.stack.checked_sub(1).ok_or("an empty stack")?;
                Ok(Next::Go)
            }
            I::GetArgument { index: at, dst } => {
                let instance = &self.instances[index];
                let at = usize::from(*at);
                if at >= instance.arguments.len() {
                    return constant(state, ops, r(dst), Kind::Undefined);
                }
                let from = instance.argument_at(at);
                self.copy(state.get(from), r(dst), state, ops)
            }
            I::This { dst } => {
                let instance = &self.instances[index];
                if instance.code.this_mode == crate::builtins::function::ThisMode::Lexical {
                    return Err("the this of an arrow function".into());
                }
                let kind = match &instance.this {
                    kind @ Kind::Node(_) => kind.clone(),
                    kind if instance.code.strict()
                        && matches!(kind, Kind::Undefined | Kind::Null) =>
                    {
                        kind.clone()
                    }
                    Kind::Undefined | Kind::Null => {
                        let live = Live::Object(self.entry.realm.global_this().clone());
                        let label = || "globalThis".into();
                        let node =
                            self.heap
                                .node(Route::GlobalThis, &live, label, &mut self.reached);
                        Kind::Node(node)
                    }
                    kind => return Err(format!("a this that is {kind:?}")),
                };
                if let Kind::Node(node) = kind
                    && matches!(self.heap.nodes[node].what, What::Text)
                    && !self.instances[index].code.strict()
                {
                    return Err("a text as this".into());
                }
                constant(state, ops, r(dst), kind)
            }
            I::GetFunctionObject { function_object } => {
                let kind = Kind::Node(self.instances[index].called.function);
                constant(state, ops, r(function_object), kind)
            }

            I::Add { dst, lhs, rhs } => {
                arith!(Arith::Add, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::Sub { dst, lhs, rhs } => {
                arith!(Arith::Sub, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::Mul { dst, lhs, rhs } => {
                arith!(Arith::Mul, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::Div { dst, lhs, rhs } => {
                arith!(Arith::Div, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::Mod { dst, lhs, rhs } => {
                arith!(Arith::Mod, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::AddInt { dst, lhs, rhs } => {
                arith!(Arith::Add, dst, state.get(r(lhs)), number(*rhs))
            }
            I::SubInt { dst, lhs, rhs } => {
                arith!(Arith::Sub, dst, state.get(r(lhs)), number(*rhs))
            }
            I::Inc { dst, src } | I::Dec { dst, src } => {
                let value = state.get(r(src));
                let kind = value.kind.number().ok_or("++ of something else")?;
                // `src` becomes a number first.
                if kind != value.kind {
                    ops.push(Op::Copy(r(src), kind.clone(), value));
                    state.set(r(src), kind);
                }
                let op = if matches!(decoded.instruction, I::Inc { .. }) {
                    Arith::Add
                } else {
                    Arith::Sub
                };
                arith!(op, dst, state.get(r(src)), number(1))
            }
            I::Pos { value } => {
                let from = state.get(r(value));
                let kind = from.kind.number().ok_or("+ of something else")?;
                ops.push(Op::Copy(r(value), kind.clone(), from));
                state.set(r(value), kind);
                Ok(Next::Go)
            }
            I::Neg { value } => {
                let from = state.get(r(value));
                let kind = match from.kind.number().ok_or("- of something else")? {
                    Kind::Int(range) => Kind::Int(Range {
                        step: range.step,
                        lo: -range.hi,
                        hi: -range.lo,
                        minus_zero: range.lo <= 0 && range.hi >= 0,
                    }),
                    kind => kind,
                };
                ops.push(Op::Neg(r(value), kind.clone(), from));
                state.set(r(value), kind);
                Ok(Next::Go)
            }
            I::BitAnd { dst, lhs, rhs } => {
                bits!(Bits::And, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::BitOr { dst, lhs, rhs } => {
                bits!(Bits::Or, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::BitXor { dst, lhs, rhs } => {
                bits!(Bits::Xor, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::ShiftLeft { dst, lhs, rhs } => {
                bits!(Bits::Shl, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::ShiftRight { dst, lhs, rhs } => {
                bits!(Bits::Shr, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::UnsignedShiftRight { dst, lhs, rhs } => {
                bits!(Bits::Ushr, dst, state.get(r(lhs)), state.get(r(rhs)))
            }
            I::BitAndInt { dst, lhs, rhs } => {
                bits!(Bits::And, dst, state.get(r(lhs)), number(*rhs))
            }
            I::ShiftLeftInt { dst, lhs, rhs } => {
                bits!(Bits::Shl, dst, state.get(r(lhs)), number(*rhs))
            }
            I::ShiftRightInt { dst, lhs, rhs } => {
                bits!(Bits::Shr, dst, state.get(r(lhs)), number(*rhs))
            }
            I::UnsignedShiftRightInt { dst, lhs, rhs } => {
                bits!(Bits::Ushr, dst, state.get(r(lhs)), number(*rhs))
            }
            I::BitNot { value } => bits!(Bits::Xor, value, state.get(r(value)), number(u32::MAX)),

            I::LessThan { dst, lhs, rhs } => compare!(Compare::Less, dst, lhs, rhs),
            I::LessThanOrEq { dst, lhs, rhs } => compare!(Compare::LessOrEqual, dst, lhs, rhs),
            I::GreaterThan { dst, lhs, rhs } => compare!(Compare::Greater, dst, lhs, rhs),
            I::GreaterThanOrEq { dst, lhs, rhs } => {
                compare!(Compare::GreaterOrEqual, dst, lhs, rhs)
            }
            I::Eq { dst, lhs, rhs } => equality!(dst, lhs, rhs, false, false),
            I::NotEq { dst, lhs, rhs } => equality!(dst, lhs, rhs, false, true),
            I::StrictEq { dst, lhs, rhs } => equality!(dst, lhs, rhs, true, false),
            I::StrictNotEq { dst, lhs, rhs } => equality!(dst, lhs, rhs, true, true),
            I::TypeOf { value } => {
                let from = state.get(r(value));
                let text = match &from.kind {
                    Kind::Undefined => "undefined",
                    Kind::Null => "object",
                    Kind::Bool(..) => "boolean",
                    Kind::Int(_) | Kind::Double => "number",
                    Kind::Text(_) => "string",
                    Kind::Node(node) => match self.heap.nodes[*node].what {
                        What::Text => "string",
                        What::Function(_) | What::Builtin(_) => "function",
                        What::Plain | What::Array => "object",
                        _ => return Err("typeof of an unknown object".into()),
                    },
                    Kind::Unset | Kind::Mixed => return Err("typeof of several kinds".into()),
                };
                constant(state, ops, r(value), Kind::Text(js_string!(text)))
            }
            I::LogicalNot { value } => {
                let from = state.get(r(value));
                let kind = match self.truth(&from.kind)? {
                    Kind::Bool(known, yes, no) => Kind::Bool(known.map(|known| !known), no, yes),
                    _ => Kind::bool(),
                };
                ops.push(Op::Truth(r(value), kind.clone(), from, true));
                state.set(r(value), kind);
                Ok(Next::Go)
            }

            I::GetPropertyByName {
                dst,
                value,
                ic_index,
            }
            | I::GetLengthProperty {
                dst,
                value,
                ic_index,
            } => {
                let name = self.instances[index].code.ic[usize::from(*ic_index)]
                    .name
                    .clone();
                let object = state.get(r(value)).kind;
                self.get_by_name(&object, &name, r(dst), state, ops)?;
                Ok(Next::Go)
            }
            I::SetPropertyByName {
                value,
                object,
                ic_index,
            } => {
                let name = self.instances[index].code.ic[usize::from(*ic_index)]
                    .name
                    .clone();
                let object = state.get(r(object)).kind;
                let key = Use {
                    at: usize::MAX,
                    kind: Kind::Text(name),
                };
                self.set_by_value(&object, key, state.get(r(value)), ops)?;
                Ok(Next::Go)
            }
            I::GetPropertyByValue {
                dst,
                key,
                receiver,
                object,
            }
            | I::GetPropertyByValuePush {
                dst,
                key,
                receiver,
                object,
            } => {
                let of = state.get(r(object)).kind;
                if of != state.get(r(receiver)).kind {
                    return Err("another receiver".into());
                }
                let key = state.get(r(key));
                self.get_by_value(&of, &key, r(dst), state, ops)?;
                Ok(Next::Go)
            }
            I::SetPropertyByValue {
                value,
                key,
                receiver,
                object,
            } => {
                let of = state.get(r(object)).kind;
                if of != state.get(r(receiver)).kind {
                    return Err("another receiver".into());
                }
                self.set_by_value(&of, state.get(r(key)), state.get(r(value)), ops)?;
                Ok(Next::Go)
            }

            I::GetName { dst, binding_index }
            | I::GetNameGlobal {
                dst, binding_index, ..
            } => {
                self.read_variable(index, usize::from(*binding_index), r(dst), state, ops)?;
                Ok(Next::Go)
            }
            I::GetNameAndLocator { dst, binding_index } => {
                let binding = usize::from(*binding_index);
                self.read_variable(index, binding, r(dst), state, ops)?;
                state.locators.push(binding);
                Ok(Next::Go)
            }
            I::GetLocator { binding_index } => {
                state.locators.push(usize::from(*binding_index));
                Ok(Next::Go)
            }
            I::PopLocator => {
                state.locators.pop();
                Ok(Next::Go)
            }
            I::SetNameByLocator { src } => {
                let binding = state.locators.pop().ok_or("no name")?;
                self.write_variable(index, binding, state.get(r(src)), state, ops)?;
                Ok(Next::Go)
            }
            I::SetName { src, binding_index } | I::SetVarName { src, binding_index } => {
                let binding = usize::from(*binding_index);
                self.write_variable(index, binding, state.get(r(src)), state, ops)?;
                Ok(Next::Go)
            }
            I::DefInitVar { src, binding_index } | I::PutLexicalValue { src, binding_index } => {
                let Ok(at) = self.variable(index, usize::from(*binding_index))? else {
                    return Err("a variable is made outside".into());
                };
                self.copy(state.get(r(src)), at, state, ops)
            }
            I::DefVar { binding_index } => {
                let Ok(at) = self.variable(index, usize::from(*binding_index))? else {
                    return Err("a variable is made outside".into());
                };
                match state.kinds[at] {
                    Kind::Unset => constant(state, ops, at, Kind::Undefined),
                    Kind::Mixed => Err("a variable that may be there".into()),
                    _ => Ok(Next::Go),
                }
            }
            I::PushScope { .. } => {
                let depth = state.depth;
                for ((scope, _), at) in &self.instances[index].variables {
                    if *scope == depth {
                        state.set(*at, Kind::Unset);
                    }
                }
                state.depth += 1;
                Ok(Next::Go)
            }
            I::PopEnvironment => {
                state.depth -= 1;
                Ok(Next::Go)
            }

            I::Call { argument_count } => {
                self.call(index, usize::from(*argument_count), state, ops)
            }

            I::Jump { address } => {
                let target = go(u32::from(*address));
                Ok(Next::End(End::Jump(target), vec![(target, state.clone())]))
            }
            I::JumpIfTrue { address, value } | I::LogicalOr { address, value } => {
                let value = state.get(r(value));
                let (yes, no) = split(&self.truth(&value.kind)?);
                Ok(branch(
                    state,
                    Test::Truth(value),
                    (go(u32::from(*address)), yes),
                    (decoded.next, no),
                ))
            }
            I::JumpIfFalse { address, value } | I::LogicalAnd { address, value } => {
                let value = state.get(r(value));
                let (yes, no) = split(&self.truth(&value.kind)?);
                Ok(branch(
                    state,
                    Test::Truth(value),
                    (decoded.next, yes),
                    (go(u32::from(*address)), no),
                ))
            }
            I::JumpIfNotUndefined { address, value } => {
                let is = match state.get(r(value)).kind {
                    Kind::Unset | Kind::Mixed => return Err("several kinds".into()),
                    kind => kind == Kind::Undefined,
                };
                let target = if is {
                    decoded.next
                } else {
                    go(u32::from(*address))
                };
                Ok(Next::End(End::Jump(target), vec![(target, state.clone())]))
            }
            I::JumpIfNullOrUndefined { address, value } | I::Coalesce { address, value } => {
                let is = match state.get(r(value)).kind {
                    Kind::Unset | Kind::Mixed => return Err("several kinds".into()),
                    kind => matches!(kind, Kind::Undefined | Kind::Null),
                };
                // `??` goes on with what follows if there is no value.
                let jumps = if matches!(decoded.instruction, I::Coalesce { .. }) {
                    !is
                } else {
                    is
                };
                let target = if jumps {
                    go(u32::from(*address))
                } else {
                    decoded.next
                };
                Ok(Next::End(End::Jump(target), vec![(target, state.clone())]))
            }
            I::JumpIfNotLessThan { address, lhs, rhs } => {
                jump_unless!(Compare::Less, address, lhs, rhs)
            }
            I::JumpIfNotLessThanOrEqual { address, lhs, rhs } => {
                jump_unless!(Compare::LessOrEqual, address, lhs, rhs)
            }
            I::JumpIfNotGreaterThan { address, lhs, rhs } => {
                jump_unless!(Compare::Greater, address, lhs, rhs)
            }
            I::JumpIfNotGreaterThanOrEqual { address, lhs, rhs } => {
                jump_unless!(Compare::GreaterOrEqual, address, lhs, rhs)
            }
            I::JumpIfNotEqual { address, lhs, rhs } => {
                let (a, b) = (state.get(r(lhs)), state.get(r(rhs)));
                if !matches!((&a.kind, &b.kind), (Kind::Int(_), Kind::Int(_))) {
                    return Err("a jump by other values than whole numbers".into());
                }
                jump_unless!(Compare::Equal, address, lhs, rhs)
            }
            I::Case {
                address,
                value,
                condition,
            } => {
                let (a, b) = (state.get(r(value)), state.get(r(condition)));
                let target = go(u32::from(*address));
                match self.known_equal(&a.kind, &b.kind, true)? {
                    Some(equal) => {
                        let target = if equal { target } else { decoded.next };
                        Ok(Next::End(End::Jump(target), vec![(target, state.clone())]))
                    }
                    None => {
                        let (yes, no) = facts(Compare::Equal, &a, &b);
                        Ok(branch(
                            state,
                            Test::Compare(Compare::Equal, a, b),
                            (target, yes),
                            (decoded.next, no),
                        ))
                    }
                }
            }
            I::SwitchTable { value, low, count } => {
                let value = state.get(r(value));
                // The jumps that follow are of one size, and the last one is for all other values.
                let entry = |i: u32| decoded.next + i as usize * 5;
                match &value.kind {
                    Kind::Int(range) => {
                        let inside = |i: u32| {
                            let case = i64::from(*low) + i64::from(i);
                            case >= range.lo && case <= range.hi
                        };
                        let edges = (0..*count)
                            .filter(|i| inside(*i))
                            .chain([*count])
                            .map(|i| (entry(i), state.clone()))
                            .collect();
                        // A case that cannot be goes where the others go.
                        let targets = (0..*count)
                            .map(|i| entry(if inside(i) { i } else { *count }))
                            .collect();
                        Ok(Next::End(
                            End::Switch(value.clone(), *low, targets, entry(*count)),
                            edges,
                        ))
                    }
                    Kind::Double | Kind::Mixed | Kind::Unset => {
                        Err("a switch over several kinds".into())
                    }
                    _ => Ok(Next::End(
                        End::Jump(entry(*count)),
                        vec![(entry(*count), state.clone())],
                    )),
                }
            }
            I::Return => {
                let from = self.instances[index].returned_at();
                self.give_back(index, state.get(from))
            }
            I::ReturnFrom { src } => self.give_back(index, state.get(r(src))),
            instruction => {
                let name = instruction_name(&self.instances[index].code, decoded.at);
                let operands = self.instances[index].code.instruction_operands(instruction);
                Err(format!("{name} {operands}"))
            }
        }
    }

    fn give_back(&mut self, index: usize, value: Use) -> Stepped {
        let kind = match &value.kind {
            Kind::Bool(known, ..) => Kind::Bool(*known, Facts::default(), Facts::default()),
            Kind::Unset => return Err("no value is returned".into()),
            kind => kind.clone(),
        };
        let instance = &mut self.instances[index];
        let joined = match &instance.returned {
            None => kind,
            Some(before) => {
                let joined = before.join(&kind);
                if joined == *before {
                    joined
                } else {
                    joined.widened(before)
                }
            }
        };
        if instance.returned.as_ref() != Some(&joined) {
            instance.returned = Some(joined);
            self.changed = true;
        }
        Ok(Next::End(End::Return(value), Vec::new()))
    }

    #[allow(clippy::unused_self)]
    fn double(&self, value: f64, to: usize, state: &mut State, ops: &mut Vec<Op>) -> Stepped {
        let kind = Kind::constant(value);
        let from = Use {
            at: usize::MAX,
            kind: kind.clone(),
        };
        if kind == Kind::Double {
            ops.push(Op::Double(to, value));
        } else {
            ops.push(Op::Copy(to, kind.clone(), from));
        }
        state.set(to, kind);
        Ok(Next::Go)
    }

    #[allow(clippy::unused_self, clippy::unnecessary_wraps)]
    fn copy(&self, from: Use, to: usize, state: &mut State, ops: &mut Vec<Op>) -> Stepped {
        let kind = from.kind.clone();
        ops.push(Op::Copy(to, kind.clone(), from));
        state.set(to, kind);
        Ok(Next::Go)
    }

    fn read_variable(
        &mut self,
        index: usize,
        binding: usize,
        to: usize,
        state: &mut State,
        ops: &mut Vec<Op>,
    ) -> Result<(), Refused> {
        match self.variable(index, binding)? {
            Ok(at) => {
                let from = state.get(at);
                if matches!(from.kind, Kind::Unset | Kind::Mixed) {
                    return Err("a variable before its let".into());
                }
                self.copy(from, to, state, ops)?;
            }
            Err(place) => self.load(place, to, state, ops),
        }
        Ok(())
    }

    fn write_variable(
        &mut self,
        index: usize,
        binding: usize,
        value: Use,
        state: &mut State,
        ops: &mut Vec<Op>,
    ) -> Result<(), Refused> {
        match self.variable(index, binding)? {
            Ok(at) => {
                // `Mixed` can be a variable before its `let`.
                if matches!(state.kinds[at], Kind::Unset | Kind::Mixed) {
                    return Err("a variable before its let".into());
                }
                self.copy(value, at, state, ops)?;
                Ok(())
            }
            Err(place) => self.store(place, value, ops),
        }
    }

    /// Whether the value counts as true.
    fn truth(&self, kind: &Kind) -> Result<Kind, Refused> {
        Ok(match kind {
            Kind::Bool(..) => kind.clone(),
            Kind::Undefined | Kind::Null => Kind::known_bool(false),
            Kind::Text(text) => Kind::known_bool(!text.is_empty()),
            Kind::Int(range) if range.lo == 0 && range.hi == 0 => Kind::known_bool(false),
            Kind::Int(range) if range.lo > 0 || range.hi < 0 => Kind::known_bool(true),
            Kind::Int(_) | Kind::Double => Kind::bool(),
            Kind::Node(node) => match self.heap.nodes[*node].what {
                What::Text | What::Opaque => return Err("the truth of a text".into()),
                _ => Kind::known_bool(true),
            },
            Kind::Unset | Kind::Mixed => return Err("the truth of several kinds".into()),
        })
    }

    /// Whether two values are equal, if their kinds say so. `None`: two numbers, which are compared.
    fn known_equal(&self, a: &Kind, b: &Kind, strict: bool) -> Result<Option<bool>, Refused> {
        let is_number = |kind: &Kind| matches!(kind, Kind::Int(_) | Kind::Double);
        let is_text = |kind: &Kind| match kind {
            Kind::Text(_) => true,
            Kind::Node(node) => matches!(self.heap.nodes[*node].what, What::Text),
            _ => false,
        };
        let nothing = |kind: &Kind| matches!(kind, Kind::Undefined | Kind::Null);
        Ok(match (a, b) {
            (Kind::Mixed | Kind::Unset, _) | (_, Kind::Mixed | Kind::Unset) => {
                return Err("several kinds are compared".into());
            }
            _ if is_number(a) && is_number(b) => None,
            (Kind::Bool(..), Kind::Bool(..)) => None,
            (Kind::Bool(..), _) if is_number(b) && !strict => None,
            (_, Kind::Bool(..)) if is_number(a) && !strict => None,
            (Kind::Text(a), Kind::Text(b)) => Some(a == b),
            _ if nothing(a) && nothing(b) => Some(!strict || a == b),
            _ if nothing(a) || nothing(b) => match (a, b) {
                (Kind::Node(node), _) | (_, Kind::Node(node))
                    if !strict && matches!(self.heap.nodes[*node].what, What::Opaque) =>
                {
                    return Err("an unknown object is compared".into());
                }
                _ => Some(false),
            },
            _ if is_text(a) && is_text(b) => return Err("texts are compared".into()),
            (Kind::Node(a), Kind::Node(b))
                if strict || (!is_text(&Kind::Node(*a)) && !is_text(&Kind::Node(*b))) =>
            {
                Some(a == b)
            }
            _ if strict => Some(false),
            _ => return Err("an object is made a number or a text".into()),
        })
    }
}

impl State {
    pub(super) fn get(&self, at: usize) -> Use {
        Use {
            at,
            kind: self.kinds[at].clone(),
        }
    }

    /// Gives a register another value. What was said of the old one does not hold any more.
    fn set(&mut self, at: usize, kind: Kind) {
        let mentions = |facts: &Facts| facts.iter().any(|fact| fact.0 == at);
        let without =
            |facts: &Facts| Rc::new(facts.iter().filter(|fact| fact.0 != at).copied().collect());
        for other in &mut self.kinds {
            if let Kind::Bool(_, yes, no) = other {
                if mentions(yes) {
                    *yes = without(yes);
                }
                if mentions(no) {
                    *no = without(no);
                }
            }
        }
        self.kinds[at] = kind;
        if let Kind::Bool(_, yes, no) = &mut self.kinds[at] {
            if mentions(yes) {
                *yes = without(yes);
            }
            if mentions(no) {
                *no = without(no);
            }
        }
    }

    /// The bounds of a register if the facts hold, or `None` if they say nothing.
    fn bounds(&self, at: usize, facts: &Facts) -> Option<(i64, i64)> {
        let Kind::Int(range) = &self.kinds[at] else {
            return None;
        };
        let (mut lo, mut hi) = (range.lo, range.hi);
        for fact in facts.iter().filter(|fact| fact.0 == at) {
            lo = lo.max(fact.1);
            hi = hi.min(fact.2);
        }
        Some((lo, hi))
    }

    /// The state if the facts hold, or `None` if they cannot.
    fn with(&self, facts: &Facts) -> Option<Self> {
        let mut state = self.clone();
        for &(at, lo, hi) in facts.iter() {
            if let Kind::Int(range) = &mut state.kinds[at] {
                *range = range.within(lo, hi)?;
            }
        }
        Some(state)
    }
}

/// What holds if the one state or the other one does.
fn join(before: &State, now: &State, visits: u32, is_back: bool) -> State {
    let mut joined = before.clone();
    if before.stack != now.stack || before.depth != now.depth || before.locators != now.locators {
        // No compiler writes this. Nothing can be read then.
        joined.kinds.fill(Kind::Mixed);
        return joined;
    }
    for (old, new) in joined.kinds.iter_mut().zip(&now.kinds) {
        if old == new {
            continue;
        }
        let both = old.join(new);
        // The first block has no way back, but what it starts with has its own end: see `instance`.
        *old = if visits > 3 && is_back {
            both.widened(old)
        } else {
            both
        };
    }
    // A condition of two parts: where it is true, the state is that of the way on which it can be.
    for at in 0..joined.kinds.len() {
        let (Kind::Bool(a, a_yes, a_no), Kind::Bool(b, b_yes, b_no)) =
            (&before.kinds[at], &now.kinds[at])
        else {
            continue;
        };
        if before.kinds[at] == now.kinds[at] && a.is_none() && a_yes.is_empty() && a_no.is_empty() {
            continue;
        }
        let facts = |a_never: bool, a_facts: &Facts, b_never: bool, b_facts: &Facts| {
            let mut facts = Vec::new();
            for register in 0..joined.kinds.len() {
                let Kind::Int(range) = &joined.kinds[register] else {
                    continue;
                };
                let (a, b) = (
                    before.bounds(register, a_facts),
                    now.bounds(register, b_facts),
                );
                let bounds = match (a, b) {
                    _ if a_never && b_never => None,
                    (_, b) if a_never => b,
                    (a, _) if b_never => a,
                    (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
                    _ => None,
                };
                if let Some((lo, hi)) = bounds
                    && (lo > range.lo || hi < range.hi)
                    && lo <= hi
                {
                    facts.push((register, lo, hi));
                }
            }
            facts
        };
        let mut yes = facts(*a == Some(false), a_yes, *b == Some(false), b_yes);
        let mut no = facts(*a == Some(true), a_no, *b == Some(true), b_no);
        if visits > 6 && is_back {
            // They come to rest: only what was said before, and a bound that moves is given up.
            let rest = |facts: Vec<(usize, i64, i64)>, old: &Facts| {
                facts
                    .into_iter()
                    .filter_map(|(register, lo, hi)| {
                        let old = old.iter().find(|fact| fact.0 == register)?;
                        let range = joined.kinds[register].as_range()?;
                        let lo = if lo < old.1 { range.lo } else { old.1 };
                        let hi = if hi > old.2 { range.hi } else { old.2 };
                        (lo > range.lo || hi < range.hi).then_some((register, lo, hi))
                    })
                    .collect()
            };
            yes = rest(yes, a_yes);
            no = rest(no, a_no);
        }
        joined.kinds[at] = Kind::Bool(if a == b { *a } else { None }, Rc::new(yes), Rc::new(no));
    }
    joined
}

/// The facts for the case that a condition is true, and for the other one. `None`: it never is.
fn split(kind: &Kind) -> (Option<Facts>, Option<Facts>) {
    match kind {
        Kind::Bool(Some(true), yes, _) => (Some(yes.clone()), None),
        Kind::Bool(Some(false), _, no) => (None, Some(no.clone())),
        Kind::Bool(None, yes, no) => (Some(yes.clone()), Some(no.clone())),
        _ => (Some(Facts::default()), Some(Facts::default())),
    }
}

fn branch(
    state: &State,
    test: Test,
    (yes, yes_facts): (usize, Option<Facts>),
    (no, no_facts): (usize, Option<Facts>),
) -> Next {
    // Behind the branch the condition itself is known too, which `&&` and `||` go on with.
    let known = |state: Option<State>, is: bool| {
        let mut state = state?;
        if let Test::Truth(value) = &test
            && let Some(Kind::Bool(known, ..)) = state.kinds.get_mut(value.at)
        {
            *known = Some(is);
        }
        Some(state)
    };
    let yes_state = known(yes_facts.and_then(|facts| state.with(&facts)), true);
    let no_state = known(no_facts.and_then(|facts| state.with(&facts)), false);
    match (yes_state, no_state) {
        (Some(a), Some(b)) => Next::End(End::If(test, yes, no), vec![(yes, a), (no, b)]),
        (Some(a), None) => Next::End(End::Jump(yes), vec![(yes, a)]),
        (None, Some(b)) => Next::End(End::Jump(no), vec![(no, b)]),
        (None, None) => Next::End(End::Bail("a place that is not reached".into()), vec![]),
    }
}

/// What a comparison of two values says of their registers if it is true, and if it is false. `None`: it never is.
fn facts(op: Compare, a: &Use, b: &Use) -> (Option<Facts>, Option<Facts>) {
    let (Some(x), Some(y)) = (a.kind.as_range(), b.kind.as_range()) else {
        return (Some(Facts::default()), Some(Facts::default()));
    };
    // Only what is a whole number already is narrowed.
    let is_int = |value: &Use| value.at != usize::MAX && matches!(value.kind, Kind::Int(_));
    let bounds = |x: (i64, i64), y: (i64, i64)| {
        if x.0 > x.1 || y.0 > y.1 {
            return None;
        }
        let mut facts = Vec::new();
        if is_int(a) {
            facts.push((a.at, x.0, x.1));
        }
        if is_int(b) {
            facts.push((b.at, y.0, y.1));
        }
        Some(Rc::new(facts))
    };
    let less = |x: Range, y: Range| {
        (
            (
                x.lo,
                x.hi.min(y.hi - if super::fault() == 5 { 2 } else { 1 }),
            ),
            (y.lo.max(x.lo + 1), y.hi),
        )
    };
    let less_or_equal = |x: Range, y: Range| ((x.lo, x.hi.min(y.hi)), (y.lo.max(x.lo), y.hi));
    let turned = |(y, x): ((i64, i64), (i64, i64))| (x, y);
    let equal = (x.lo.max(y.lo), x.hi.min(y.hi));
    let apart = {
        // From a bound that is the other value one is taken off.
        let without = |x: Range, y: Range| {
            if y.lo != y.hi {
                (x.lo, x.hi)
            } else if x.lo == y.lo {
                (x.lo + 1, x.hi)
            } else if x.hi == y.lo {
                (x.lo, x.hi - 1)
            } else {
                (x.lo, x.hi)
            }
        };
        (without(x, y), without(y, x))
    };
    let (yes, no) = match op {
        Compare::Less => (less(x, y), turned(less_or_equal(y, x))),
        Compare::LessOrEqual => (less_or_equal(x, y), turned(less(y, x))),
        Compare::Greater => (turned(less(y, x)), less_or_equal(x, y)),
        Compare::GreaterOrEqual => (turned(less_or_equal(y, x)), less(x, y)),
        Compare::Equal => ((equal, equal), apart),
        Compare::NotEqual => (apart, (equal, equal)),
    };
    (bounds(yes.0, yes.1), bounds(no.0, no.1))
}

fn comparable(a: &Kind, b: &Kind) -> Result<(), Refused> {
    if a.number().is_some() && b.number().is_some() {
        Ok(())
    } else {
        Err(format!("{a:?} and {b:?} are compared"))
    }
}

fn arith(op: Arith, a: &Kind, b: &Kind) -> Result<Kind, Refused> {
    let (Some(a), Some(b)) = (a.number(), b.number()) else {
        return Err(format!("{op:?} of {a:?} and {b:?}"));
    };
    let (Kind::Int(a), Kind::Int(b)) = (a, b) else {
        return Ok(Kind::Double);
    };
    // No bound is above 2^53, so sums fit.
    Ok(match op {
        Arith::Add => Kind::range(Range::stepped(
            a.lo + b.lo,
            a.hi + b.hi,
            a.common_step(b),
            a.minus_zero && b.minus_zero,
        )),
        Arith::Sub => Kind::range(Range::stepped(
            a.lo - b.hi,
            a.hi - b.lo,
            a.common_step(b),
            // -0 - 0 is -0.
            a.minus_zero && b.lo <= 0 && b.hi >= 0,
        )),
        Arith::Mul => {
            let corners = [
                a.lo.checked_mul(b.lo),
                a.lo.checked_mul(b.hi),
                a.hi.checked_mul(b.lo),
                a.hi.checked_mul(b.hi),
            ];
            let Some(corners) = corners.into_iter().collect::<Option<Vec<i64>>>() else {
                return Ok(Kind::Double);
            };
            let zero = |range: Range| range.lo <= 0 && range.hi >= 0;
            let below = |range: Range| range.lo < 0 || range.minus_zero;
            Kind::range(Range {
                lo: corners.iter().copied().min().unwrap_or(0),
                hi: corners.iter().copied().max().unwrap_or(0),
                step: i64::from(corners.iter().any(|corner| *corner != corners[0])),
                minus_zero: super::fault() != 3
                    && ((zero(a) && below(b))
                        || (zero(b) && below(a))
                        || a.minus_zero
                        || b.minus_zero),
            })
        }
        Arith::Div => Kind::Double,
        Arith::Mod => {
            if b.lo <= 0 && b.hi >= 0 {
                return Ok(Kind::Double);
            }
            let most = b.lo.abs().max(b.hi.abs()) - 1;
            Kind::range(Range::stepped(
                if a.lo < 0 { -most.min(-a.lo) } else { 0 },
                if a.hi > 0 { most.min(a.hi) } else { 0 },
                1,
                a.lo < 0 || a.minus_zero,
            ))
        }
    })
}

/// The bounds of a value as a whole number of 32 bits.
fn low_bits(kind: &Kind) -> (i64, i64) {
    match kind.as_range() {
        Some(range) if range.fits_i32() => (range.lo, range.hi),
        Some(range) if range.lo == range.hi => {
            let low = i64::from(range.lo as i32);
            (low, low)
        }
        _ => (I32_MIN, I32_MAX),
    }
}

fn bits(op: Bits, a: &Kind, b: &Kind) -> Result<Kind, Refused> {
    if a.number().is_none() || b.number().is_none() {
        return Err(format!("{op:?} of {a:?} and {b:?}"));
    }
    let (x, y) = (low_bits(a), low_bits(b));
    if x.0 == x.1 && y.0 == y.1 {
        let (x, y) = (x.0 as i32, y.0 as i32);
        let by = y as u32 & 31;
        let value = match op {
            Bits::And => i64::from(x & y),
            Bits::Or => i64::from(x | y),
            Bits::Xor => i64::from(x ^ y),
            Bits::Shl => i64::from(x << by),
            Bits::Shr => i64::from(x >> by),
            Bits::Ushr => i64::from(x as u32 >> by),
        };
        return Ok(Kind::int(value, value));
    }
    let any = (I32_MIN, I32_MAX);
    // The largest number with as many bits.
    let filled = |value: i64| (1_i64 << (64 - value.leading_zeros())) - 1;
    let by = (y.0 == y.1).then_some((y.0 & 31) as u32);
    let (lo, hi) = match op {
        Bits::And if x.0 >= 0 && y.0 >= 0 => (0, x.1.min(y.1)),
        Bits::And if x.0 >= 0 => (0, x.1),
        Bits::And if y.0 >= 0 => (0, y.1),
        Bits::Or | Bits::Xor if x.0 >= 0 && y.0 >= 0 => (0, filled(x.1.max(y.1))),
        Bits::And | Bits::Or | Bits::Xor => any,
        Bits::Shl => match by {
            Some(by) if (x.0 << by) >= I32_MIN && (x.1 << by) <= I32_MAX => (x.0 << by, x.1 << by),
            _ => any,
        },
        Bits::Shr => match by {
            Some(by) => (x.0 >> by, x.1 >> by),
            None => (x.0.min(0), x.1.max(-1)),
        },
        Bits::Ushr => match by {
            Some(by) if x.0 >= 0 => (x.0 >> by, x.1 >> by),
            Some(by) => (0, U32_MAX >> by),
            None if x.0 >= 0 => (0, x.1),
            None => (0, U32_MAX),
        },
    };
    debug_assert!(hi <= EXACT);
    Ok(Kind::int(lo, hi))
}

fn math(builtin: Builtin, arguments: &[Use]) -> Result<Kind, Refused> {
    let numbers = arguments
        .iter()
        .map(|value| value.kind.number())
        .collect::<Option<Vec<Kind>>>()
        .ok_or("Math of something else than numbers")?;
    let any = Kind::int(I32_MIN, I32_MAX);
    match (builtin, numbers.as_slice()) {
        (Builtin::Floor | Builtin::Ceil | Builtin::Trunc, [Kind::Int(range)]) => {
            Ok(Kind::Int(*range))
        }
        (Builtin::Floor | Builtin::Ceil | Builtin::Trunc | Builtin::Abs, [Kind::Double])
        | (Builtin::Sqrt, [_]) => Ok(Kind::Double),
        (Builtin::Abs, [Kind::Int(range)]) => {
            let most = range.lo.abs().max(range.hi.abs());
            Ok(Kind::int(
                if range.lo > 0 {
                    range.lo
                } else if range.hi < 0 {
                    -range.hi
                } else {
                    0
                },
                most,
            ))
        }
        (Builtin::Min | Builtin::Max, [Kind::Int(a), Kind::Int(b)])
            if !a.minus_zero && !b.minus_zero =>
        {
            Ok(if builtin == Builtin::Min {
                Kind::int(a.lo.min(b.lo), a.hi.min(b.hi))
            } else {
                Kind::int(a.lo.max(b.lo), a.hi.max(b.hi))
            })
        }
        (Builtin::Min | Builtin::Max, [_, _]) => Ok(Kind::Double),
        (Builtin::Imul, [_, _]) => Ok(any),
        (Builtin::Clz32, [_]) => Ok(Kind::int(0, 32)),
        _ => Err(format!("{builtin:?} with {} arguments", arguments.len())),
    }
}

fn instruction_name(code: &CodeBlock, at: usize) -> &'static str {
    crate::vm::opcode::Opcode::decode(code.bytecode.bytes[at]).as_str()
}

/// The instructions of a function, and the addresses at which its blocks start.
fn decode(code: &CodeBlock) -> (Vec<Decoded>, Vec<usize>) {
    use Instruction as I;
    let mut all = Vec::new();
    let mut starts = vec![0];
    let mut iterator = InstructionIterator::new(&code.bytecode);
    while let Some((at, _, instruction)) = iterator.next() {
        let next = iterator.pc();
        let target = match &instruction {
            I::Jump { address }
            | I::JumpIfTrue { address, .. }
            | I::JumpIfFalse { address, .. }
            | I::JumpIfNotUndefined { address, .. }
            | I::JumpIfNullOrUndefined { address, .. }
            | I::JumpIfNotLessThan { address, .. }
            | I::JumpIfNotLessThanOrEqual { address, .. }
            | I::JumpIfNotGreaterThan { address, .. }
            | I::JumpIfNotGreaterThanOrEqual { address, .. }
            | I::JumpIfNotEqual { address, .. }
            | I::LogicalAnd { address, .. }
            | I::LogicalOr { address, .. }
            | I::Coalesce { address, .. }
            | I::Case { address, .. } => Some(u32::from(*address) as usize),
            I::SwitchTable { count, .. } => {
                starts.extend((0..=*count).map(|i| next + i as usize * 5));
                None
            }
            _ => None,
        };
        if let Some(target) = target {
            starts.push(target);
            starts.push(next);
        }
        all.push(Decoded {
            at,
            next,
            instruction,
        });
    }
    let end = all.last().map_or(0, |last| last.next);
    starts.retain(|start| *start < end);
    starts.sort_unstable();
    starts.dedup();
    (all, starts)
}
