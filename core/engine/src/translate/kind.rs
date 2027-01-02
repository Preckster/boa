//! What is known of a value before the function runs.

use std::rc::Rc;

use boa_string::JsString;

/// The largest whole number up to which every whole number is a double: 2^53.
pub(super) const EXACT: i64 = 1 << 53;
pub(super) const I32_MIN: i64 = i32::MIN as i64;
pub(super) const I32_MAX: i64 = i32::MAX as i64;
pub(super) const U32_MAX: i64 = u32::MAX as i64;

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

/// A whole number between two bounds, both of which it can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Range {
    pub(super) lo: i64,
    pub(super) hi: i64,
    /// It is `lo` and a multiple of this. 0 if the bounds are the same.
    pub(super) step: i64,
    /// Whether the number can be -0. It is kept as 0 where nobody can tell the difference.
    pub(super) minus_zero: bool,
}

impl Range {
    pub(super) const fn new(lo: i64, hi: i64) -> Self {
        Self {
            lo,
            hi,
            step: if lo == hi { 0 } else { 1 },
            minus_zero: false,
        }
    }

    /// With a step: `lo` is one of the numbers, and the upper bound is taken down to the last one.
    pub(super) fn stepped(lo: i64, hi: i64, step: i64, minus_zero: bool) -> Self {
        let hi = if step > 1 {
            lo + (hi - lo) / step * step
        } else {
            hi
        };
        Self {
            lo,
            hi,
            step: if lo == hi { 0 } else { step.max(1) },
            minus_zero,
        }
    }

    /// Only the numbers between two other bounds, if there are any.
    pub(super) fn within(self, lo: i64, hi: i64) -> Option<Self> {
        let hi = hi.min(self.hi);
        let mut from = lo.max(self.lo);
        if self.step > 1 {
            from = self.lo + (from - self.lo + self.step - 1) / self.step * self.step;
        }
        (from <= hi).then(|| Self::stepped(from, hi, self.step, self.minus_zero))
    }

    /// The step of sums and differences of two such numbers.
    pub(super) fn common_step(self, other: Self) -> i64 {
        let step = gcd(self.step, other.step);
        if super::fault() == 9 { step * 2 } else { step }
    }

    pub(super) const fn fits_i32(self) -> bool {
        self.lo >= I32_MIN && self.hi <= I32_MAX
    }

    const fn is_exact(self) -> bool {
        self.lo >= -EXACT && self.hi <= EXACT
    }
}

/// What a comparison says of registers: each of them is a whole number in these bounds.
pub(super) type Facts = Rc<Vec<(usize, i64, i64)>>;

/// What is known of a value.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    /// A variable before its `let` has run.
    Unset,
    Undefined,
    Null,
    /// With what it says of registers if it is true, and if it is false.
    Bool(Option<bool>, Facts, Facts),
    Int(Range),
    Double,
    /// A text that the code holds.
    Text(JsString),
    /// An object, a function or a text of the engine: its place in the list of nodes.
    Node(usize),
    /// One of several kinds. Whoever reads it gives the call back to the interpreter.
    Mixed,
}

impl Kind {
    pub(super) fn int(lo: i64, hi: i64) -> Self {
        Self::range(Range::new(lo, hi))
    }

    /// A whole number, or a double if the bounds are too wide for the sums to be exact.
    pub(super) fn range(range: Range) -> Self {
        if range.is_exact() {
            Self::Int(range)
        } else {
            Self::Double
        }
    }

    pub(super) fn constant(value: f64) -> Self {
        #[allow(clippy::cast_possible_truncation, clippy::float_cmp)]
        if value.abs() <= EXACT as f64 && value.trunc() == value && !is_minus_zero(value) {
            Self::int(value as i64, value as i64)
        } else {
            Self::Double
        }
    }

    pub(super) fn bool() -> Self {
        Self::Bool(None, Facts::default(), Facts::default())
    }

    pub(super) fn known_bool(value: bool) -> Self {
        Self::Bool(Some(value), Facts::default(), Facts::default())
    }

    /// The same value as a number, as `ToNumber` makes it. `None` if that could run a script or needs the text.
    pub(super) fn number(&self) -> Option<Self> {
        Some(match self {
            Self::Undefined | Self::Double => Self::Double,
            Self::Null => Self::int(0, 0),
            Self::Bool(None, ..) => Self::int(0, 1),
            Self::Bool(Some(value), ..) => Self::int(i64::from(*value), i64::from(*value)),
            Self::Int(range) => Self::Int(*range),
            Self::Unset | Self::Text(_) | Self::Node(_) | Self::Mixed => return None,
        })
    }

    /// The bounds of the value as a number, if it is a whole one.
    pub(super) fn as_range(&self) -> Option<Range> {
        match self.number()? {
            Self::Int(range) => Some(range),
            _ => None,
        }
    }

    /// What is known if the value is one of the two.
    pub(super) fn join(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => Self::Int(Range::stepped(
                a.lo.min(b.lo),
                a.hi.max(b.hi),
                gcd(a.common_step(*b), a.lo - b.lo),
                a.minus_zero || b.minus_zero,
            )),
            (Self::Int(_) | Self::Double, Self::Int(_) | Self::Double) => Self::Double,
            (Self::Bool(a, a_true, a_false), Self::Bool(b, b_true, b_false)) => {
                // One that is never true says everything of the case that it is true.
                let join = |a_never: bool, a: &Facts, b_never: bool, b: &Facts| {
                    if a_never {
                        b.clone()
                    } else if b_never || a == b {
                        a.clone()
                    } else {
                        join_facts(a, b)
                    }
                };
                Self::Bool(
                    if a == b { *a } else { None },
                    join(*a == Some(false), a_true, *b == Some(false), b_true),
                    join(*a == Some(true), a_false, *b == Some(true), b_false),
                )
            }
            (a, b) if a == b => a.clone(),
            _ => Self::Mixed,
        }
    }

    /// The next wider one of a few steps, so that a loop comes to an end.
    pub(super) fn widened(&self, before: &Self) -> Self {
        let (Self::Int(now), Self::Int(before)) = (self, before) else {
            return self.clone();
        };
        let (mut now, was) = (*now, *now);
        if now.lo < before.lo {
            now.lo = [0, I32_MIN, -U32_MAX, -EXACT]
                .into_iter()
                .find(|step| *step <= now.lo)
                .unwrap_or(-EXACT);
        }
        if now.hi > before.hi {
            now.hi = [I32_MAX, U32_MAX, EXACT]
                .into_iter()
                .find(|step| *step >= now.hi)
                .unwrap_or(EXACT);
        }
        let step = gcd(now.step, was.lo - now.lo);
        Self::Int(Range::stepped(now.lo, now.hi, step, now.minus_zero))
    }
}

/// The facts that both have, with the wider bounds.
fn join_facts(a: &Facts, b: &Facts) -> Facts {
    Rc::new(
        a.iter()
            .filter_map(|&(register, lo, hi)| {
                b.iter()
                    .find(|fact| fact.0 == register)
                    .map(|fact| (register, lo.min(fact.1), hi.max(fact.2)))
            })
            .collect(),
    )
}

pub(super) fn is_minus_zero(value: f64) -> bool {
    value.to_bits() == (-0.0_f64).to_bits()
}

/// The kinds that a property, a variable, an argument or the elements of an array are checked for before a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Class {
    /// No value was seen.
    Nothing,
    Undefined,
    Null,
    Bool,
    /// A whole number that fits into 32 bits with a sign.
    I32,
    /// A whole number between -2^31 and 2^32.
    Word,
    Double,
    /// Something else, or several of them: no way to translate.
    Other,
}

impl Class {
    pub(super) fn join(self, other: Self) -> Self {
        match (self, other) {
            (a, b) if a == b => a,
            (Self::Nothing, a) | (a, Self::Nothing) => a,
            (Self::I32 | Self::Word | Self::Double, Self::I32 | Self::Word | Self::Double) => {
                self.max(other)
            }
            _ => Self::Other,
        }
    }

    pub(super) fn kind(self) -> Kind {
        match self {
            Self::Nothing | Self::I32 => Kind::int(I32_MIN, I32_MAX),
            Self::Undefined => Kind::Undefined,
            Self::Null => Kind::Null,
            Self::Bool => Kind::bool(),
            Self::Word => Kind::int(I32_MIN, U32_MAX),
            Self::Double => Kind::Double,
            Self::Other => Kind::Mixed,
        }
    }

    /// The narrowest class that holds every value of this kind.
    pub(super) fn of(kind: &Kind) -> Self {
        match kind {
            Kind::Undefined => Self::Undefined,
            Kind::Null => Self::Null,
            Kind::Bool(..) => Self::Bool,
            Kind::Int(range) if !range.minus_zero && range.fits_i32() => Self::I32,
            Kind::Int(range) if !range.minus_zero && range.lo >= I32_MIN && range.hi <= U32_MAX => {
                Self::Word
            }
            Kind::Int(_) | Kind::Double => Self::Double,
            Kind::Unset | Kind::Text(_) | Kind::Node(_) | Kind::Mixed => Self::Other,
        }
    }

    #[allow(clippy::cast_possible_truncation, clippy::float_cmp)]
    pub(super) fn of_number(value: f64) -> Self {
        if is_minus_zero(value) || value.trunc() != value {
            Self::Double
        } else if value >= I32_MIN as f64 && value <= I32_MAX as f64 {
            Self::I32
        } else if value >= 0.0 && value <= U32_MAX as f64 {
            Self::Word
        } else {
            Self::Double
        }
    }

    pub(super) fn holds(self, other: Self) -> bool {
        self.join(other) == self
    }
}

/// How much of a number the rest of the function can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(super) enum Need {
    /// Nobody reads it.
    #[default]
    Nothing,
    /// The low 32 bits of a whole number.
    Low,
    /// The number, but not whether a zero is -0.
    Number,
    /// All of it.
    All,
}

/// How a value is kept in the module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    /// Not at all: the kind says everything, or nobody reads it.
    None,
    I32,
    /// Only the low 32 bits of the number, in an `i32`.
    Low,
    I64,
    F64,
}

impl Form {
    pub(super) fn of(kind: &Kind, need: Need) -> Self {
        if need == Need::Nothing {
            return Self::None;
        }
        match kind {
            Kind::Bool(None, ..) => Self::I32,
            Kind::Int(range) if range.lo == range.hi && !range.minus_zero => Self::None,
            Kind::Int(range) if range.minus_zero && need == Need::All => Self::F64,
            Kind::Int(range) if range.fits_i32() => Self::I32,
            Kind::Int(_) if need == Need::Low => Self::Low,
            Kind::Int(_) => Self::I64,
            Kind::Double => Self::F64,
            _ => Self::None,
        }
    }
}
