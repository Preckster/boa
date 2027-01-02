//! Writes the steps of the functions as a WebAssembly module.
//!
//! The module imports one function (the remainder of two doubles), works on copies in its own memory, and ends with a
//! trap whenever something is not as it was taken to be. Nothing outside has changed then.

use rustc_hash::FxHashMap;

use super::{
    flow::{Arith, Bits, Compare, End, Flow, Op, Test, Use},
    heap::{Builtin, Refused, What},
    kind::{Form, Kind, Need},
    need::Needs,
};
use crate::JsString;

const I32: u8 = 0x7F;
const I64: u8 = 0x7E;
const F64: u8 = 0x7C;

// Where things are in the memory of the module.
/// Why the module gave up: the place of the reason in the list, and one more.
pub(super) const REASON: u32 = 0;
/// How many properties were added.
pub(super) const ADDED: u32 = 4;
/// What kind of value is returned, and the value.
pub(super) const RETURNED_KIND: u32 = 8;
/// How many times a function went to its second body.
pub(super) const QUICK: u32 = 12;
pub(super) const RETURNED: u32 = 16;
pub(super) const ARGUMENTS: u32 = 32;

/// The functions before the translated ones.
const REMAINDER: u32 = 0;
const LOW_BITS: u32 = 1;
const GIVE_UP: u32 = 2;
const FIRST: u32 = 3;

pub(super) const UNDEFINED: i32 = 0;
pub(super) const NULL: i32 = 1;
pub(super) const BOOL: i32 = 2;
pub(super) const WHOLE: i32 = 3;
pub(super) const DOUBLE: i32 = 4;
pub(super) const NODE: i32 = 5;
pub(super) const TEXT: i32 = 6;

/// Where the parts of a module are and how they are kept.
pub(super) struct Layout {
    pub(super) places: u32,
    pub(super) place_forms: Vec<Form>,
    pub(super) elements: u32,
    pub(super) element_forms: Vec<Form>,
    /// Where the elements of each array start, and for how many there is room.
    pub(super) starts: Vec<u32>,
    pub(super) capacities: Vec<u32>,
    pub(super) texts: u32,
    /// The nodes whose text is read.
    pub(super) text_nodes: Vec<usize>,
    pub(super) end: u32,
    pub(super) argument_forms: Vec<Form>,
}

impl Layout {
    pub(super) fn place(&self, index: usize) -> u32 {
        self.places + 16 * index as u32
    }

    /// How long an array is.
    pub(super) fn elements(&self, index: usize) -> u32 {
        self.elements + 16 * index as u32
    }

    pub(super) fn text(&self, index: usize) -> u32 {
        self.texts + 8 * index as u32
    }
}

pub(super) struct Module {
    pub(super) bytes: Vec<u8>,
    pub(super) layout: Layout,
    pub(super) reasons: Vec<String>,
    pub(super) texts: Vec<JsString>,
}

/// How many bytes one element takes, as a power of two.
pub(super) fn size(form: Form) -> u32 {
    match form {
        Form::None | Form::I32 | Form::Low => 2,
        Form::I64 | Form::F64 => 3,
    }
}

#[derive(Default)]
struct Code(Vec<u8>);

fn unsigned(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 127) as u8;
        value >>= 7;
        out.push(byte | if value == 0 { 0 } else { 128 });
        if value == 0 {
            return;
        }
    }
}

fn signed(out: &mut Vec<u8>, mut value: i64) {
    loop {
        let byte = (value & 127) as u8;
        value >>= 7;
        let done = (value == 0 && byte & 64 == 0) || (value == -1 && byte & 64 != 0);
        out.push(byte | if done { 0 } else { 128 });
        if done {
            return;
        }
    }
}

impl Code {
    fn op(&mut self, code: u8) -> &mut Self {
        self.0.push(code);
        self
    }

    fn with(&mut self, code: u8, value: u32) -> &mut Self {
        self.0.push(code);
        unsigned(&mut self.0, value.into());
        self
    }

    fn i32(&mut self, value: i32) -> &mut Self {
        self.0.push(0x41);
        signed(&mut self.0, value.into());
        self
    }

    fn i64(&mut self, value: i64) -> &mut Self {
        self.0.push(0x42);
        signed(&mut self.0, value);
        self
    }

    fn f64(&mut self, value: f64) -> &mut Self {
        self.0.push(0x44);
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    fn get(&mut self, local: u32) -> &mut Self {
        self.with(0x20, local)
    }

    fn set(&mut self, local: u32) -> &mut Self {
        self.with(0x21, local)
    }

    fn tee(&mut self, local: u32) -> &mut Self {
        self.with(0x22, local)
    }

    fn call(&mut self, function: u32) -> &mut Self {
        self.with(0x10, function)
    }

    fn end(&mut self) -> &mut Self {
        self.op(0x0B)
    }

    /// `i64.trunc_sat_f64_s`
    fn whole(&mut self) -> &mut Self {
        self.op(0xFC).op(0x06)
    }

    fn load(&mut self, form: Form, offset: u32) -> &mut Self {
        let (code, align) = match form {
            Form::I64 => (0x29, 3),
            Form::F64 => (0x2B, 3),
            _ => (0x28, 2),
        };
        self.op(code).op(align);
        unsigned(&mut self.0, offset.into());
        self
    }

    fn store(&mut self, form: Form, offset: u32) -> &mut Self {
        let (code, align) = match form {
            Form::I64 => (0x37, 3),
            Form::F64 => (0x39, 3),
            _ => (0x36, 2),
        };
        self.op(code).op(align);
        unsigned(&mut self.0, offset.into());
        self
    }
}

fn type_of(form: Form) -> Option<u8> {
    match form {
        Form::None => None,
        Form::I32 | Form::Low => Some(I32),
        Form::I64 => Some(I64),
        Form::F64 => Some(F64),
    }
}

/// How the blocks of a function lie in each other.
struct Shape {
    /// The blocks in an order in which each one comes before those that it leads to, loops aside.
    number: Vec<Option<usize>>,
    /// The blocks that can only be reached through a block, and no other one of them.
    children: Vec<Vec<usize>>,
    is_merge: Vec<bool>,
    is_loop: Vec<bool>,
}

impl Shape {
    fn of(targets: &[Vec<usize>]) -> Result<Self, Refused> {
        let count = targets.len();
        let mut number = vec![None; count];
        let mut order = Vec::new();
        let mut seen = vec![false; count];
        let mut stack = vec![(0, 0)];
        seen[0] = true;
        while let Some((block, next)) = stack.pop() {
            if let Some(target) = targets[block].get(next) {
                stack.push((block, next + 1));
                if !seen[*target] {
                    seen[*target] = true;
                    stack.push((*target, 0));
                }
            } else {
                order.push(block);
            }
        }
        order.reverse();
        for (i, block) in order.iter().enumerate() {
            number[*block] = Some(i);
        }
        let mut sources = vec![Vec::new(); count];
        for block in &order {
            for target in &targets[*block] {
                sources[*target].push(*block);
            }
        }
        let at = |block: usize| number[block].unwrap_or(usize::MAX);
        let mut above: Vec<Option<usize>> = vec![None; count];
        above[0] = Some(0);
        let mut changed = true;
        while changed {
            changed = false;
            for block in order.iter().skip(1) {
                let mut found: Option<usize> = None;
                for source in &sources[*block] {
                    if above[*source].is_none() {
                        continue;
                    }
                    found = Some(match found {
                        None => *source,
                        Some(mut a) => {
                            let mut b = *source;
                            while a != b {
                                while at(a) > at(b) {
                                    a = above[a].unwrap_or(0);
                                }
                                while at(b) > at(a) {
                                    b = above[b].unwrap_or(0);
                                }
                            }
                            a
                        }
                    });
                }
                if above[*block] != found {
                    above[*block] = found;
                    changed = true;
                }
            }
        }
        let mut children = vec![Vec::new(); count];
        for block in order.iter().skip(1) {
            children[above[*block].unwrap_or(0)].push(*block);
        }
        let mut is_merge = vec![false; count];
        let mut is_loop = vec![false; count];
        for block in &order {
            let mut forward = 0;
            for source in &sources[*block] {
                if at(*source) < at(*block) {
                    forward += 1;
                    continue;
                }
                is_loop[*block] = true;
                // Every way to the end of a loop has to go through its start.
                let mut up = *source;
                while up != *block {
                    if up == 0 {
                        return Err("a loop with two ways in".into());
                    }
                    up = above[up].unwrap_or(0);
                }
            }
            is_merge[*block] = forward > 1;
        }
        Ok(Self {
            number,
            children,
            is_merge,
            is_loop,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Around {
    Block(usize),
    Loop(usize),
    Other,
}

struct Writer<'a, 'b> {
    flow: &'a Flow<'b>,
    needs: &'a Needs,
    /// For each step what is read of its result.
    layout: &'a Layout,
    reasons: &'a mut Vec<String>,
    texts: &'a mut Vec<JsString>,
    index: usize,
    shape: Shape,
    code: Code,
    /// The types of the locals, parameters first.
    locals: Vec<u8>,
    parameters: usize,
    kept: FxHashMap<(usize, u8), u32>,
    /// How long each array has to be at the start so that no index that is surely below it is checked.
    sure: FxHashMap<usize, u32>,
    /// The function with these checks left out: itself, or the one to go to if the arrays are long enough.
    quick: Option<u32>,
    is_quick: bool,
    /// The length of each array that the function uses.
    arrays: FxHashMap<usize, u32>,
    /// The start and the length of each text.
    strings: FxHashMap<usize, (u32, u32)>,
    scratch: [u32; 3],
    /// In which form each register is now.
    now: Vec<Form>,
    around: Vec<Around>,
    /// Which registers, as an index, were surely inside of which array since the start of the block.
    inside: Vec<(usize, usize)>,
    /// Which value each register holds since the start of the block: equal numbers are equal values.
    values: Vec<usize>,
    fresh: usize,
    /// Values that are another one shifted by a constant: which one, how it was read, and by how many bits it would
    /// have to be turned to the left. `true`: the upper part, from a shift to the left.
    shifted: FxHashMap<usize, (usize, Kind, i64, bool)>,
    /// Values that are another whole number and a constant.
    linear: FxHashMap<usize, (usize, i64)>,
    /// For a value and an array the local with an address in it, and how far from the element with this index, in
    /// bytes.
    addresses: FxHashMap<(usize, usize), (u32, i64)>,
}

/// Before an address that is kept, for the elements a little before it. Pulley reads up to 255 bytes behind an address
/// with one instruction, the check included.
const BEFORE: i64 = 124;

type Written = Result<(), Refused>;

impl Writer<'_, '_> {
    fn local(&mut self, kind: u8) -> u32 {
        self.locals.push(kind);
        self.locals.len() as u32 - 1
    }

    fn kept(&mut self, register: usize, form: Form) -> Result<u32, Refused> {
        let kind = type_of(form).ok_or("a value without a form is kept")?;
        if let Some(local) = self.kept.get(&(register, kind)) {
            return Ok(*local);
        }
        let local = self.local(kind);
        self.kept.insert((register, kind), local);
        Ok(local)
    }

    fn give_up(&mut self, reason: String) {
        let at = self.reasons.iter().position(|known| *known == reason);
        let at = at.unwrap_or_else(|| {
            self.reasons.push(reason);
            self.reasons.len() - 1
        });
        self.code.i32(at as i32 + 1).call(GIVE_UP).op(0x00);
    }

    /// Gives up if the condition on the stack holds.
    fn give_up_if(&mut self, reason: &str) {
        self.code.op(0x04).op(0x40);
        self.give_up(reason.into());
        self.code.end();
    }

    /// Puts a value on the stack in this form.
    fn push(&mut self, value: &Use, form: Form) -> Written {
        if form == Form::None {
            return Ok(());
        }
        let known = match &value.kind {
            Kind::Int(range) if range.lo == range.hi && !range.minus_zero => Some(range.lo),
            Kind::Bool(Some(known), ..) => Some(i64::from(*known)),
            Kind::Null => Some(0),
            Kind::Undefined => {
                match form {
                    Form::F64 => self.code.f64(f64::NAN),
                    Form::I64 => return Err("nothing as a whole number".into()),
                    _ => self.code.i32(0),
                };
                return Ok(());
            }
            _ => None,
        };
        if let Some(known) = known {
            match form {
                Form::I64 => self.code.i64(known),
                #[allow(clippy::cast_precision_loss)]
                Form::F64 => self.code.f64(known as f64),
                _ => self.code.i32(known as i32),
            };
            return Ok(());
        }
        let from = self.now.get(value.at).copied().unwrap_or(Form::None);
        if from == Form::None {
            return Err(format!("{value:?} is not kept and is read as {form:?}"));
        }
        let local = self.kept(value.at, from)?;
        self.code.get(local);
        self.change(from, form, &value.kind)
    }

    /// Makes the value on the stack one of another form.
    fn change(&mut self, from: Form, to: Form, kind: &Kind) -> Written {
        match (from, to) {
            (Form::I32, Form::I32 | Form::Low)
            | (Form::Low, Form::Low)
            | (Form::I64, Form::I64)
            | (Form::F64, Form::F64) => {}
            (Form::I32, Form::I64) => {
                self.code.op(0xAC);
            }
            (Form::I32, Form::F64) => {
                self.code.op(0xB7);
            }
            (Form::I64, Form::I32 | Form::Low) => {
                self.code.op(0xA7);
            }
            (Form::I64, Form::F64) => {
                self.code.op(0xB9);
            }
            (Form::F64, Form::I64) if matches!(kind, Kind::Int(_)) => {
                self.code.whole();
            }
            (Form::F64, Form::I32 | Form::Low) if matches!(kind, Kind::Int(_)) => {
                self.code.whole().op(0xA7);
            }
            (Form::F64, Form::Low) => {
                self.code.call(LOW_BITS);
            }
            _ => return Err(format!("{from:?} cannot become {to:?}: {kind:?}")),
        }
        Ok(())
    }

    /// Keeps the value on the stack as the new one of a register.
    fn keep(&mut self, register: usize, kind: &Kind, from: Form, need: Need) -> Written {
        let form = Form::of(kind, need);
        if form == Form::None {
            self.code.op(0x1A);
        } else {
            self.change(from, form, kind)?;
            let local = self.kept(register, form)?;
            self.code.set(local);
        }
        self.now[register] = form;
        Ok(())
    }

    /// The form in which two numbers are compared.
    fn common(a: &Kind, b: &Kind) -> Form {
        match (a.as_range(), b.as_range()) {
            (Some(a), Some(b)) if a.fits_i32() && b.fits_i32() => Form::I32,
            (Some(_), Some(_)) => Form::I64,
            _ => Form::F64,
        }
    }

    fn compare(&mut self, op: Compare, a: &Use, b: &Use) -> Written {
        let form = Self::common(&a.kind, &b.kind);
        self.push(a, form)?;
        self.push(b, form)?;
        let codes = match op {
            Compare::Equal => [0x46, 0x51, 0x61],
            Compare::NotEqual => [0x47, 0x52, 0x62],
            Compare::Less => [0x48, 0x53, 0x63],
            Compare::Greater => [0x4A, 0x55, 0x64],
            Compare::LessOrEqual => [0x4C, 0x57, 0x65],
            Compare::GreaterOrEqual => [0x4E, 0x59, 0x66],
        };
        self.code.op(match form {
            Form::I64 => codes[1],
            Form::F64 => codes[2],
            _ => codes[0],
        });
        Ok(())
    }

    /// Whether a value is true, as 0 or something else.
    fn truth(&mut self, value: &Use) -> Written {
        match &value.kind {
            Kind::Bool(..) => self.push(value, Form::I32),
            Kind::Int(range) if range.fits_i32() => self.push(value, Form::I32),
            Kind::Int(_) => {
                self.push(value, Form::I64)?;
                self.code.i64(0).op(0x52);
                Ok(())
            }
            Kind::Double => {
                self.push(value, Form::F64)?;
                // |x| > 0 is false for 0, -0 and NaN.
                self.code.op(0x99).f64(0.0).op(0x64);
                Ok(())
            }
            kind => Err(format!("the truth of {kind:?}")),
        }
    }

    fn arith(&mut self, form: Form, op: Arith, a: &Use, b: &Use) -> Written {
        let (operands, code) = match (form, op) {
            (Form::F64, Arith::Mod) => {
                self.push(a, Form::F64)?;
                self.push(b, Form::F64)?;
                self.code.call(REMAINDER);
                return Ok(());
            }
            (_, Arith::Mod) => {
                let between = Self::common(&a.kind, &b.kind);
                self.push(a, between)?;
                self.push(b, between)?;
                self.code.op(if between == Form::I32 { 0x6F } else { 0x81 });
                let kind = Kind::int(0, 0);
                // The remainder is not larger than the operands.
                return self.change(between, form, &kind);
            }
            (Form::I64, Arith::Add) => (Form::I64, 0x7C),
            (Form::I64, Arith::Sub) => (Form::I64, 0x7D),
            (Form::I64, Arith::Mul) => (Form::I64, 0x7E),
            (Form::F64, Arith::Add) => (Form::F64, 0xA0),
            (Form::F64, Arith::Sub) => (Form::F64, 0xA1),
            (Form::F64, Arith::Mul) => (Form::F64, 0xA2),
            (_, Arith::Div) => (Form::F64, 0xA3),
            (_, Arith::Add) => (Form::Low, 0x6A),
            (_, Arith::Sub) => (Form::Low, 0x6B),
            (_, Arith::Mul) => (Form::Low, 0x6C),
        };
        self.push(a, operands)?;
        self.push(b, operands)?;
        self.code.op(code);
        Ok(())
    }

    /// Leaves the address of an element that is surely there on the stack, without the offset that is returned.
    fn address(&mut self, elements: usize, index: &Use) -> Result<u32, Refused> {
        let start = self.layout.starts[elements];
        let shift = size(self.layout.element_forms[elements]);
        if let Kind::Int(range) = &index.kind
            && range.lo == range.hi
            && (0..i64::from(self.layout.capacities[elements])).contains(&range.lo)
        {
            self.code.i32(0);
            return Ok(start + ((range.lo as u32) << shift));
        }
        if let (Some(value), Kind::Int(_)) = (self.values.get(index.at).copied(), &index.kind)
            && super::fault() != 99
        {
            let (mut base, mut by) = self.linear.get(&value).copied().unwrap_or((value, 0));
            by = (by + i64::from(super::fault() == 13)) << shift;
            if let Some((local, from)) = self.addresses.get(&(base, elements))
                && (0..=252).contains(&(by - from))
            {
                self.code.get(*local);
                return Ok((by - from) as u32);
            }
            let mut holder = self.holder(base);
            if holder.is_none() {
                (holder, base, by) = (Some(index.at), value, 0);
            }
            // The address is right in 32 bits if the number is: what is added is known, and the sum is in the memory.
            let from = by - BEFORE;
            if let Some(holder) = holder
                && let form @ (Form::I32 | Form::Low) = self.now[holder]
                && let Ok(more) = i32::try_from(i64::from(start) + from)
            {
                let number = self.kept(holder, form)?;
                let local = self.local(I32);
                self.code.get(number).i32(shift as i32).op(0x74);
                self.code.i32(more).op(0x6A).tee(local);
                self.addresses.insert((base, elements), (local, from));
                return Ok(BEFORE as u32);
            }
        }
        self.push(index, Form::I32)?;
        self.code.i32(shift as i32).op(0x74);
        Ok(start)
    }

    /// A register that holds a value now.
    fn holder(&self, value: usize) -> Option<usize> {
        (0..self.values.len()).find(|at| {
            self.values[*at] == value && self.now.get(*at).is_some_and(|form| *form != Form::None)
        })
    }

    /// Leaves the address of an element on the stack, without the offset that is returned. It is there, or is added if
    /// `grow` says so.
    fn element(&mut self, elements: usize, index: &Use, grow: bool) -> Result<u32, Refused> {
        let length = self.arrays[&elements];
        let shift = size(self.layout.element_forms[elements]);
        if self.is_quick
            && let Some(bound) = bound(index)
            && self.sure.get(&elements).is_some_and(|sure| bound <= *sure)
        {
            // No array gets shorter in a module.
            return self.address(elements, index);
        }
        if self.inside.contains(&(elements, index.at)) {
            return self.address(elements, index);
        }
        let label = self.flow.heap.elements[elements].label.clone();
        let [at, wide, double] = self.scratch;
        let reason = format!("{label}: outside");
        match &index.kind {
            Kind::Int(range) if range.fits_i32() => {
                self.push(index, Form::I32)?;
                self.code.set(at);
            }
            kind => {
                if *kind == Kind::Double {
                    self.push(index, Form::F64)?;
                    self.code.tee(double).whole().tee(wide);
                    self.code.op(0xB9).get(double).op(0x62);
                    self.give_up_if(&format!("{label}: no whole number"));
                } else {
                    self.push(index, Form::I64)?;
                    self.code.set(wide);
                }
                // No array is as long as this.
                self.code.get(wide).i64(0x4000_0000).op(0x5A);
                self.give_up_if(&reason);
                self.code.get(wide).op(0xA7).set(at);
            }
        }
        self.code.get(at).get(length).op(0x4F);
        if grow {
            self.code.op(0x04).op(0x40);
            self.code.get(at).get(length).op(0x47);
            self.give_up_if(&reason);
            self.longer(elements);
            self.code.end();
        } else {
            self.give_up_if(&reason);
        }
        self.code.get(at).i32(shift as i32).op(0x74);
        Ok(self.layout.starts[elements])
    }

    /// Makes an array one element longer.
    fn longer(&mut self, elements: usize) {
        let length = self.arrays[&elements];
        let header = self.layout.elements(elements);
        let capacity = self.layout.capacities[elements];
        self.code.get(length).i32(capacity as i32).op(0x4F);
        self.give_up_if(NO_ROOM);
        self.code.i32(0).get(length).i32(1).op(0x6A).tee(length);
        self.code.store(Form::I32, header + 4);
    }

    /// Reads the lengths again after a call that can have changed them.
    fn lengths(&mut self, all: bool) {
        let mut arrays: Vec<_> = self.arrays.iter().map(|(i, at)| (*i, *at)).collect();
        arrays.sort_unstable();
        for (index, length) in arrays {
            let header = self.layout.elements(index);
            if all || self.flow.heap.elements[index].written {
                self.code.i32(0).load(Form::I32, header + 4).set(length);
            }
        }
    }

    fn array_of(&self, node: usize) -> Result<usize, Refused> {
        let elements = &self.flow.heap.elements;
        elements
            .iter()
            .position(|elements| elements.node == node)
            .ok_or_else(|| "an array without elements".into())
    }

    /// Writes down which values are the same after a step, and which are shifted ones.
    fn note(&mut self, op: &Op) {
        let Some(to) = op.written() else {
            return;
        };
        let held = |value: &Use| self.values.get(value.at).copied();
        if let Op::Copy(_, _, from) = op
            && let Some(same) = held(from)
        {
            self.values[to] = same;
            return;
        }
        let shifted = match op {
            Op::Bits(_, _, by @ (Bits::Shl | Bits::Ushr), a, b) => b
                .kind
                .as_range()
                .filter(|range| range.lo == range.hi && (1..32).contains(&range.lo))
                .zip(held(a))
                .map(|(range, of)| {
                    let left = *by == Bits::Shl;
                    let turn = if left { range.lo } else { 32 - range.lo };
                    (of, a.kind.clone(), turn, left)
                }),
            _ => None,
        };
        let constant = |value: &Use| match &value.kind {
            Kind::Int(range) if range.lo == range.hi && !range.minus_zero => Some(range.lo),
            _ => None,
        };
        let is_whole = |value: &Use| matches!(value.kind, Kind::Int(_));
        let linear = match op {
            Op::Arith(_, Kind::Int(_), by @ (Arith::Add | Arith::Sub), a, b) if is_whole(a) => {
                constant(b)
                    .zip(held(a))
                    .map(|(more, of)| (of, if *by == Arith::Add { more } else { -more }))
            }
            _ => None,
        };
        let linear = linear.map(|(of, more)| {
            let (base, before) = self.linear.get(&of).copied().unwrap_or((of, 0));
            (base, before + more)
        });
        self.fresh += 1;
        self.values[to] = self.fresh;
        if let Some(linear) = linear {
            self.linear.insert(self.fresh, linear);
        }
        if let Some(shifted) = shifted {
            self.shifted.insert(self.fresh, shifted);
        }
    }

    /// If these are the two parts of one turned number: the number, and by how much it is turned to the left.
    fn turned(&self, a: &Use, b: &Use) -> Option<(Use, i32)> {
        let part = |value: &Use| self.shifted.get(self.values.get(value.at)?);
        let ((of, kind, turn, left), (other, _, same, right)) = (part(a)?, part(b)?);
        if of != other || turn != same || left == right {
            return None;
        }
        let at = self.holder(*of)?;
        let turn = *turn as i32 + i32::from(super::fault() == 12);
        Some((
            Use {
                at,
                kind: kind.clone(),
            },
            turn,
        ))
    }

    #[allow(clippy::too_many_lines)]
    fn step(&mut self, op: &Op, after: &[Need]) -> Written {
        match op {
            Op::Copy(to, kind, from) => {
                let form = Form::of(kind, after[*to]);
                self.push(from, form)?;
                if form != Form::None {
                    let local = self.kept(*to, form)?;
                    self.code.set(local);
                }
                self.now[*to] = form;
            }
            Op::Double(to, value) => {
                self.code.f64(*value);
                self.keep(*to, &Kind::Double, Form::F64, after[*to])?;
            }
            Op::Arith(to, kind, op, a, b) => {
                let form = Form::of(kind, after[*to]);
                if form != Form::None {
                    self.arith(form, *op, a, b)?;
                    self.keep(*to, kind, form, after[*to])?;
                }
                self.now[*to] = form;
            }
            Op::Neg(to, kind, a) => {
                let form = Form::of(kind, after[*to]);
                match form {
                    Form::None => {}
                    Form::F64 => {
                        self.push(a, form)?;
                        self.code.op(0x9A);
                    }
                    Form::I64 => {
                        self.code.i64(0);
                        self.push(a, form)?;
                        self.code.op(0x7D);
                    }
                    Form::I32 | Form::Low => {
                        self.code.i32(0);
                        self.push(a, Form::Low)?;
                        self.code.op(0x6B);
                    }
                }
                if form != Form::None {
                    self.keep(*to, kind, form, after[*to])?;
                }
                self.now[*to] = form;
            }
            Op::Bits(to, kind, op, a, b) => {
                let form = Form::of(kind, after[*to]);
                if form == Form::None {
                    self.now[*to] = form;
                    return Ok(());
                }
                if matches!(op, Bits::Or | Bits::Xor)
                    && let Some((value, turn)) = self.turned(a, b)
                {
                    self.push(&value, Form::Low)?;
                    self.code.i32(turn).op(0x77);
                    let from = if form == Form::Low { form } else { Form::I32 };
                    return self.keep(*to, kind, from, after[*to]);
                }
                self.push(a, Form::Low)?;
                // Nothing is shifted by 0: `x << 0` only takes the low bits.
                let by_nothing = matches!(op, Bits::Shl | Bits::Shr | Bits::Ushr)
                    && b.kind
                        .as_range()
                        .is_some_and(|range| range.lo == range.hi && range.lo & 31 == 0);
                if !by_nothing {
                    self.push(b, Form::Low)?;
                    self.code.op(match op {
                        Bits::And => 0x71,
                        Bits::Or => 0x72,
                        Bits::Xor => 0x73,
                        Bits::Shl => 0x74,
                        Bits::Shr if super::fault() == 1 => 0x76,
                        Bits::Shr => 0x75,
                        Bits::Ushr => 0x76,
                    });
                }
                let mut from = Form::I32;
                if *op == Bits::Ushr && form == Form::I64 {
                    self.code.op(0xAD);
                    from = Form::I64;
                }
                self.keep(
                    *to,
                    kind,
                    if form == Form::Low { form } else { from },
                    after[*to],
                )?;
            }
            Op::Compare(to, kind, op, a, b) => {
                if Form::of(kind, after[*to]) == Form::None {
                    self.now[*to] = Form::None;
                } else {
                    self.compare(*op, a, b)?;
                    self.keep(*to, kind, Form::I32, after[*to])?;
                }
            }
            Op::Truth(to, kind, a, not) => {
                if Form::of(kind, after[*to]) == Form::None {
                    self.now[*to] = Form::None;
                } else {
                    self.truth(a)?;
                    self.code.op(0x45);
                    if !not {
                        self.code.op(0x45);
                    }
                    self.keep(*to, kind, Form::I32, after[*to])?;
                }
            }
            Op::LoadPlace(to, kind, place) => {
                let held = &self.flow.heap.places[*place];
                let at = self.layout.place(*place);
                if held.may_be_absent {
                    let reason = format!("{} is not there", held.label);
                    self.code.i32(0).load(Form::I32, at + 8).op(0x45);
                    self.give_up_if(&reason);
                }
                let form = Form::of(kind, after[*to]);
                self.now[*to] = form;
                if form != Form::None {
                    let from = self.layout.place_forms[*place];
                    self.code.i32(0).load(from, at);
                    self.keep(*to, kind, from, after[*to])?;
                }
            }
            Op::StorePlace(place, value) => {
                let at = self.layout.place(*place);
                let form = self.layout.place_forms[*place];
                if form != Form::None {
                    self.code.i32(0);
                    self.push(value, form)?;
                    self.code.store(form, at);
                }
                if self.flow.heap.places[*place].may_be_absent {
                    let [scratch, ..] = self.scratch;
                    self.code.i32(0).load(Form::I32, at + 8).op(0x45);
                    self.code.op(0x04).op(0x40);
                    self.code.i32(0).i32(0).load(Form::I32, ADDED);
                    self.code.i32(1).op(0x6A).tee(scratch);
                    self.code.store(Form::I32, ADDED);
                    self.code.i32(0).get(scratch).store(Form::I32, at + 8);
                    self.code.end();
                }
            }
            Op::Length(to, kind, node) => {
                let length = self.arrays[&self.array_of(*node)?];
                self.code.get(length);
                self.keep(*to, kind, Form::I32, after[*to])?;
            }
            Op::TextLength(to, kind, node) => {
                let (_, length) = self.strings[node];
                self.code.get(length);
                self.keep(*to, kind, Form::I32, after[*to])?;
            }
            Op::CharCode(to, kind, node, index) => {
                let (start, length) = self.strings[node];
                let [at, wide, _] = self.scratch;
                let reason = format!("{}: outside", self.flow.heap.nodes[*node].label);
                if index.kind.as_range().is_some_and(|range| range.fits_i32()) {
                    self.push(index, Form::I32)?;
                    self.code.set(at);
                } else {
                    self.push(index, Form::I64)?;
                    self.code.tee(wide).i64(0x4000_0000).op(0x5A);
                    self.give_up_if(&reason);
                    self.code.get(wide).op(0xA7).set(at);
                }
                self.code.get(at).get(length).op(0x4F);
                self.give_up_if(&reason);
                self.code.get(at).i32(1).op(0x74).get(start).op(0x6A);
                // `i32.load16_u`
                self.code.op(0x2F).op(0x01).op(0x00);
                self.keep(*to, kind, Form::I32, after[*to])?;
            }
            Op::LoadElement(to, kind, elements, index) => {
                let offset = self.element(*elements, index, false)?;
                let form = Form::of(kind, after[*to]);
                self.now[*to] = form;
                if form == Form::None {
                    self.code.op(0x1A);
                } else {
                    let from = self.layout.element_forms[*elements];
                    self.code.load(from, offset);
                    self.keep(*to, kind, from, after[*to])?;
                }
            }
            Op::StoreElement(elements, index, value) => {
                let offset = self.element(*elements, index, true)?;
                let form = self.layout.element_forms[*elements];
                if form == Form::None {
                    self.code.op(0x1A);
                } else {
                    self.push(value, form)?;
                    self.code.store(form, offset);
                }
            }
            Op::Push(to, kind, elements, value) => {
                let length = self.arrays[elements];
                let form = self.layout.element_forms[*elements];
                self.longer(*elements);
                if form != Form::None {
                    self.code.get(length).i32(1).op(0x6B);
                    self.code.i32(size(form) as i32).op(0x74);
                    self.push(value, form)?;
                    self.code.store(form, self.layout.starts[*elements]);
                }
                self.code.get(length);
                self.keep(*to, kind, Form::I32, after[*to])?;
            }
            Op::Call(to, kind, called, arguments) => {
                let forms = self.needs.forms(self.flow, *called, 0);
                let instance = &self.flow.instances[*called];
                for (i, value) in arguments.iter().enumerate() {
                    self.push(value, forms[instance.argument_at(i)])?;
                }
                self.code.call(FIRST + *called as u32);
                let returned = instance.returned.clone().unwrap_or(Kind::Mixed);
                let from = Form::of(&returned, self.needs.returned[*called]);
                self.now[*to] = Form::None;
                if from != Form::None {
                    self.keep(*to, kind, from, after[*to])?;
                }
                self.lengths(false);
            }
            Op::Math(to, kind, builtin, arguments) => {
                self.math(*to, kind, *builtin, arguments, after[*to])?
            }
            Op::Bail(reason) => self.give_up(reason.clone()),
        }
        Ok(())
    }

    fn math(
        &mut self,
        to: usize,
        kind: &Kind,
        builtin: Builtin,
        arguments: &[Use],
        need: Need,
    ) -> Written {
        let form = Form::of(kind, need);
        if form == Form::None {
            self.now[to] = form;
            return Ok(());
        }
        let first = &arguments[0];
        let from = match builtin {
            Builtin::Floor | Builtin::Ceil | Builtin::Trunc if matches!(kind, Kind::Int(_)) => {
                self.push(first, form)?;
                form
            }
            Builtin::Imul => {
                self.push(first, Form::Low)?;
                self.push(&arguments[1], Form::Low)?;
                self.code.op(0x6C);
                Form::I32
            }
            Builtin::Clz32 => {
                self.push(first, Form::Low)?;
                self.code.op(0x67);
                Form::I32
            }
            Builtin::Abs if matches!(kind, Kind::Int(_)) => {
                let [_, wide, _] = self.scratch;
                self.push(first, Form::I64)?;
                self.code.set(wide);
                self.code.get(wide).i64(0).get(wide).op(0x7D);
                self.code.get(wide).i64(0).op(0x59).op(0x1B);
                Form::I64
            }
            Builtin::Min | Builtin::Max if matches!(kind, Kind::Int(_)) => {
                let second = &arguments[1];
                let between = Self::common(&first.kind, &second.kind);
                self.push(first, between)?;
                self.push(second, between)?;
                self.push(first, between)?;
                self.push(second, between)?;
                self.code.op(match (between, builtin) {
                    (Form::I32, Builtin::Min) => 0x48,
                    (Form::I32, _) => 0x4A,
                    (_, Builtin::Min) => 0x53,
                    _ => 0x55,
                });
                self.code.op(0x1B);
                between
            }
            _ => {
                for value in arguments {
                    self.push(value, Form::F64)?;
                }
                self.code.op(match builtin {
                    Builtin::Floor => 0x9C,
                    Builtin::Ceil => 0x9B,
                    Builtin::Trunc => 0x9D,
                    Builtin::Abs => 0x99,
                    Builtin::Sqrt => 0x9F,
                    Builtin::Min => 0xA4,
                    Builtin::Max => 0xA5,
                    _ => return Err(format!("{builtin:?}")),
                });
                Form::F64
            }
        };
        let from = if form == Form::Low && from == Form::I32 {
            form
        } else {
            from
        };
        self.keep(to, kind, from, need)
    }

    /// Goes from one block to another: brings each register into the form that it has there.
    fn leave(&mut self, block: usize, target: usize) -> Written {
        let blocks = self.flow.instances[self.index].blocks();
        let forms = self.needs.forms(self.flow, self.index, target);
        // The kinds at the end of the block: from what it starts with and its steps.
        let now = self.now.clone();
        let kinds = self.kinds_after(block);
        let Some(there) = &blocks[target].before else {
            self.code.op(0x00);
            return Ok(());
        };
        for (register, form) in forms.iter().enumerate() {
            if *form == Form::None || now[register] == *form {
                continue;
            }
            if matches!(there.kinds[register], Kind::Double)
                && !matches!(kinds[register], Kind::Double | Kind::Int(_))
            {
                return Err("a number that was none before".into());
            }
            let value = Use {
                at: register,
                kind: kinds[register].clone(),
            };
            if now[register] == Form::Low && *form == Form::I32 {
                // A condition says that the number fits, so its low bits are all of it.
                let from = self.kept(register, Form::Low)?;
                self.code.get(from);
            } else {
                self.push(&value, *form)?;
            }
            let local = self.kept(register, *form)?;
            self.code.set(local);
        }
        let (shape, around) = (&self.shape, &self.around);
        let is_back = shape.number[target] <= shape.number[block];
        if is_back || shape.is_merge[target] {
            let wanted = if is_back {
                Around::Loop(target)
            } else {
                Around::Block(target)
            };
            let depth = around
                .iter()
                .rev()
                .position(|around| *around == wanted)
                .ok_or("a jump to nowhere")?;
            self.code.with(0x0C, depth as u32);
            return Ok(());
        }
        self.tree(target)
    }

    fn kinds_after(&self, block: usize) -> Vec<Kind> {
        let block = &self.flow.instances[self.index].blocks()[block];
        let mut kinds = block
            .before
            .as_ref()
            .map_or_else(Vec::new, |state| state.kinds.clone());
        for op in &block.ops {
            match op {
                Op::Double(to, _) => kinds[*to] = Kind::Double,
                Op::Copy(to, kind, _)
                | Op::Arith(to, kind, ..)
                | Op::Bits(to, kind, ..)
                | Op::Compare(to, kind, ..)
                | Op::Truth(to, kind, ..)
                | Op::Neg(to, kind, _)
                | Op::LoadPlace(to, kind, _)
                | Op::Length(to, kind, _)
                | Op::TextLength(to, kind, _)
                | Op::CharCode(to, kind, ..)
                | Op::LoadElement(to, kind, ..)
                | Op::Push(to, kind, ..)
                | Op::Call(to, kind, ..)
                | Op::Math(to, kind, ..) => kinds[*to] = kind.clone(),
                Op::StorePlace(..) | Op::StoreElement(..) | Op::Bail(_) => {}
            }
        }
        kinds
    }

    fn tree(&mut self, block: usize) -> Written {
        let mut inner: Vec<usize> = self.shape.children[block]
            .iter()
            .copied()
            .filter(|child| self.shape.is_merge[*child])
            .collect();
        inner.sort_unstable_by_key(|child| std::cmp::Reverse(self.shape.number[*child]));
        if self.shape.is_loop[block] {
            self.code.op(0x03).op(0x40);
            self.around.push(Around::Loop(block));
            self.within(block, &inner)?;
            self.around.pop();
            self.code.end();
            self.code.op(0x00);
            return Ok(());
        }
        self.within(block, &inner)
    }

    fn within(&mut self, block: usize, inner: &[usize]) -> Written {
        if let Some((last, rest)) = inner.split_first() {
            self.code.op(0x02).op(0x40);
            self.around.push(Around::Block(*last));
            self.within(block, rest)?;
            self.around.pop();
            self.code.end();
            return self.tree(*last);
        }
        self.now = self.needs.forms(self.flow, self.index, block);
        self.inside.clear();
        self.values = (0..self.now.len()).collect();
        self.fresh = self.now.len();
        self.shifted.clear();
        self.linear.clear();
        self.addresses.clear();
        let flow = self.flow;
        let this = &flow.instances[self.index].blocks()[block];
        // What is read after each step.
        let mut after = vec![self.needs.after(flow, self.index, block)];
        for op in this.ops.iter().skip(1).rev() {
            let mut needs = after.last().cloned().unwrap_or_default();
            self.needs.back(flow, op, &mut needs);
            after.push(needs);
        }
        for op in &this.ops {
            let needs = after.pop().unwrap_or_default();
            self.step(op, &needs)?;
            self.note(op);
            if matches!(op, Op::Bail(_)) {
                return Ok(());
            }
            if let Op::LoadElement(_, _, elements, index) | Op::StoreElement(elements, index, _) =
                op
                && index.at != usize::MAX
                && matches!(&index.kind, Kind::Int(range) if range.fits_i32())
            {
                self.inside.push((*elements, index.at));
            }
            if let Some(written) = op.written()
                && super::fault() != 6
            {
                self.inside.retain(|(_, register)| *register != written);
            }
        }
        let Some(end) = &this.end else {
            return Err("a block without an end".into());
        };
        match end {
            End::Jump(target) => self.leave(block, *target),
            End::If(test, yes, no) => {
                match test {
                    Test::Truth(value) => self.truth(value)?,
                    Test::Compare(op, a, b) => self.compare(*op, a, b)?,
                }
                self.code.op(0x04).op(0x40);
                self.around.push(Around::Other);
                let now = self.now.clone();
                self.leave(block, *yes)?;
                self.code.op(0x05);
                self.now = now;
                self.leave(block, *no)?;
                self.code.end();
                self.around.pop();
                self.code.op(0x00);
                Ok(())
            }
            End::Switch(value, low, targets, other) => {
                let count = targets.len();
                for _ in 0..=count {
                    self.code.op(0x02).op(0x40);
                    self.around.push(Around::Other);
                }
                if value.kind.as_range().is_some_and(|range| range.fits_i32()) {
                    self.push(value, Form::I32)?;
                    self.code.i32(*low).op(0x6B);
                } else {
                    let [_, wide, _] = self.scratch;
                    self.push(value, Form::I64)?;
                    self.code.i64(i64::from(*low)).op(0x7D).tee(wide).op(0xA7);
                    self.code.i32(count as i32);
                    self.code.get(wide).i64(count as i64).op(0x54).op(0x1B);
                }
                self.code.with(0x0E, count as u32);
                for i in 0..=count {
                    unsigned(&mut self.code.0, i as u64);
                }
                let now = self.now.clone();
                for target in targets.iter().chain([other]) {
                    self.code.end();
                    self.around.pop();
                    self.now = now.clone();
                    self.leave(block, *target)?;
                }
                Ok(())
            }
            End::Return(value) => self.give_back(value),
            End::Bail(reason) => {
                self.give_up(reason.clone());
                Ok(())
            }
        }
    }

    fn give_back(&mut self, value: &Use) -> Written {
        if self.index == 0 {
            let whole = Form::I64;
            let (tag, form) = match &value.kind {
                Kind::Undefined => (UNDEFINED, Form::None),
                Kind::Null => (NULL, Form::None),
                Kind::Bool(..) => (BOOL, Form::I32),
                Kind::Int(range) if range.minus_zero => (DOUBLE, Form::F64),
                Kind::Int(_) => (WHOLE, whole),
                Kind::Double => (DOUBLE, Form::F64),
                Kind::Node(node) => {
                    self.code.i32(0).i32(*node as i32);
                    self.code.store(Form::I32, RETURNED);
                    (NODE, Form::None)
                }
                Kind::Text(text) => {
                    self.texts.push(text.clone());
                    self.code.i32(0).i32(self.texts.len() as i32 - 1);
                    self.code.store(Form::I32, RETURNED);
                    (TEXT, Form::None)
                }
                Kind::Unset | Kind::Mixed => {
                    self.give_up("one of several kinds is returned".into());
                    return Ok(());
                }
            };
            self.code.i32(0).i32(tag).store(Form::I32, RETURNED_KIND);
            if form != Form::None {
                self.code.i32(0);
                self.push(value, form)?;
                self.code.store(form, RETURNED);
            }
        }
        let kind = self.flow.instances[self.index]
            .returned
            .clone()
            .unwrap_or(Kind::Mixed);
        self.push(value, Form::of(&kind, self.needs.returned[self.index]))?;
        self.code.op(0x0F);
        Ok(())
    }

    /// The body of the function with its locals.
    fn function(mut self) -> Result<Vec<u8>, Refused> {
        let flow = self.flow;
        let (mut arrays, mut strings) = (Vec::new(), Vec::new());
        for op in flow.instances[self.index]
            .blocks()
            .iter()
            .flat_map(|block| &block.ops)
        {
            match op {
                Op::LoadElement(_, _, elements, _)
                | Op::StoreElement(elements, ..)
                | Op::Push(_, _, elements, _) => arrays.push(*elements),
                Op::Length(_, _, node) => arrays.push(self.array_of(*node)?),
                Op::CharCode(_, _, node, _) | Op::TextLength(_, _, node) => strings.push(*node),
                _ => {}
            }
        }
        for elements in arrays {
            if !self.arrays.contains_key(&elements) {
                let length = self.local(I32);
                self.arrays.insert(elements, length);
            }
        }
        self.lengths(true);
        if let Some(quick) = self.quick.filter(|_| !self.is_quick) {
            let mut sure: Vec<_> = self.sure.iter().map(|(i, bound)| (*i, *bound)).collect();
            sure.sort_unstable();
            self.code.i32(0);
            for (elements, bound) in sure {
                let length = self.arrays[&elements];
                self.code.get(length).i32(bound as i32).op(0x49).op(0x72);
            }
            self.code.op(0x45).op(0x04).op(0x40);
            self.code.i32(0).i32(0).load(Form::I32, QUICK);
            self.code.i32(1).op(0x6A).store(Form::I32, QUICK);
            for parameter in 0..self.parameters {
                self.code.get(parameter as u32);
            }
            self.code.call(quick).op(0x0F).end();
        }
        for node in strings {
            if !self.strings.contains_key(&node) {
                let pair = (self.local(I32), self.local(I32));
                self.strings.insert(node, pair);
                let at = self.layout.text_nodes.iter().position(|text| *text == node);
                let header = self.layout.text(at.ok_or("a text without a place")?);
                self.code.i32(0).load(Form::I32, header).set(pair.0);
                self.code.i32(0).load(Form::I32, header + 4).set(pair.1);
            }
        }
        // The first block can be the start of a loop, so the arguments are in their form already.
        self.tree(0)?;
        self.code.op(0x00).end();
        let mut body = Vec::new();
        let own = &self.locals[self.parameters..];
        unsigned(&mut body, own.len() as u64);
        for kind in own {
            body.extend_from_slice(&[1, *kind]);
        }
        body.extend_from_slice(&self.code.0);
        Ok(body)
    }
}

/// How long an array has to be for this index to be in it, if the kind says so and it is not much.
fn bound(index: &Use) -> Option<u32> {
    match &index.kind {
        Kind::Int(range) if range.lo >= 0 && range.hi < 1 << 20 && !range.minus_zero => {
            Some(range.hi as u32 + u32::from(super::fault() != 4))
        }
        _ => None,
    }
}

pub(super) const NO_ROOM: &str = "no room for another element";

fn section(out: &mut Vec<u8>, number: u8, items: &[Vec<u8>]) {
    let mut body = Vec::new();
    unsigned(&mut body, items.len() as u64);
    for item in items {
        body.extend_from_slice(item);
    }
    out.push(number);
    unsigned(out, body.len() as u64);
    out.extend_from_slice(&body);
}

fn function_type(parameters: &[u8], results: &[u8]) -> Vec<u8> {
    let mut out = vec![0x60];
    for list in [parameters, results] {
        unsigned(&mut out, list.len() as u64);
        out.extend_from_slice(list);
    }
    out
}

/// The low 32 bits of any double, as `ToInt32` gives them.
fn low_bits() -> Vec<u8> {
    let mut code = Code::default();
    // Locals: 0 the double, 1 the bits, 2 the exponent.
    code.get(0)
        .op(0x99)
        .f64(9_223_372_036_854_775_808.0)
        .op(0x63);
    code.op(0x04).op(0x40);
    code.get(0).whole().op(0xA7).op(0x0F).end();
    code.get(0).op(0xBD).tee(1).i64(52).op(0x88).i64(0x7FF);
    code.op(0x83).i64(1075).op(0x7D).tee(2);
    // No bit of it is left in the low 32, or it is no number.
    code.i64(31).op(0x55);
    code.op(0x04).op(0x40).i32(0).op(0x0F).end();
    code.get(1)
        .i64(0xF_FFFF_FFFF_FFFF)
        .op(0x83)
        .i64(0x10_0000_0000_0000)
        .op(0x84);
    code.get(2).op(0x86).op(0xA7).set(3);
    code.i32(0).get(3).op(0x6B).get(3);
    code.get(1).i64(0).op(0x53).op(0x1B).end();
    let mut body = vec![2, 2, I64, 1, I32];
    body.extend_from_slice(&code.0);
    body
}

/// Writes the module for all functions that were looked at.
pub(super) fn module(flow: &Flow<'_>, needs: &Needs, counts: &[u32]) -> Result<Module, Refused> {
    let count = flow.instances[0].argument_kinds().len() as u32;
    let first = needs.forms(flow, 0, 0);
    let argument_forms: Vec<Form> = (0..count as usize)
        .map(|i| first[flow.instances[0].argument_at(i)])
        .collect();
    let places = (ARGUMENTS + 8 * count).next_multiple_of(16);
    let elements = places + 16 * flow.heap.places.len() as u32;
    let texts = elements + 16 * flow.heap.elements.len() as u32;
    let text_nodes: Vec<usize> = (0..flow.heap.nodes.len())
        .filter(|node| matches!(flow.heap.nodes[*node].what, What::Text))
        .filter(|node| {
            flow.instances
                .iter()
                .flat_map(|instance| instance.blocks())
                .flat_map(|block| &block.ops)
                .any(|op| matches!(op, Op::CharCode(_, _, at, _) | Op::TextLength(_, _, at) if at == node))
        })
        .collect();
    let element_forms: Vec<Form> = flow
        .heap
        .elements
        .iter()
        .map(|elements| Form::of(&elements.class.kind(), elements.need))
        .collect();
    // No array starts so early that an address a little before it would be below 0.
    let mut end = u64::from(
        (texts + 8 * text_nodes.len() as u32)
            .next_multiple_of(16)
            .max(256),
    );
    let mut starts = Vec::new();
    for (count, form) in counts.iter().zip(&element_forms) {
        starts.push(end as u32);
        end = (end + (u64::from(*count) << size(*form))).next_multiple_of(16);
        if end > 1 << 30 {
            return Err("too much to copy".into());
        }
    }
    let layout = Layout {
        places,
        place_forms: flow
            .heap
            .places
            .iter()
            .map(|place| match place.held {
                super::heap::Held::Scalar(class) => Form::of(&class.kind(), place.need),
                super::heap::Held::Node(_) => Form::None,
            })
            .collect(),
        elements,
        element_forms,
        starts,
        capacities: counts.to_vec(),
        texts,
        end: end as u32,
        text_nodes,
        argument_forms,
    };

    let mut types = vec![
        function_type(&[F64, F64], &[F64]),
        function_type(&[F64], &[I32]),
        function_type(&[I32], &[]),
        function_type(&[], &[]),
    ];
    let mut functions: Vec<Vec<u8>> = vec![vec![1], vec![2]];
    let mut give_up = Code::default();
    give_up.i32(0).get(0).store(Form::I32, REASON).end();
    let mut bodies = vec![low_bits(), [vec![0], give_up.0].concat()];
    let (mut reasons, mut constants) = (Vec::new(), Vec::new());
    // Functions whose indexes are mostly known to be small get a second body without the checks for them.
    let mut sure: Vec<FxHashMap<usize, u32>> = Vec::new();
    let mut all: Vec<(usize, bool)> = (0..flow.instances.len()).map(|i| (i, false)).collect();
    let mut quick = vec![None; flow.instances.len()];
    for (index, instance) in flow.instances.iter().enumerate() {
        let mut bounds = FxHashMap::default();
        let mut count = 0;
        for op in instance.blocks().iter().flat_map(|block| &block.ops) {
            if let Op::LoadElement(_, _, elements, at) | Op::StoreElement(elements, at, _) = op
                && let Some(bound) = bound(at)
                && bound <= layout.capacities[*elements]
            {
                let most = bounds.entry(*elements).or_insert(0);
                *most = bound.max(*most);
                count += 1;
            }
        }
        if count >= 4 {
            // Behind the way in.
            quick[index] = Some(FIRST + all.len() as u32 + 1);
            all.push((index, true));
        }
        sure.push(bounds);
    }
    let mut bodies_quick = Vec::new();
    let mut functions_quick = Vec::new();
    for (index, is_quick) in all {
        let instance = &flow.instances[index];
        let forms = needs.forms(flow, index, 0);
        let mut locals = Vec::new();
        let mut kept = FxHashMap::default();
        for i in 0..instance.argument_kinds().len() {
            let at = instance.argument_at(i);
            if let Some(kind) = type_of(forms[at]) {
                kept.insert((at, kind), locals.len() as u32);
                locals.push(kind);
            }
        }
        let returned = instance.returned.as_ref().unwrap_or(&Kind::Mixed);
        let result = type_of(Form::of(returned, needs.returned[index]));
        types.push(function_type(&locals, result.as_slice()));
        let mut number = Vec::new();
        unsigned(&mut number, types.len() as u64 - 1);
        if is_quick {
            functions_quick.push(number);
        } else {
            functions.push(number);
        }

        let parameters = locals.len();
        let at = locals.len() as u32;
        locals.extend_from_slice(&[I32, I64, F64]);
        let targets: Vec<Vec<usize>> = instance
            .blocks()
            .iter()
            .map(|block| block.end.as_ref().map_or_else(Vec::new, End::targets))
            .collect();
        let writer = Writer {
            flow,
            needs,
            layout: &layout,
            reasons: &mut reasons,
            texts: &mut constants,
            index,
            shape: Shape::of(&targets)?,
            code: Code::default(),
            locals,
            parameters,
            kept,
            sure: sure[index].clone(),
            quick: quick[index],
            is_quick,
            arrays: FxHashMap::default(),
            strings: FxHashMap::default(),
            scratch: [at, at + 1, at + 2],
            now: Vec::new(),
            around: Vec::new(),
            inside: Vec::new(),
            values: Vec::new(),
            fresh: 0,
            shifted: FxHashMap::default(),
            linear: FxHashMap::default(),
            addresses: FxHashMap::default(),
        };
        let body = writer
            .function()
            .map_err(|reason| format!("{}: {reason}", instance.name()))?;
        if is_quick {
            bodies_quick.push(body);
        } else {
            bodies.push(body);
        }
    }
    // The way in takes the arguments from the memory.
    functions.push(vec![3]);
    let mut main = Code::default();
    for (i, form) in layout.argument_forms.iter().enumerate() {
        if *form != Form::None {
            main.i32(0).load(*form, ARGUMENTS + 8 * i as u32);
        }
    }
    main.call(FIRST);
    let returned = flow.instances[0].returned.as_ref().unwrap_or(&Kind::Mixed);
    if Form::of(returned, needs.returned[0]) != Form::None {
        main.op(0x1A);
    }
    main.end();
    bodies.push([vec![0], main.0].concat());
    functions.extend(functions_quick);
    bodies.extend(bodies_quick);

    let name = |text: &str| {
        let mut out = Vec::new();
        unsigned(&mut out, text.len() as u64);
        out.extend_from_slice(text.as_bytes());
        out
    };
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    section(&mut bytes, 1, &types);
    let import = [name("e"), name("remainder"), vec![0, 0]].concat();
    section(&mut bytes, 2, &[import]);
    section(&mut bytes, 3, &functions);
    // All of the arrays is there from the start; only texts make the memory larger.
    let mut pages = vec![0];
    unsigned(&mut pages, u64::from(layout.end.div_ceil(65536).max(1)));
    section(&mut bytes, 5, &[pages]);
    let mut run = [name("run"), vec![0]].concat();
    unsigned(&mut run, u64::from(FIRST) + flow.instances.len() as u64);
    section(&mut bytes, 7, &[[name("memory"), vec![2, 0]].concat(), run]);
    let bodies: Vec<Vec<u8>> = bodies
        .into_iter()
        .map(|body| {
            let mut out = Vec::new();
            unsigned(&mut out, body.len() as u64);
            out.extend_from_slice(&body);
            out
        })
        .collect();
    section(&mut bytes, 10, &bodies);
    Ok(Module {
        bytes,
        layout,
        reasons,
        texts: constants,
    })
}
