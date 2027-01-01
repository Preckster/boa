//! How much of each value the rest of the functions can tell: goes through them backwards.
//!
//! The sum of two whole numbers of which only the low 32 bits are read later can be made in 32 bits, as long as the
//! true sum is exact. This is where most of the gain at a hash comes from.

use super::{
    flow::{Arith, Block, End, Flow, Op, Test, Use},
    heap::Builtin,
    kind::{Form, Kind, Need},
};

/// What a step reads that is not a register.
pub(super) enum Outside {
    Place(usize, Need),
    Elements(usize, Need),
    Returned(usize, Need),
}

pub(super) struct Needs {
    /// For each function and block, what is read of each register from its start on.
    pub(super) before: Vec<Vec<Vec<Need>>>,
    /// What is read of the value that a function returns.
    pub(super) returned: Vec<Need>,
}

/// What a value of any kind has to give so that it can become this kind with this need.
fn into(kind: &Kind, need: Need) -> Need {
    if *kind == Kind::Double && need > Need::Nothing {
        Need::All
    } else {
        need
    }
}

fn raise(needs: &mut [Need], value: &Use, need: Need) {
    if let Some(old) = needs.get_mut(value.at) {
        *old = need.max(*old);
    }
}

/// For a result that is exact, what is needed of the operands.
fn passed(kind: &Kind, need: Need) -> Need {
    match (kind, need) {
        (_, Need::Nothing) => Need::Nothing,
        (Kind::Int(_), _) if super::fault() == 2 => Need::Low,
        (Kind::Int(range), Need::All) if !range.minus_zero => Need::Number,
        (Kind::Int(_), need) => need,
        _ => Need::All,
    }
}

impl Needs {
    pub(super) fn of(flow: &mut Flow<'_>) -> Self {
        for place in &mut flow.heap.places {
            if place.written {
                place.need = Need::All;
            }
        }
        for elements in &mut flow.heap.elements {
            if elements.written {
                elements.need = Need::All;
            }
        }
        let mut needs = Self {
            before: flow
                .instances
                .iter()
                .map(|instance| {
                    vec![vec![Need::Nothing; instance.size()]; instance.blocks().len()]
                })
                .collect(),
            returned: vec![Need::Nothing; flow.instances.len()],
        };
        needs.returned[0] = Need::All;
        loop {
            let mut changed = false;
            for index in 0..flow.instances.len() {
                for block in (0..flow.instances[index].blocks().len()).rev() {
                    let mut now = needs.after(flow, index, block);
                    let count = flow.instances[index].blocks()[block].ops.len();
                    for op in (0..count).rev() {
                        let op = flow.instances[index].blocks()[block].ops[op].clone();
                        let read = needs.back(flow, &op, &mut now);
                        changed |= needs.note(flow, read);
                    }
                    if needs.before[index][block] != now {
                        needs.before[index][block] = now;
                        changed = true;
                    }
                }
            }
            if !changed {
                return needs;
            }
        }
    }

    /// What is read after the last step of a block.
    pub(super) fn after(&self, flow: &Flow<'_>, index: usize, block: usize) -> Vec<Need> {
        let instance = &flow.instances[index];
        let blocks: &[Block] = instance.blocks();
        let mut now = vec![Need::Nothing; instance.size()];
        let Some(end) = &blocks[block].end else {
            return now;
        };
        for target in end.targets() {
            let Some(state) = &blocks[target].before else {
                continue;
            };
            for (at, need) in self.before[index][target].iter().enumerate() {
                now[at] = now[at].max(into(&state.kinds[at], *need));
            }
        }
        match end {
            End::If(Test::Truth(value), ..) | End::Switch(value, ..) => {
                raise(&mut now, value, Need::Number);
            }
            End::If(Test::Compare(_, a, b), ..) => {
                raise(&mut now, a, Need::Number);
                raise(&mut now, b, Need::Number);
            }
            End::Return(value) => {
                let kind = instance.returned.as_ref().unwrap_or(&Kind::Mixed);
                raise(&mut now, value, into(kind, self.returned[index]));
            }
            End::Jump(_) | End::Bail(_) => {}
        }
        now
    }

    /// Keeps what a step reads outside of its function. Whether that is more than before.
    fn note(&mut self, flow: &mut Flow<'_>, read: Option<Outside>) -> bool {
        let (old, need) = match read {
            None => return false,
            Some(Outside::Place(at, need)) => (&mut flow.heap.places[at].need, need),
            Some(Outside::Elements(at, need)) => (&mut flow.heap.elements[at].need, need),
            Some(Outside::Returned(at, need)) => (&mut self.returned[at], need),
        };
        let more = need > *old;
        *old = need.max(*old);
        more
    }

    /// What is read before a step, from what is read after it, and what it reads outside of its function.
    pub(super) fn back(&self, flow: &Flow<'_>, op: &Op, now: &mut [Need]) -> Option<Outside> {
        let mut take = |at: usize| std::mem::take(&mut now[at]);
        match op {
            Op::Copy(to, _, from) => {
                let need = take(*to);
                raise(now, from, need);
            }
            Op::Double(to, _) | Op::Length(to, ..) | Op::TextLength(to, ..) => {
                take(*to);
            }
            Op::Arith(to, kind, op, a, b) => {
                let need = passed(kind, take(*to));
                let need = if *op == Arith::Mod && need == Need::Low {
                    Need::Number
                } else {
                    need
                };
                raise(now, a, need);
                raise(now, b, need);
            }
            Op::Neg(to, kind, a) => {
                let need = passed(kind, take(*to));
                raise(now, a, need);
            }
            Op::Bits(to, _, _, a, b) => {
                if take(*to) > Need::Nothing {
                    raise(now, a, Need::Low);
                    raise(now, b, Need::Low);
                }
            }
            Op::Compare(to, _, _, a, b) => {
                if take(*to) > Need::Nothing {
                    raise(now, a, Need::Number);
                    raise(now, b, Need::Number);
                }
            }
            Op::Truth(to, _, a, _) => {
                if take(*to) > Need::Nothing {
                    raise(now, a, Need::Number);
                }
            }
            Op::LoadPlace(to, _, place) => {
                return Some(Outside::Place(*place, take(*to)));
            }
            Op::StorePlace(_, value) => raise(now, value, Need::All),
            Op::CharCode(to, _, _, index) => {
                take(*to);
                raise(now, index, Need::Number);
            }
            Op::LoadElement(to, _, elements, index) => {
                let need = take(*to);
                raise(now, index, Need::Number);
                return Some(Outside::Elements(*elements, need));
            }
            Op::StoreElement(_, index, value) => {
                raise(now, index, Need::Number);
                raise(now, value, Need::All);
            }
            Op::Push(to, _, _, value) => {
                take(*to);
                raise(now, value, Need::All);
            }
            Op::Call(to, _, called, arguments) => {
                let need = take(*to);
                let instance = &flow.instances[*called];
                for (i, value) in arguments.iter().enumerate() {
                    let read = self.before[*called][0][instance.argument_at(i)];
                    raise(now, value, into(&instance.argument_kinds()[i], read));
                }
                return Some(Outside::Returned(*called, need));
            }
            Op::Math(to, kind, builtin, arguments) => {
                let need = take(*to);
                if need > Need::Nothing {
                    let need = match builtin {
                        Builtin::Imul | Builtin::Clz32 => Need::Low,
                        Builtin::Floor | Builtin::Ceil | Builtin::Trunc => passed(kind, need),
                        Builtin::Abs | Builtin::Min | Builtin::Max
                            if matches!(kind, Kind::Int(_)) =>
                        {
                            Need::Number
                        }
                        _ => Need::All,
                    };
                    for value in arguments {
                        raise(now, value, need);
                    }
                }
            }
            Op::Bail(_) => now.fill(Need::Nothing),
        }
        None
    }

    /// The form in which each register is kept at the start of a block.
    pub(super) fn forms(&self, flow: &Flow<'_>, index: usize, block: usize) -> Vec<Form> {
        let Some(state) = &flow.instances[index].blocks()[block].before else {
            return Vec::new();
        };
        state
            .kinds
            .iter()
            .zip(&self.before[index][block])
            .map(|(kind, need)| Form::of(kind, *need))
            .collect()
    }
}
