//! Fixed-capacity stack big-unsigned-integer arithmetic for exact Dragon4 IEEE-754 formatting and
//! for the correctly rounded decimal parser.
//!
//! Zero heap allocations; 104 x `u32` limbs = 3,328 bits, covering all IEEE-754 `f64` values
//! (`|x| < 2^1024` and `10^324` scaling with headroom for intermediate `x10` / `x8` shifts) and the
//! parser's exact `mantissa * 5^power` products, where `mantissa` may hold 770 decimal digits.
//! Every operation saturates on capacity instead of panicking: the caller always bounds its
//! operands first, so saturation never happens on a supported path.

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

    pub(crate) fn shl(&mut self, bits: u32) {
        if self.len == 0 || bits == 0 {
            return;
        }
        let word_shift = (bits / 32) as usize;
        let bit_shift = bits % 32;
        if self.len.saturating_add(word_shift) >= CAP {
            self.len = CAP;
            self.limbs.fill(u32::MAX);
            return;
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

    /// This value shifted left by `bits`, in a new value.
    pub(crate) fn shl_to(&self, bits: u32) -> Self {
        let mut out = self.clone();
        out.shl(bits);
        out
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

    pub(crate) fn add(&self, other: &Self) -> Self {
        let max_len = self.len.max(other.len);
        let mut out = Self { limbs: [0u32; CAP], len: max_len };
        if max_len >= CAP {
            out.len = CAP;
            out.limbs.fill(u32::MAX);
            return out;
        }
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
        out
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
            shifted.shl(shift);
            if self.cmp(&shifted) != core::cmp::Ordering::Less {
                self.sub_assign(&shifted);
                q += bit;
            }
        }
        q
    }
}
