//! `BigInt.asIntN` and `BigInt.asUintN` (topic `bigint-widths`).
//!
//! They look at the bits of the number and never make `2 ** bits`, which takes 125 MB for the
//! widest that is allowed. After Boa's commit b3347cf92 by Anitya.

use super::{JsBigInt, RawBigInt};
use crate::{JsNativeError, JsResult};
use num_bigint::{BigUint, Sign};

impl JsBigInt {
    /// The number modulo `2 ** bits`, from `-(2 ** (bits - 1))` to `2 ** (bits - 1) - 1`.
    pub(crate) fn as_int_n(&self, bits: u64) -> Self {
        if bits == 0 {
            return Self::zero();
        }
        let magnitude = self.inner.magnitude();
        // Less than half of the range: the number is its own result.
        if magnitude.bits() < bits {
            return self.clone();
        }

        // `size` is the number without its sign, modulo `2 ** bits`; so there are no more digits
        // here than the number has.
        let size = low_bits(magnitude, bits);
        let half = size.bits() == bits;
        let negative = self.inner.sign() == Sign::Minus;
        // Exactly half stands at the negative end of the range, whichever sign it had.
        let only_half = half && size.trailing_zeros() == Some(bits - 1);
        if !half || only_half {
            let sign = if negative || only_half {
                Sign::Minus
            } else {
                Sign::Plus
            };
            return Self::new(RawBigInt::from_biguint(sign, size));
        }
        let sign = if negative { Sign::Plus } else { Sign::Minus };
        Self::new(RawBigInt::from_biguint(sign, rest_to_power(&size, bits)))
    }

    /// The number modulo `2 ** bits`, from 0 to `2 ** bits - 1`.
    pub(crate) fn as_uint_n(&self, bits: u64) -> JsResult<Self> {
        let magnitude = self.inner.magnitude();
        let negative = self.inner.sign() == Sign::Minus;
        if !negative && magnitude.bits() <= bits {
            return Ok(self.clone());
        }

        let size = low_bits(magnitude, bits);
        if !negative || size == BigUint::ZERO {
            return Ok(Self::new(RawBigInt::from(size)));
        }
        // The result of a small negative number has `bits` bits.
        if bits > Self::MAX_BITS {
            return Err(JsNativeError::range()
                .with_message("Maximum BigInt size exceeded")
                .into());
        }
        Ok(Self::new(RawBigInt::from(rest_to_power(&size, bits))))
    }
}

/// `number` modulo `2 ** bits`.
fn low_bits(number: &BigUint, bits: u64) -> BigUint {
    if number.bits() <= bits {
        return number.clone();
    }
    // `bits` is less than the number of bits of a number in memory.
    let whole = (bits / 32) as usize;
    let mut digits: Vec<u32> = number.iter_u32_digits().take(whole + 1).collect();
    digits[whole] &= (1 << (bits % 32)) - 1;
    BigUint::new(digits)
}

/// `2 ** bits - number`, for a number from 1 to `2 ** bits - 1`.
fn rest_to_power(number: &BigUint, bits: u64) -> BigUint {
    let whole = (bits / 32) as usize;
    let mut digits = Vec::with_capacity(whole + 1);
    let mut carry = true;
    // The digits turned round, plus one.
    digits.extend(
        number
            .iter_u32_digits()
            .chain(std::iter::repeat(0))
            .take(whole + 1)
            .map(|digit| {
                let (digit, over) = (!digit).overflowing_add(u32::from(carry));
                carry = over;
                digit
            }),
    );
    digits[whole] &= (1 << (bits % 32)) - 1;
    BigUint::new(digits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_integer::Integer;

    /// The definition of the standard, with `2 ** bits` made.
    fn by_definition(number: &RawBigInt, bits: u64) -> (RawBigInt, RawBigInt) {
        let power = RawBigInt::from(1) << bits;
        let unsigned = number.mod_floor(&power);
        let signed = if bits > 0 && unsigned >= (RawBigInt::from(1) << (bits - 1)) {
            &unsigned - &power
        } else {
            unsigned.clone()
        };
        (signed, unsigned)
    }

    #[test]
    fn the_results_are_those_of_the_definition() {
        let one = RawBigInt::from(1);
        let mut numbers = vec![
            RawBigInt::from(0),
            RawBigInt::from(0x1234_5678_9abc_def0_u64),
        ];
        for power in [1_u32, 2, 3, 31, 32, 33, 63, 64, 65, 95, 96, 97, 128, 200] {
            for number in [
                (&one << power) - &one,
                &one << power,
                (&one << power) + &one,
                (&one << power) + (&one << (power / 2)),
                (&one << (power + 40)) - (&one << power),
            ] {
                numbers.push(number);
            }
        }
        for number in numbers {
            for number in [number.clone(), -number] {
                for bits in 0..260 {
                    let (signed, unsigned) = by_definition(&number, bits);
                    let value = JsBigInt::new(number.clone());
                    assert_eq!(value.as_int_n(bits).as_inner(), &signed, "{number} {bits}");
                    assert_eq!(
                        value.as_uint_n(bits).unwrap().as_inner(),
                        &unsigned,
                        "{number} {bits}"
                    );
                }
            }
        }
    }
}
