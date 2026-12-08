//! Fixed-capacity stack big-unsigned-integer arithmetic for exact Dragon4 IEEE-754 formatting and
//! for the correctly rounded decimal parser.
//!
//! Zero heap allocations. Every operation that can grow a value is checked against the capacity and
//! reports the overflow instead of panicking or saturating: `shl` returns `false` and
//! `shl_to`/`add`/`mul`/`mul_u32`/`mul_pow5`/`mul_pow10`/`div_rem` report the failure, which the
//! caller turns into INF or 0 for a parse and a formatting failure for a format. Each check is the
//! operation's own overflow: `add`, `mul_u32` and `mul` run limb by limb and fail only on a carry or
//! a partial product that would land beyond the `CAP` limbs. A value that still fits is never
//! refused, and one that needs a limb past `CAP` is never accepted.
//!
//! Capacity. Both algorithms scale by a decimal power, and the worst operand follows from the
//! algorithm, not from taste:
//!
//! - the parser settles anything whose decimal exponent is at or above `10^309` or below `10^-324`
//!   before it scales, so a scaled value satisfies `power + significant` in `(-324, 310)` with
//!   `significant <= EXACT_DIGIT_LIMIT = 770` kept digits. Hence `-1093 <= power < 310`, and the
//!   largest operand is a positive power's `5^309` (`2^718`) times the widest mantissa, 770 digits
//!   (`< 2^2558`), which is `2^3276`. The negative path's divisor `5^1093` is `2^2538` and its
//!   numerator the same mantissa lifted by at most 54 bits, `2^2612`. `BOUNDED_POWER` is a ceiling
//!   on `|power|`, not a worst case;
//! - Dragon4 keeps a 53-bit mantissa scaled by `10^324` at most (`2^1130`) against `2^1074`, and
//!   grows both sides by at most one decimal digit at a time.
//!
//! So the widest value the parsing and formatting algorithms can produce is `2^3276`, and the sum
//! of its limbs with a carry is what `CAP` must hold: 3,456 bits is `2^3456`, 180 bits of headroom
//! above the derived worst case. The divisor of every division stays above the dividend's width, so
//! the quotient of a real parse is never truncated, and a `BigUint` stays at 436 bytes for the
//! kernel's stack budget.
//!
//! The derived bound is `MANTISSA_BITS + POW5_BITS = 3,278` bits, which `CAP` covers with one
//! whole limb to spare; the spare limbs cost 20 bytes and absorb a wider midpoint. The assertions
//! below tie the constant to the derivation so a digit-limit or power change cannot silently
//! outgrow it.

const CAP: usize = 108;

/// Capacity in bits; a value of `bits()` above this does not fit.
const CAP_BITS: u64 = (CAP as u64) * 32;

/// The bits the widest kept mantissa needs: `770 * log2 10 < 2,558`.
const MANTISSA_BITS: u64 = 2_558;
/// The bits the widest positive power the parser scales by needs: `5^309 < 2^720`.
const POW5_BITS: u64 = 720;

const _: () = assert!(CAP_BITS >= MANTISSA_BITS + POW5_BITS + 32);

#[derive(Clone)]
pub(crate) struct BigUint {
    limbs: [u32; CAP],
    len: usize,
}

impl BigUint {
    pub(crate) fn from_u64(v: u64) -> Self {
        let mut limbs = [0u32; CAP];
        let lo = v as u32;
        let hi = (v >> 32) as u32;
        let len = if hi != 0 {
            limbs[0] = lo;
            limbs[1] = hi;
            2
        } else if lo != 0 {
            limbs[0] = lo;
            1
        } else {
            0
        };
        Self { limbs, len }
    }

    pub(crate) fn trim(&mut self) {
        while self.len > 0 && self.limbs[self.len - 1] == 0 {
            self.len -= 1;
        }
    }

    /// Checked left shift: returns `false` and leaves `self` unchanged when the result needs more
    /// than `CAP_BITS` bits. The caller must propagate the failure; the parser maps it to a parse
    /// failure (INF/0) and the formatter to a formatting failure.
    #[must_use]
    pub(crate) fn shl(&mut self, bits: u32) -> bool {
        if self.len == 0 || bits == 0 {
            return true;
        }
        let total = self.bits() as u64 + u64::from(bits);
        if total > CAP_BITS {
            return false;
        }
        let word_shift = (bits / 32) as usize;
        let bit_shift = bits % 32;
        if bit_shift == 0 {
            for i in (0..self.len).rev() {
                self.limbs[i + word_shift] = self.limbs[i];
            }
            self.limbs[..word_shift].fill(0);
            self.len += word_shift;
        } else {
            let new_len = self.len + word_shift;
            let top = self.limbs[self.len - 1] >> (32 - bit_shift);
            for i in (0..self.len).rev() {
                let cur = self.limbs[i];
                let next_lo = if i > 0 { self.limbs[i - 1] >> (32 - bit_shift) } else { 0 };
                self.limbs[i + word_shift] = (cur << bit_shift) | next_lo;
            }
            self.limbs[..word_shift].fill(0);
            if top != 0 {
                self.limbs[new_len] = top;
                self.len = new_len + 1;
            } else {
                self.len = new_len;
            }
        }
        true
    }

    /// The `64` least significant bits, which is the whole value when it fits in a word.
    pub(crate) fn to_u64(&self) -> u64 {
        let mut value = 0u64;
        if let Some(&low) = self.limbs.first() {
            value |= u64::from(low);
        }
        if let Some(&high) = self.limbs.get(1) {
            value |= u64::from(high) << 32;
        }
        value
    }

    /// Position of the highest set bit, plus one; `0` for zero.
    pub(crate) fn bits(&self) -> u32 {
        match self.len {
            0 => 0,
            len => (len as u32 - 1) * 32 + 32 - self.limbs[len - 1].leading_zeros(),
        }
    }

    /// The `count` (`1..=64`) most significant bits (the remaining ones are dropped) in one `u64`.
    pub(crate) fn high(&self, count: u32) -> u64 {
        if self.len == 0 || count == 0 {
            return 0;
        }
        let top = self.bits();
        if count >= top {
            return self.to_u64();
        }
        // `drop_bits` is `floor(top - count)` times eight, so a limb moves at most 63 places, and
        // the limbs below the kept window are skipped instead of shifted.
        let drop_bits = top - count;
        let mut value = 0u64;
        let mut index = (drop_bits / 32) as usize;
        while index < self.len && index as u32 * 32 < top {
            let low = index as u32 * 32;
            let limb = self.limbs[index] as u64;
            value |= if low >= drop_bits {
                limb << (low - drop_bits)
            } else {
                limb >> (drop_bits - low)
            };
            index += 1;
            if index as u32 * 32 >= drop_bits + 64 {
                break;
            }
        }
        if count < 64 {
            value & ((1u64 << count) - 1)
        } else {
            value
        }
    }

    /// This value shifted left by `bits`, in a new value. Returns `None` when the result does not
    /// fit, propagated as a parse or formatting failure.
    #[must_use]
    pub(crate) fn shl_to(&self, bits: u32) -> Option<Self> {
        let mut out = self.clone();
        if out.shl(bits) { Some(out) } else { None }
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.len == 0
    }

    /// Multiplies by `rhs`, returning `false` and leaving `self` unchanged when the product does not
    /// fit the capacity. The operation runs limb by limb and fails only on a carry that would land
    /// beyond the `CAP` limbs, so `2^3454 * 2` succeeds and `2^3455 * 3` is refused: no bit-length
    /// estimate is involved, and a product narrower than `bits() + bits(rhs)` is never refused.
    #[must_use]
    pub(crate) fn mul_u32(&mut self, rhs: u32) -> bool {
        if rhs == 1 || self.len == 0 {
            return true;
        }
        if rhs == 0 {
            self.len = 0;
            return true;
        }
        let mut out = self.clone();
        let mut carry = 0u64;
        let rhs = rhs as u64;
        for i in 0..out.len {
            let prod = (out.limbs[i] as u64) * rhs + carry;
            out.limbs[i] = prod as u32;
            carry = prod >> 32;
        }
        // The one limb the product can add on top decides the overflow: it must have a slot.
        if carry != 0 {
            if out.len == CAP {
                return false;
            }
            out.limbs[out.len] = carry as u32;
            out.len += 1;
        }
        out.trim();
        *self = out;
        true
    }

    /// Multiplies by `10^exp`, stopping at the first power that does not fit.
    #[must_use]
    pub(crate) fn mul_pow10(&mut self, mut exp: u32) -> bool {
        // Multiply by 10^9 chunks while possible, then smaller powers of 10.
        while exp >= 9 {
            if !self.mul_u32(1_000_000_000) {
                return false;
            }
            exp -= 9;
        }
        if exp > 0 {
            let mut p = 1u32;
            for _ in 0..exp {
                p *= 10;
            }
            return self.mul_u32(p);
        }
        true
    }

    pub(crate) fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        if self.len != other.len {
            return self.len.cmp(&other.len);
        }
        for i in (0..self.len).rev() {
            if self.limbs[i] != other.limbs[i] {
                return self.limbs[i].cmp(&other.limbs[i]);
            }
        }
        core::cmp::Ordering::Equal
    }

    /// Checked addition: returns `None` when the sum needs a carry limb beyond the `CAP` limbs. The
    /// operation runs limb by limb and fails on the final carry alone, so `2^3455 + 0` and
    /// `2^3455 + 1` succeed while `2^(CAP_BITS) + 2^(CAP_BITS)` is refused.
    #[must_use]
    pub(crate) fn add(&self, other: &Self) -> Option<Self> {
        let max_len = self.len.max(other.len);
        if max_len == 0 {
            return Some(Self::from_u64(0));
        }
        let mut out = Self { limbs: [0u32; CAP], len: max_len };
        let mut carry = 0u64;
        for i in 0..max_len {
            let a = if i < self.len { self.limbs[i] as u64 } else { 0 };
            let b = if i < other.len { other.limbs[i] as u64 } else { 0 };
            let sum = a + b + carry;
            out.limbs[i] = sum as u32;
            carry = sum >> 32;
        }
        // The one limb the sum can add on top decides the overflow: it must have a slot.
        if carry != 0 {
            if max_len == CAP {
                return None;
            }
            out.limbs[max_len] = carry as u32;
            out.len = max_len + 1;
        }
        out.trim();
        Some(out)
    }

    pub(crate) fn sub_assign(&mut self, other: &Self) {
        let mut borrow = 0i64;
        for i in 0..self.len {
            let a = self.limbs[i] as i64;
            let b = if i < other.len { other.limbs[i] as i64 } else { 0 };
            let mut diff = a - b - borrow;
            if diff < 0 {
                diff += 1i64 << 32;
                borrow = 1;
            } else {
                borrow = 0;
            }
            self.limbs[i] = diff as u32;
        }
        self.trim();
    }

    /// Multiplies by `5^exp`, stopping at the first power that does not fit. `5^exp` needs
    /// `2.33 * exp` bits, so the loop checks each power and reports the first refusal.
    #[must_use]
    pub(crate) fn mul_pow5(&mut self, mut exp: u32) -> bool {
        const POW5_13: u32 = 1_220_703_125;
        while exp >= 13 {
            if !self.mul_u32(POW5_13) {
                return false;
            }
            exp -= 13;
        }
        let mut p = 1u32;
        for _ in 0..exp {
            p *= 5;
        }
        self.mul_u32(p)
    }
    /// Divides by `10` while the remainder is zero, returning the number of divisions.
    pub(crate) fn trim_zeros(&mut self) -> u32 {
        let mut count = 0u32;
        while !self.is_zero() {
            let mut quotient = self.clone();
            if quotient.div_digit_small(10) != 0 {
                break;
            }
            *self = quotient;
            count += 1;
        }
        count
    }

    /// Divides in place by `den` (`1..=u32::MAX`) and returns the remainder.
    fn div_digit_small(&mut self, den: u32) -> u32 {
        let mut rem = 0u64;
        for i in (0..self.len).rev() {
            let cur = (rem << 32) | self.limbs[i] as u64;
            self.limbs[i] = (cur / den as u64) as u32;
            rem = cur % den as u64;
        }
        self.trim();
        rem as u32
    }

    /// Binary long division `(quotient, remainder)`. A zero divisor is a checked `None`. The running
    /// remainder stays below `den`, so it never grows past the dividend: the shift below can only
    /// fail when the dividend itself already fills the capacity, and that failure is reported rather
    /// than wrapping.
    pub(crate) fn div_rem(&self, den: &Self) -> Option<(Self, Self)> {
        if den.is_zero() {
            return None;
        }
        let mut quotient = Self::from_u64(0);
        let mut rem = Self::from_u64(0);
        let one = Self::from_u64(1);
        let mut bit = self.bits();
        while bit > 0 {
            bit -= 1;
            if !rem.shl(1) {
                return None;
            }
            if bit_is_set(self, bit) {
                rem = rem.add(&one)?;
            }
            if rem.cmp(den) != core::cmp::Ordering::Less {
                rem.sub_assign(den);
                let index = (bit / 32) as usize;
                if let Some(limb) = quotient.limbs.get_mut(index) {
                    *limb |= 1u32 << (bit % 32);
                    quotient.len = quotient.len.max(index + 1);
                }
            }
        }
        quotient.trim();
        Some((quotient, rem))
    }

    /// Checked multiplication: returns `None` when a partial product or a carry would land beyond the
    /// `CAP` limbs. The schoolbook loop writes every slice into `out[..CAP]` and fails on the first
    /// carry with no slot, so the predicate is the operation's own overflow test, not a bit-length
    /// estimate: `2^3398 * 3` succeeds and `2^3455 * 3` is refused.
    #[must_use]
    pub(crate) fn mul(&self, other: &Self) -> Option<Self> {
        if self.is_zero() || other.is_zero() {
            return Some(Self::from_u64(0));
        }
        let mut out = Self::from_u64(0);
        for j in 0..other.len {
            let mut carry = 0u64;
            let rhs = other.limbs[j] as u64;
            for i in 0..self.len {
                let target = i + j;
                let current = match out.limbs.get(target) {
                    Some(&limb) => limb as u64,
                    None => return None,
                };
                let prod = (self.limbs[i] as u64) * rhs + current + carry;
                if let Some(slot) = out.limbs.get_mut(target) {
                    *slot = prod as u32;
                    out.len = out.len.max(target + 1);
                } else {
                    return None;
                }
                carry = prod >> 32;
            }
            let target = self.len + j;
            if carry != 0 {
                match out.limbs.get_mut(target) {
                    Some(slot) => {
                        *slot = carry as u32;
                        out.len = out.len.max(target + 1);
                    }
                    None => return None,
                }
            }
        }
        out.trim();
        Some(out)
    }

    /// Divides `self` by `den` when `self < 10 * den`, returning the quotient digit `0..=9`
    /// and leaving the remainder in `self`. Returns `0` when `den << shift` does not fit, which the
    /// capacity bound excludes for the Dragon4 operands.
    pub(crate) fn div_digit(&mut self, den: &Self) -> u8 {
        let mut q = 0u8;
        for shift in [3u32, 2, 1, 0] {
            let bit = 1u8 << shift;
            if q + bit > 9 {
                continue;
            }
            let Some(shifted) = den.shl_to(shift) else {
                continue;
            };
            if self.cmp(&shifted) != core::cmp::Ordering::Less {
                self.sub_assign(&shifted);
                q += bit;
            }
        }
        q
    }
}

fn bit_is_set(value: &BigUint, bit: u32) -> bool {
    let index = (bit / 32) as usize;
    match value.limbs.get(index) {
        Some(&limb) => limb & (1u32 << (bit.wrapping_sub(index as u32 * 32) % 32)) != 0,
        None => false,
    }
}

#[cfg(test)]
mod parser_support_tests {
    use super::*;

    #[test]
    fn pow5_shifts_and_windows() {
        let mut big = BigUint::from_u64(1);
        assert!(big.mul_pow5(10));
        assert_eq!(big.to_u64(), 9_765_625);
        assert_eq!(big.bits(), 24);
        let shifted = big.shl_to(10).unwrap();
        assert_eq!(shifted.to_u64(), 9_765_625 << 10);
        assert_eq!(shifted.high(24), 9_765_625);
        let mut wide = BigUint::from_u64(1);
        assert!(wide.shl(100));
        wide = wide.add(&BigUint::from_u64(7)).unwrap();
        assert_eq!(wide.bits(), 101);
        assert_eq!(wide.high(53), 1u64 << 52);
        assert_eq!(wide.high(62), 1u64 << 61);
    }

    #[test]
    fn multiplication_matches_u128() {
        let a = BigUint::from_u64(0x1234_5678_9abc);
        let b = BigUint::from_u64(0xdef0_1234);
        let product = a.mul(&b).unwrap();
        let expected = 0x1234_5678_9abcu128 * 0xdef0_1234u128;
        let low = (expected & 0xffff_ffff_ffff_ffff) as u64;
        assert_eq!(product.to_u64(), low);
        assert_eq!(product.bits(), 128 - expected.leading_zeros());
        assert_eq!(product.high(32), 0xfda7_5590);
    }

    #[test]
    fn division_matches_u128() {
        let a = BigUint::from_u64(1_000_000_007_123_456_789);
        let b = BigUint::from_u64(9_876_543_211);
        let (q, r) = a.div_rem(&b).unwrap();
        assert_eq!(q.to_u64(), 1_000_000_007_123_456_789 / 9_876_543_211);
        assert_eq!(r.to_u64(), 1_000_000_007_123_456_789 % 9_876_543_211);
    }

    /// Capacity is the limb array: the last addressable bit fits, adding zero or one to it still
    /// fits, and only a sum that needs a limb past `CAP` is refused.
    #[test]
    fn capacity_checks_follow_the_limbs() {
        let last = CAP_BITS as u32 - 1;
        let mut power = BigUint::from_u64(1);
        assert!(power.shl(last), "the last addressable bit fits");
        assert_eq!(power.bits(), CAP_BITS as u32);
        assert_eq!(power.add(&BigUint::from_u64(0)).map(|v| v.bits()), Some(CAP_BITS as u32));
        let plus_one = power.add(&BigUint::from_u64(1)).expect("2^3455 + 1 fits");
        // The sum is two bits wide at the top: bit 3,455 and bit 0, both inside `CAP`.
        assert_eq!(plus_one.bits(), CAP_BITS as u32);
        assert_eq!(plus_one.to_u64(), 1, "the low limb took the carry");
        assert!(power.add(&power).is_none(), "2^3456 needs a limb past CAP");
        assert!(!power.shl(1), "one bit past the capacity does not fit");
        assert!(BigUint::from_u64(1).shl_to(last + 1).is_none());
        assert!(BigUint::from_u64(1).shl_to(last).is_some());
        // One bit below the last leaves room for exactly one carry.
        let mut room = BigUint::from_u64(1);
        assert!(room.shl(last - 1));
        assert!(room.add(&room).is_some(), "2^3454 + 2^3454 = 2^3455 fits");
    }

    /// `div_rem` at capacity: divisor equal to the dividend, so the remainder never exceeds it.
    #[test]
    fn div_rem_at_capacity_does_not_overflow() {
        let mut x = BigUint::from_u64(3);
        assert!(x.shl(CAP_BITS as u32 - 2));
        let (q, r) = x.div_rem(&x).expect("x / x must not overflow");
        assert_eq!(q.to_u64(), 1);
        assert!(r.is_zero());
    }

    /// A tiny divisor leaves a remainder as wide as the dividend, which the limb-based long division
    /// handles without any scratch overflow: the quotient is exact and the remainder is the dividend
    /// modulo the divisor.
    #[test]
    fn div_rem_with_a_tiny_divisor_is_exact() {
        let mut x = BigUint::from_u64(1);
        assert!(x.shl(CAP_BITS as u32 - 2));
        let three = BigUint::from_u64(3);
        let (q, r) = x.div_rem(&three).expect("a one-limb divisor never overflows");
        assert!(r.cmp(&three) == core::cmp::Ordering::Less);
        // `x = 2^(CAP_BITS - 2)`, so `x = 3q + r` must hold: check it by multiplying back.
        let back = q.mul(&three).expect("the product fits").add(&r).expect("the sum fits");
        assert_eq!(back.cmp(&x), core::cmp::Ordering::Equal);
    }

    /// A zero divisor is a checked failure, never a panic.
    #[test]
    fn div_rem_by_zero_is_checked() {
        assert!(BigUint::from_u64(7).div_rem(&BigUint::from_u64(0)).is_none());
    }

    /// `5^1434` needs 3,330 bits: the failure must be reported, not a truncated product returned.
    #[test]
    fn mul_pow5_reports_overflow() {
        // `5^1093` is the widest divisor a real parse produces, and it must fit.
        let mut fits = BigUint::from_u64(1);
        assert!(fits.mul_pow5(1093), "5^1093 fits");
        assert_eq!(fits.bits(), 2538);
        // `5^1490` needs 3,460 bits, past the capacity: the failure is reported, not truncated.
        let mut fifth = BigUint::from_u64(1);
        assert!(!fifth.mul_pow5(1490), "5^1490 needs 3,460 bits");
    }

    /// `mul_u32` fails on the carry alone: `2^3454 * 2` is `2^3455` and fits, while `2^3455 * 2`
    /// would need bit 3,456 and is refused. A refusal leaves the value untouched.
    #[test]
    fn mul_u32_fails_only_on_the_carry() {
        let mut fits = BigUint::from_u64(1);
        assert!(fits.shl(3454));
        assert!(fits.mul_u32(2), "2^3454 * 2 = 2^3455 fits");
        assert_eq!(fits.bits(), CAP_BITS as u32);
        let mut over = BigUint::from_u64(1);
        assert!(over.shl(3455));
        assert!(!over.mul_u32(2), "2^3455 * 2 needs bit 3,456");
        assert_eq!(over.bits(), CAP_BITS as u32, "a refused multiply leaves the value unchanged");
        assert!(over.mul_u32(1), "multiplying by one always fits");
        assert!(over.mul_u32(0));
        assert!(over.is_zero());
        // `2^3422 * 32` keeps every bit, and `2^3452 * 32` is refused by the same carry test.
        let mut wide = BigUint::from_u64(1);
        assert!(wide.shl(3422));
        assert!(wide.mul_u32(32), "2^3422 * 32 = 2^3427 fits");
        assert_eq!(wide.bits(), 3428);
        assert_eq!(wide.high(64), 1u64 << 63, "the power of two sits at the top of the window");
        let mut far = BigUint::from_u64(1);
        assert!(far.shl(3452));
        assert!(!far.mul_u32(32), "2^3452 * 32 = 2^3457 does not fit");
    }

    /// `mul` fails on the schoolbook carry alone: a product that fits is returned even when the
    /// operands' widths sum past the capacity.
    #[test]
    fn mul_fails_only_on_the_carry() {
        let mut high = BigUint::from_u64(1);
        assert!(high.shl(3398));
        let low = BigUint::from_u64(3);
        let product = high.mul(&low).expect("2^3398 * 3 fits");
        assert_eq!(product.bits(), 3400);
        assert_eq!(product.high(3), 0b110, "2^3398 * 3 = 0b11 << 3398");
        let mut over = BigUint::from_u64(1);
        assert!(over.shl(3455));
        assert!(over.mul(&low).is_none(), "2^3455 * 3 does not fit");
        assert!(over.mul(&BigUint::from_u64(1)).is_some(), "multiplying by one fits");
        assert_eq!(over.bits(), CAP_BITS as u32);
    }
}
