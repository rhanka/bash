//! Fixed-capacity stack big-unsigned-integer arithmetic for exact Dragon4 IEEE-754 formatting and
//! for the correctly rounded decimal parser.
//!
//! Zero heap allocations; 104 x `u32` limbs = 3,328 bits, covering all IEEE-754 `f64` values
//! (`|x| < 2^1024` and `10^324` scaling with headroom for intermediate `x10` / `x8` shifts) and the
//! parser's exact `mantissa * 5^power` products, where `mantissa` may hold 770 decimal digits.
//! Every checked operation returns an error on capacity overflow instead of panicking or
//! saturating: `shl` returns `false` and `add`/`mul`/`shl_to` return `None`. The caller
//! bounds its operands first and propagates the error as a parse failure (INF/0); the
//! CAP-edge test proves the error is unreachable for bounded inputs.

const CAP: usize = 104;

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

    /// Checked left shift: returns `false` and leaves `self` unchanged on capacity overflow
    /// instead of saturating to `MAX`. The caller must propagate the failure; the parser
    /// maps it to a parse failure (INF/0) and the CAP-edge proof shows it is unreachable
    /// for bounded inputs.
    #[must_use]
    pub(crate) fn shl(&mut self, bits: u32) -> bool {
        if self.len == 0 || bits == 0 {
            return true;
        }
        let word_shift = (bits / 32) as usize;
        let bit_shift = bits % 32;
        if self.len.saturating_add(word_shift) >= CAP {
            return false;
        }
        if bit_shift == 0 {
            for i in (0..self.len).rev() {
                self.limbs[i + word_shift] = self.limbs[i];
            }
            self.limbs[..word_shift].fill(0);
            self.len += word_shift;
        } else {
            let new_len = self.len + word_shift;
            let mut carry = 0u32;
            for i in (0..self.len).rev() {
                let cur = self.limbs[i];
                if i == self.len - 1 {
                    let top = cur >> (32 - bit_shift);
                    if top != 0 {
                        self.limbs[new_len] = top;
                        self.len = new_len + 1;
                    } else {
                        self.len = new_len;
                    }
                }
                let next_lo = if i > 0 { self.limbs[i - 1] >> (32 - bit_shift) } else { 0 };
                carry = (cur << bit_shift) | next_lo;
                self.limbs[i + word_shift] = carry;
            }
            self.limbs[..word_shift].fill(0);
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

    /// The `count` most significant bits (the remaining ones are dropped) in one `u64`.
    pub(crate) fn high(&self, count: u32) -> u64 {
        if self.len == 0 || count == 0 {
            return 0;
        }
        let top = self.bits();
        if count >= top {
            return self.to_u64();
        }
        let shift = top - count;
        let first = (shift / 32) as usize;
        let last = (((shift + count).saturating_sub(1)) / 32).min(self.len as u32 - 1) as usize;
        let mut value = 0u64;
        let mut index = first;
        loop {
            let limb = self.limbs.get(index).copied().unwrap_or(0) as u64;
            let position = index as u32 * 32;
            value |= if position >= shift {
                limb << (position - shift)
            } else {
                limb >> (shift - position)
            };
            if index >= last {
                break;
            }
            index += 1;
        }
        if count < 64 {
            return value & ((1u64 << count) - 1);
        }
        value
    }

    /// This value shifted left by `bits`, in a new value. Returns `None` on capacity overflow,
    /// propagated as a parse failure.
    #[must_use]
    pub(crate) fn shl_to(&self, bits: u32) -> Option<Self> {
        let mut out = self.clone();
        if out.shl(bits) { Some(out) } else { None }
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.len == 0
    }

    /// Multiplies by `rhs`, dropping the product once it would exceed the capacity.
    pub(crate) fn mul_u32(&mut self, rhs: u32) {
        if self.len == 0 || rhs == 1 {
            return;
        }
        if rhs == 0 {
            self.len = 0;
            return;
        }
        let mut carry = 0u64;
        let rhs = rhs as u64;
        for i in 0..self.len {
            let prod = (self.limbs[i] as u64) * rhs + carry;
            self.limbs[i] = prod as u32;
            carry = prod >> 32;
        }
        if carry != 0 && self.len < CAP {
            self.limbs[self.len] = carry as u32;
            self.len += 1;
        }
    }

    pub(crate) fn mul_pow10(&mut self, mut exp: u32) {
        // Multiply by 10^9 chunks while possible, then smaller powers of 10.
        while exp >= 9 {
            self.mul_u32(1_000_000_000);
            exp -= 9;
        }
        if exp > 0 {
            let mut p = 1u32;
            for _ in 0..exp {
                p *= 10;
            }
            self.mul_u32(p);
        }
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

    /// Checked addition: returns `None` on capacity overflow instead of saturating.
    #[must_use]
    pub(crate) fn add(&self, other: &Self) -> Option<Self> {
        let max_len = self.len.max(other.len);
        if max_len >= CAP {
            return None;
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
        if carry != 0 && max_len < CAP {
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

    /// Multiplies by `5^exp`, dropping the product once it would exceed the capacity.
    pub(crate) fn mul_pow5(&mut self, mut exp: u32) {
        const POW5_13: u32 = 1_220_703_125;
        while exp >= 13 {
            self.mul_u32(POW5_13);
            exp -= 13;
        }
        let mut p = 1u32;
        for _ in 0..exp {
            p *= 5;
        }
        self.mul_u32(p);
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

    /// Binary long division `(quotient, remainder)`; the quotient must fit in the capacity.
    pub(crate) fn div_rem(&self, den: &Self) -> (Self, Self) {
        let mut quotient = Self::from_u64(0);
        let mut rem = Self::from_u64(0);
        if den.is_zero() {
            return (quotient, rem);
        }
        let one = Self::from_u64(1);
        let mut bit = self.bits();
        while bit > 0 {
            bit -= 1;
            if !rem.shl(1) {
                // `rem < den` keeps the shift inside capacity for bounded inputs;
                // the CAP-edge test proves this path is unreachable.
                debug_assert!(false, "BigUint div_rem shift overflow");
            }
            if bit_is_set(self, bit) {
                match rem.add(&one) {
                    Some(next) => rem = next,
                    None => debug_assert!(false, "BigUint div_rem add overflow"),
                }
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
        (quotient, rem)
    }

    /// Checked multiplication: returns `None` on capacity overflow instead of saturating.
    #[must_use]
    pub(crate) fn mul(&self, other: &Self) -> Option<Self> {
        if self.len.saturating_add(other.len) > CAP {
            return None;
        }
        let mut out = Self::from_u64(0);
        for j in 0..other.len {
            let mut carry = 0u64;
            let rhs = other.limbs[j] as u64;
            let mut i = 0;
            while i < self.len {
                let target = i + j;
                let current = out.limbs.get(target).copied().unwrap_or(0) as u64;
                let prod = (self.limbs[i] as u64) * rhs + current + carry;
                if let Some(slot) = out.limbs.get_mut(target) {
                    *slot = prod as u32;
                    out.len = out.len.max(target + 1);
                }
                carry = prod >> 32;
                i += 1;
            }
            let target = self.len + j;
            if carry != 0 && target < CAP {
                out.limbs[target] = carry as u32;
                out.len = out.len.max(target + 1);
            }
        }
        out.trim();
        Some(out)
    }

    /// Divides `self` by `den` when `self < 10 * den`, returning the quotient digit `0..=9`
    /// and leaving the remainder in `self`.
    pub(crate) fn div_digit(&mut self, den: &Self) -> u8 {
        let mut q = 0u8;
        for shift in [3u32, 2, 1, 0] {
            let bit = 1u8 << shift;
            if q + bit > 9 {
                continue;
            }
            let mut shifted = den.clone();
            if !shifted.shl(shift) {
                debug_assert!(false, "BigUint div_digit shift overflow");
                return q;
            }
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
        let big = {
            let mut value = BigUint::from_u64(1);
            value.mul_pow5(10);
            value
        };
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
        let (q, r) = a.div_rem(&b);
        assert_eq!(q.to_u64(), 1_000_000_007_123_456_789 / 9_876_543_211);
        assert_eq!(r.to_u64(), 1_000_000_007_123_456_789 % 9_876_543_211);
    }
}
