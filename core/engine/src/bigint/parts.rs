//! Arithmetic on large integers in parts, so that the host can stop it.
//!
//! `num-bigint` answers one question at a time, and a script can ask one that takes minutes. The
//! functions here divide the numbers until each question to `num-bigint` is short, and look at the
//! flag of [`Context::interrupt_flag`] before each. Numbers that are short from the start go to
//! `num-bigint` as they are, without a look at the flag.

use super::RawBigInt;
use crate::{Context, JsResult};
use num_bigint::Sign;
use num_integer::Integer;
use num_traits::{One, Zero, pow::Pow};

/// Bits of the numbers that `num-bigint` works on at once: some tens of milliseconds. A multiple of
/// 64. The unit tests take every way with small numbers.
const PART: u64 = if cfg!(test) { 1 << 10 } else { 1 << 20 };

/// A number of so few bits is multiplied and divided by at once, whatever the length of the other:
/// the time grows with that length alone.
const SHORT: u64 = 512;

/// Decimal digits that are read at once. Reading takes the square of their number.
const DIGITS: usize = if cfg!(test) { 1 << 6 } else { 1 << 16 };

/// `number = high * 2^at + low`, with `0 <= low < 2^at`.
fn split(number: &RawBigInt, at: u64) -> (RawBigInt, RawBigInt) {
    let high = number >> at;
    let low = number - (&high << at);
    (high, low)
}

/// `x * y`
pub(super) fn mul(x: &RawBigInt, y: &RawBigInt, context: &Context) -> JsResult<RawBigInt> {
    if x.bits().max(y.bits()) <= PART {
        return Ok(x * y);
    }
    mul_parts(x, y, context)
}

fn mul_parts(x: &RawBigInt, y: &RawBigInt, context: &Context) -> JsResult<RawBigInt> {
    context.check_interrupt()?;
    let (short, long) = if x.bits() <= y.bits() {
        (x, y)
    } else {
        (y, x)
    };
    if short.bits() <= SHORT || long.bits() <= PART {
        return Ok(short * long);
    }

    if long.bits() > 2 * short.bits() {
        let at = (long.bits() / 2).next_multiple_of(64);
        let (high, low) = split(long, at);
        return Ok((mul_parts(&high, short, context)? << at) + mul_parts(&low, short, context)?);
    }

    // Toom-3, as `num-bigint` does it: both are polynomials of degree two in 2^at. The product, of
    // degree four, follows from its values at 0, 1, -1, -2 and infinity.
    let at = (long.bits() / 3 + 1).next_multiple_of(64);
    let values = |number: &RawBigInt| {
        let (rest, c0) = split(number, at);
        let (c2, c1) = split(&rest, at);
        let even = &c0 + &c2;
        let at_minus_1 = &even - &c1;
        let at_minus_2 = ((&at_minus_1 + &c2) << 1_u32) - &c0;
        [c0, even + c1, at_minus_1, at_minus_2, c2]
    };
    let (x, y) = (values(short), values(long));
    let r0 = mul_parts(&x[0], &y[0], context)?;
    let at_1 = mul_parts(&x[1], &y[1], context)?;
    let at_minus_1 = mul_parts(&x[2], &y[2], context)?;
    let at_minus_2 = mul_parts(&x[3], &y[3], context)?;
    let r4 = mul_parts(&x[4], &y[4], context)?;

    // Bodrato's sequence. Both divisions leave no remainder.
    let mut r3 = (at_minus_2 - &at_1) / 3_u32;
    let mut r1 = (at_1 - &at_minus_1) >> 1_u32;
    let mut r2 = at_minus_1 - &r0;
    r3 = ((&r2 - r3) >> 1_u32) + (&r4 << 1_u32);
    r2 += &r1 - &r4;
    r1 -= &r3;
    Ok((((((((r4 << at) + r3) << at) + r2) << at) + r1) << at) + r0)
}

/// `x ** exponent`. The caller has checked that the result is not too large.
pub(super) fn pow(x: &RawBigInt, exponent: u64, context: &Context) -> JsResult<RawBigInt> {
    if x.is_zero() || x.bits().saturating_mul(exponent) <= PART {
        return Ok(Pow::pow(x, exponent));
    }
    // The twos of `x` are a shift of the result.
    let twos = x.trailing_zeros().unwrap_or(0);
    let odd = x >> twos;
    let mut power = odd.clone();
    for bit in (0..exponent.ilog2()).rev() {
        power = mul_parts(&power, &power, context)?;
        if (exponent >> bit) & 1 == 1 {
            power = mul_parts(&power, &odd, context)?;
        }
    }
    Ok(power << (twos * exponent))
}

/// The quotient, rounded towards zero, and the remainder, which has the sign of `x`. `y` is not
/// zero.
pub(super) fn div_rem(
    x: &RawBigInt,
    y: &RawBigInt,
    context: &Context,
) -> JsResult<(RawBigInt, RawBigInt)> {
    if x.bits() <= 2 * PART || y.bits() <= SHORT || x.bits() < y.bits() {
        return Ok(x.div_rem(y));
    }
    let positive = |number: &RawBigInt| RawBigInt::from(number.magnitude().clone());
    let (quotient, rest) = divide(&positive(x), &positive(y), context)?;
    Ok((
        if x.sign() == y.sign() {
            quotient
        } else {
            -quotient
        },
        if x.sign() == Sign::Minus { -rest } else { rest },
    ))
}

/// Long division of positive numbers. A "digit" is as long as the divisor, or as `PART` if that is
/// longer.
fn divide(x: &RawBigInt, y: &RawBigInt, context: &Context) -> JsResult<(RawBigInt, RawBigInt)> {
    let (size, shift) = if y.bits() <= PART {
        (PART, 0)
    } else {
        // `two_by_one` halves `size` until it is at most `PART`, and wants the top bit set.
        let mut unit = 64;
        while y.bits().div_ceil(unit) * 64 > PART {
            unit *= 2;
        }
        let size = y.bits().next_multiple_of(unit);
        (size, size - y.bits())
    };
    let (x, y) = (x << shift, y << shift);

    let units = (size / 32) as usize;
    let digits = x.magnitude().to_u32_digits();
    let mut quotient = vec![0; digits.len().next_multiple_of(units)];
    let mut rest = RawBigInt::zero();
    for (digit, place) in digits
        .chunks(units)
        .zip(quotient.chunks_mut(units))
        .rev()
    {
        let number = (rest << size) + RawBigInt::from_slice(Sign::Plus, digit);
        let (q, r) = if y.bits() <= PART {
            context.check_interrupt()?;
            number.div_rem(&y)
        } else {
            two_by_one(&number, &y, size, context)?
        };
        let q = q.magnitude().to_u32_digits();
        place[..q.len()].copy_from_slice(&q);
        rest = r;
    }
    Ok((RawBigInt::new(Sign::Plus, quotient), rest >> shift))
}

/// Burnikel and Ziegler's division: `x / y`, where `y` has `size` bits and `x < y * 2^size`.
fn two_by_one(
    x: &RawBigInt,
    y: &RawBigInt,
    size: u64,
    context: &Context,
) -> JsResult<(RawBigInt, RawBigInt)> {
    if size <= PART {
        context.check_interrupt()?;
        return Ok(x.div_rem(y));
    }
    let half = size / 2;
    let (high, low) = split(x, half);
    let (q1, rest) = three_by_two(&high, y, half, context)?;
    let (q0, rest) = three_by_two(&((rest << half) + low), y, half, context)?;
    Ok(((q1 << half) + q0, rest))
}

/// `x / y`, where `y` has `2 * half` bits and `x < y * 2^half`.
fn three_by_two(
    x: &RawBigInt,
    y: &RawBigInt,
    half: u64,
    context: &Context,
) -> JsResult<(RawBigInt, RawBigInt)> {
    let (y1, y0) = split(y, half);
    let (high, low) = split(x, half);
    // The quotient by the upper half of `y`, which is too large by two at most.
    let (mut quotient, rest) = if (&high >> half) < y1 {
        two_by_one(&high, &y1, half, context)?
    } else {
        let quotient: RawBigInt = (RawBigInt::one() << half) - 1_u32;
        let rest = high - (&y1 << half) + &y1;
        (quotient, rest)
    };
    let mut rest = (rest << half) + low - mul(&quotient, &y0, context)?;
    while rest.sign() == Sign::Minus {
        quotient -= 1_u32;
        rest += y;
    }
    Ok((quotient, rest))
}

/// `x` modulo `y`, with the sign of `y`, which is not zero.
pub(super) fn mod_floor(x: &RawBigInt, y: &RawBigInt, context: &Context) -> JsResult<RawBigInt> {
    let (_, rest) = div_rem(x, y, context)?;
    Ok(if rest.is_zero() || rest.sign() == y.sign() {
        rest
    } else {
        rest + y
    })
}

/// The digits of `x` in the base `radix`.
pub(super) fn to_text(x: &RawBigInt, radix: u32, context: &Context) -> JsResult<String> {
    // Of a power of two every digit is some bits.
    if x.bits() <= PART || radix.is_power_of_two() {
        return Ok(x.to_str_radix(radix));
    }
    let positive = RawBigInt::from(x.magnitude().clone());

    // Powers of the base, each the square of the one before, and the number of their zeros. `x` is
    // less than the square of the last.
    let zeros = PART / u64::from(u32::BITS - radix.leading_zeros());
    let mut powers = vec![(Pow::pow(RawBigInt::from(radix), zeros), zeros as usize)];
    while let Some((last, zeros)) = powers.last()
        && 2 * last.bits() <= x.bits() + 1
    {
        let next = (mul(last, last, context)?, 2 * zeros);
        powers.push(next);
    }

    let mut text = String::new();
    if x.sign() == Sign::Minus {
        text.push('-');
    }
    write_digits(&positive, radix, &powers, None, &mut text, context)?;
    Ok(text)
}

/// Appends the digits of `x`, with zeros in front up to `width` of them if that is given. `x` is
/// less than the square of the last of `powers`, or than the first power if there are none.
fn write_digits(
    x: &RawBigInt,
    radix: u32,
    powers: &[(RawBigInt, usize)],
    width: Option<usize>,
    text: &mut String,
    context: &Context,
) -> JsResult<()> {
    let Some(((power, zeros), powers)) = powers.split_last() else {
        context.check_interrupt()?;
        let digits = x.to_str_radix(radix);
        let missing = width.unwrap_or(0).saturating_sub(digits.len());
        text.extend(std::iter::repeat_n('0', missing));
        text.push_str(&digits);
        return Ok(());
    };
    let (high, low) = div_rem(x, power, context)?;
    if width.is_none() && high.is_zero() {
        return write_digits(&low, radix, powers, None, text, context);
    }
    let high_width = width.map(|width| width - zeros);
    write_digits(&high, radix, powers, high_width, text, context)?;
    write_digits(&low, radix, powers, Some(*zeros), text, context)
}

/// The number that `text` writes with decimal digits and perhaps a sign, or `None` if it does not.
pub(super) fn from_decimal(text: &str, context: &Context) -> JsResult<Option<RawBigInt>> {
    if text.len() <= DIGITS {
        return Ok(RawBigInt::parse_bytes(text.as_bytes(), 10));
    }
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text).as_bytes();
    if !digits.iter().all(u8::is_ascii_digit) {
        return Ok(None);
    }

    // The lowest digits first. Then every two neighbours become one, until one is left.
    let mut numbers = Vec::with_capacity(digits.len().div_ceil(DIGITS));
    for part in digits.rchunks(DIGITS) {
        context.check_interrupt()?;
        numbers.push(RawBigInt::parse_bytes(part, 10).unwrap_or_default());
    }
    let mut base = Pow::pow(RawBigInt::from(10), DIGITS);
    while numbers.len() > 1 {
        let mut joined = Vec::with_capacity(numbers.len().div_ceil(2));
        for pair in numbers.chunks(2) {
            joined.push(match pair {
                [low, high] => mul(high, &base, context)? + low,
                _ => pair[0].clone(),
            });
        }
        numbers = joined;
        if numbers.len() > 1 {
            base = mul(&base, &base, context)?;
        }
    }
    let number = numbers.pop().unwrap_or_default();
    Ok(Some(if text.starts_with('-') {
        -number
    } else {
        number
    }))
}

#[cfg(test)]
mod tests {
    use super::{DIGITS, PART, RawBigInt, div_rem, from_decimal, mod_floor, mul, pow, to_text};
    use crate::Context;
    use num_bigint::Sign;
    use num_integer::Integer;
    use num_traits::pow::Pow;

    /// Numbers of `bits` bits: with bits by chance, with all bits, and with the first and last one.
    fn numbers(bits: u64) -> Vec<RawBigInt> {
        let one = RawBigInt::from(1);
        // xorshift, so that every run has the same numbers.
        let mut state = 0x9E37_79B9_7F4A_7C15 ^ bits;
        let digits = (0..bits.div_ceil(32))
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u32
            })
            .collect();
        let top = &one << (bits - 1);
        let by_chance = (RawBigInt::new(Sign::Plus, digits) % &top) + &top;
        vec![by_chance, (&one << bits) - 1, top + 1]
    }

    /// Of every length that matters, and of both signs.
    fn all_numbers() -> Vec<RawBigInt> {
        let mut all = Vec::new();
        for bits in [
            1,
            64,
            511,
            513,
            PART - 1,
            PART,
            PART + 1,
            2 * PART + 1,
            3 * PART,
            5 * PART + 7,
            16 * PART,
            33 * PART + 100,
        ] {
            for number in numbers(bits) {
                all.push(-&number);
                all.push(number);
            }
        }
        all
    }

    #[test]
    fn products_quotients_and_remainders_are_those_of_num_bigint() {
        let context = Context::default();
        let all = all_numbers();
        for x in &all {
            for y in &all {
                let product = mul(x, y, &context).expect("not stopped");
                assert_eq!(product, x * y, "{} * {} bits", x.bits(), y.bits());
                assert_eq!(
                    div_rem(x, y, &context).expect("not stopped"),
                    x.div_rem(y),
                    "{} / {} bits",
                    x.bits(),
                    y.bits()
                );
                // The largest and the smallest remainder.
                for close in [&product - 1, product.clone(), product + 1] {
                    assert_eq!(
                        div_rem(&close, y, &context).expect("not stopped"),
                        close.div_rem(y)
                    );
                }
                assert_eq!(
                    mod_floor(x, y, &context).expect("not stopped"),
                    x.mod_floor(y)
                );
            }
        }
    }

    #[test]
    fn powers_are_those_of_num_bigint() {
        let context = Context::default();
        for x in [-24_i64, -3, -2, -1, 0, 1, 2, 3, 10, 48, 1_000_003] {
            let x = RawBigInt::from(x);
            for exponent in [0_u64, 1, 2, 3, 1023, 1024, 1025, 5000, 9999] {
                assert_eq!(
                    pow(&x, exponent, &context).expect("not stopped"),
                    Pow::pow(&x, exponent),
                    "{x} ** {exponent}"
                );
            }
        }
    }

    #[test]
    fn texts_are_those_of_num_bigint() {
        let context = Context::default();
        let mut all = all_numbers();
        // Around the powers that the text is divided at.
        for zeros in [256_u64, 512, 1024, 2048, 4096] {
            let power = Pow::pow(RawBigInt::from(10), zeros);
            all.extend([&power - 1, power.clone(), power + 1]);
        }
        for x in &all {
            for radix in [2, 3, 10, 16, 36] {
                assert_eq!(
                    to_text(x, radix, &context).expect("not stopped"),
                    x.to_str_radix(radix),
                    "{} bits, radix {radix}",
                    x.bits()
                );
            }
            let text = x.to_str_radix(10);
            assert_eq!(
                from_decimal(&text, &context).expect("not stopped").as_ref(),
                Some(x)
            );
        }
    }

    #[test]
    fn what_is_no_number_is_refused_at_every_length() {
        let context = Context::default();
        for length in [1, DIGITS - 1, DIGITS, DIGITS + 1, 5 * DIGITS] {
            let digits = "7".repeat(length);
            for text in [
                format!("{digits}x"),
                format!("x{digits}"),
                format!("--{digits}"),
                format!("{digits}-"),
            ] {
                assert_eq!(from_decimal(&text, &context).expect("not stopped"), None);
            }
            let plus = from_decimal(&format!("+{digits}"), &context).expect("not stopped");
            assert_eq!(plus, RawBigInt::parse_bytes(digits.as_bytes(), 10));
        }
    }
}
