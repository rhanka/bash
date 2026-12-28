//! ECMA-262 number formatting (`fmt_f64_js`, `toFixed`, `toExponential`, `toPrecision`)
//! and consumer-specific number parsers (`parse_arith_literal`, `parse_printf_int`,
//! `parse_f64_prefix`, `parse_f64_strict`).

mod bigint;
mod math;

pub(crate) use math::{acos_f64, asin_f64, atan2_f64, atan_f64, cbrt_f64, cos_f64, cosh_f64, exp2_f64, exp_f64, expm1_f64, f64_ceil, f64_round, fdim_f64, fmax_f64, fmin_f64, hypot_f64, ldexp_f64, ln_f64, log10_f64, log2_f64, logb_f64, log1p_f64, pow_f64, remainder_f64, sign_f64, sin_f64, sinh_f64, sqrt_f64, tan_f64, tanh_f64};

use crate::mem::{Budget, KString, MemError};
use bigint::BigUint;

/// `Number.MAX_SAFE_INTEGER` (`2^53 - 1`), the literal ceiling in `just-bash@3.6.0` arithmetic (EVOL D1).
pub const MAX_SAFE_INT: u64 = 9_007_199_254_740_991;
pub const MAX_SAFE_INT_F64: f64 = 9_007_199_254_740_991.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArithNumError {
    /// Base outside `2..=64`, digit `>= base` (`08`, `2#102`, `16#g`), or malformed `#` literal.
    ValueTooGreatForBase,
    /// Empty or non-numeric token.
    InvalidNumber,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrintfInt {
    pub value: f64,
    /// `true` when `printf` must emit `printf: <raw>: invalid number\n` and exit `1` while still formatting `value`.
    pub invalid: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FloatFmtError {
    /// Precision outside ECMA-262 bounds (`> 100` for `fmt_f64_fixed`/`fmt_f64_exp`, or `0` / `> 100` for `fmt_f64_prec`).
    PrecisionRange,
    /// The exact decimal expansion outgrew the fixed capacity: a result the formatter cannot compute
    /// rather than one it computes wrongly.
    Capacity,
    Mem(MemError),
}

impl From<MemError> for FloatFmtError {
    fn from(e: MemError) -> Self {
        Self::Mem(e)
    }
}

impl FloatFmtError {
    /// The formatting failure as a memory failure, for callers whose error type carries only one.
    /// A capacity failure has no memory limit behind it; it reports the refused size instead.
    pub(crate) fn into_mem_error(self) -> MemError {
        match self {
            Self::Mem(e) => e,
            Self::Capacity | Self::PrecisionRange => MemError::Overflow,
        }
    }
}

struct StackBuf {
    bytes: [u8; 64],
    len: usize,
}

impl StackBuf {
    const fn new() -> Self {
        Self { bytes: [0; 64], len: 0 }
    }
    fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
    fn push_bytes(&mut self, b: &[u8]) {
        let end = self.len.saturating_add(b.len());
        if end > self.bytes.len() {
            return;
        }
        if let Some(slot) = self.bytes.get_mut(self.len..end) {
            slot.copy_from_slice(b);
            self.len = end;
        }
    }
    fn push_byte(&mut self, b: u8) {
        self.push_bytes(&[b]);
    }
    fn push_u64(&mut self, mut v: u64) {
        let mut tmp = [0u8; 20];
        let mut i = tmp.len();
        loop {
            i = i.saturating_sub(1);
            if let Some(slot) = tmp.get_mut(i) {
                *slot = b'0' + (v % 10) as u8;
            }
            v /= 10;
            if v == 0 {
                break;
            }
        }
        if let Some(digits) = tmp.get(i..) {
            self.push_bytes(digits);
        }
    }
}

fn push_ascii_bytes(out: &mut KString, bytes: &[u8]) -> Result<(), MemError> {
    match core::str::from_utf8(bytes) {
        Ok(s) => out.try_push_str(s),
        Err(_) => Ok(()),
    }
}

fn push_zeros(out: &mut KString, count: usize) -> Result<(), MemError> {
    const ZEROS: &str = "00000000000000000000000000000000";
    let mut rem = count;
    while rem > 0 {
        let take = rem.min(ZEROS.len());
        out.try_push_str(&ZEROS[..take])?;
        rem -= take;
    }
    Ok(())
}

fn push_exponent(out: &mut KString, exp: i32, upper: bool, two_digit_exp: bool) -> Result<(), MemError> {
    out.try_push(if upper { 'E' } else { 'e' })?;
    out.try_push(if exp >= 0 { '+' } else { '-' })?;
    let abs_exp = exp.unsigned_abs();
    let mut buf = StackBuf::new();
    if two_digit_exp && abs_exp < 10 {
        buf.push_byte(b'0');
        buf.push_u64(u64::from(abs_exp));
    } else {
        buf.push_u64(u64::from(abs_exp));
    }
    push_ascii_bytes(out, buf.as_slice())
}

fn append_non_finite(val: f64, upper: bool, out: &mut KString) -> Result<bool, MemError> {
    if val.is_nan() {
        out.try_push_str(if upper { "NAN" } else { "NaN" })?;
        return Ok(true);
    }
    if val.is_infinite() {
        if val.is_sign_negative() {
            out.try_push('-')?;
        }
        out.try_push_str(if upper { "INFINITY" } else { "Infinity" })?;
        return Ok(true);
    }
    Ok(false)
}

/// Appends the exact ECMA-262 `Number::toString(val, 10)` representation to `out`.
pub fn fmt_f64_js(val: f64, out: &mut KString) -> Result<(), FloatFmtError> {
    if val.is_nan() {
        out.try_push_str("NaN")?;
        return Ok(());
    }
    if val == 0.0 {
        out.try_push('0')?;
        return Ok(());
    }
    if val == f64::INFINITY {
        out.try_push_str("Infinity")?;
        return Ok(());
    }
    if val == f64::NEG_INFINITY {
        out.try_push_str("-Infinity")?;
        return Ok(());
    }

    let abs = if val < 0.0 {
        out.try_push('-')?;
        -val
    } else {
        val
    };

    // Safe integers have the same shortest representation as their decimal digits.
    if abs <= MAX_SAFE_INT_F64 && abs == (abs as u64) as f64 {
        return Ok(push_u64_radix(abs as u64, 10, false, out)?);
    }

    // Exact stack-BigUint Dragon4 (Burger-Dybvig) shortest round-trip with ECMA-262 even-tie breaking.
    let bits = abs.to_bits();
    let exp_bits = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    let (m, e) = if exp_bits == 0 {
        (frac, -1074)
    } else {
        ((1u64 << 52) | frac, exp_bits - 1075)
    };
    let even = (m & 1) == 0;
    let lower_boundary = exp_bits > 1 && frac == 0;

    let mut r = BigUint::from_u64(m);
    let mut s = BigUint::from_u64(1);
    let mut m_plus = BigUint::from_u64(1);
    let mut m_minus = BigUint::from_u64(1);

    // Every shift and multiplication below is checked: a value that does not fit is an error rather
    // than a silently truncated digit string. The capacity holds the whole binary64 range, so none
    // of these can fail for a value the formatter accepts.
    let scale = |value: &mut BigUint, bits: u32| -> Result<(), FloatFmtError> {
        if value.shl(bits) { Ok(()) } else { Err(FloatFmtError::Capacity) }
    };
    if e >= 0 {
        let e = e as u32;
        if lower_boundary {
            scale(&mut r, e + 2)?;
            scale(&mut s, 2)?;
            scale(&mut m_plus, e + 1)?;
            scale(&mut m_minus, e)?;
        } else {
            scale(&mut r, e + 1)?;
            scale(&mut s, 1)?;
            scale(&mut m_plus, e)?;
            scale(&mut m_minus, e)?;
        }
    } else if lower_boundary {
        scale(&mut r, 2)?;
        scale(&mut s, (-e) as u32 + 2)?;
        scale(&mut m_plus, 1)?;
    } else {
        scale(&mut r, 1)?;
        scale(&mut s, (-e) as u32 + 1)?;
    }

    // Estimate n such that x ~ 0.d1... * 10^n, i.e., x in [10^(n-1), 10^n).
    let bit_pos = e + (63 - m.leading_zeros() as i32);
    let mut n = (((bit_pos as i64 * 78_913) >> 18) as i32) + 1;
    let scale10 = |value: &mut BigUint, power: u32| -> Result<(), FloatFmtError> {
        if value.mul_pow10(power) { Ok(()) } else { Err(FloatFmtError::Capacity) }
    };
    if n >= 0 {
        scale10(&mut s, n as u32)?;
    } else {
        let p = (-n) as u32;
        scale10(&mut r, p)?;
        scale10(&mut m_plus, p)?;
        scale10(&mut m_minus, p)?;
    }

    // Scale so r + m_plus < s (or <= s depending on parity): guarantees 1 <= d1 <= 9 and no carry past d1.
    loop {
        let r_plus = match r.add(&m_plus) {
            Some(value) => value,
            None => return Err(FloatFmtError::Capacity),
        };
        let too_big = if even {
            r_plus.cmp(&s) != core::cmp::Ordering::Less
        } else {
            r_plus.cmp(&s) == core::cmp::Ordering::Greater
        };
        if too_big {
            if !s.mul_u32(10) {
                return Err(FloatFmtError::Capacity);
            }
            n += 1;
            continue;
        }
        let mut r10_plus = r_plus;
        if !r10_plus.mul_u32(10) {
            return Err(FloatFmtError::Capacity);
        }
        let too_small = if even {
            r10_plus.cmp(&s) == core::cmp::Ordering::Less
        } else {
            r10_plus.cmp(&s) != core::cmp::Ordering::Greater
        };
        if too_small {
            if !r.mul_u32(10) || !m_plus.mul_u32(10) || !m_minus.mul_u32(10) {
                return Err(FloatFmtError::Capacity);
            }
            n -= 1;
            continue;
        }
        break;
    }

    let mut digits = [0u8; 24];
    let mut k = 0usize;
    loop {
        if !r.mul_u32(10) || !m_plus.mul_u32(10) || !m_minus.mul_u32(10) {
            return Err(FloatFmtError::Capacity);
        }
        let q = r.div_digit(&s);

        let low_ok = if even {
            r.cmp(&m_minus) != core::cmp::Ordering::Greater
        } else {
            r.cmp(&m_minus) == core::cmp::Ordering::Less
        };
        let r_plus = match r.add(&m_plus) {
            Some(value) => value,
            None => return Err(FloatFmtError::Capacity),
        };
        let high_ok = if even {
            r_plus.cmp(&s) != core::cmp::Ordering::Less
        } else {
            r_plus.cmp(&s) == core::cmp::Ordering::Greater
        };

        let digit = match (low_ok, high_ok) {
            (false, false) => {
                digits[k] = b'0' + q;
                k += 1;
                continue;
            }
            (true, false) => q,
            (false, true) => q + 1,
            (true, true) => {
                let mut r2 = r;
                if !r2.shl(1) { debug_assert!(false, "BigUint fmt shl overflow"); }
                match r2.cmp(&s) {
                    core::cmp::Ordering::Less => q,
                    core::cmp::Ordering::Greater => q + 1,
                    core::cmp::Ordering::Equal => {
                        if q % 2 == 0 { q } else { q + 1 }
                    }
                }
            }
        };
        digits[k] = b'0' + digit;
        k += 1;
        break;
    }
    let d = &digits[..k];

    if (k as i32) <= n && n <= 21 {
        push_ascii_bytes(out, d)?;
        push_zeros(out, (n as usize) - k)?;
    } else if 0 < n && n <= 21 {
        let n_u = n as usize;
        push_ascii_bytes(out, &d[..n_u])?;
        out.try_push('.')?;
        push_ascii_bytes(out, &d[n_u..])?;
    } else if -5 <= n && n <= 0 {
        out.try_push_str("0.")?;
        push_zeros(out, (-n) as usize)?;
        push_ascii_bytes(out, d)?;
    } else {
        push_ascii_bytes(out, &d[..1])?;
        if k > 1 {
            out.try_push('.')?;
            push_ascii_bytes(out, &d[1..])?;
        }
        push_exponent(out, n - 1, false, false)?;
    }
    Ok(())
}

/// Convenience wrapper returning an owned `KString` in `b`.
pub fn f64_to_js_string(val: f64, b: &Budget) -> Result<KString, FloatFmtError> {
    let mut out = KString::new_in(b);
    fmt_f64_js(val, &mut out)?;
    Ok(out)
}

/// `f64_to_js_string` for the callers whose error type carries only [`MemError`]. A capacity failure
/// has no text to emit, so it is reported as the refused size rather than written out as an empty
/// string: a caller that cannot hold the number must not end up storing nothing.
pub(crate) fn f64_to_js_text(val: f64, b: &Budget) -> Result<KString, MemError> {
    match f64_to_js_string(val, b) {
        Ok(text) => Ok(text),
        Err(FloatFmtError::Mem(e)) => Err(e),
        Err(e @ (FloatFmtError::Capacity | FloatFmtError::PrecisionRange)) => Err(e.into_mem_error()),
    }
}

/// Decomposes positive finite `val` into `(m, e)` such that `val = m * 2^e` with `m > 0`.
fn decode_pos_f64(val: f64) -> (u64, i32) {
    let bits = val.to_bits();
    let exp_bits = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    if exp_bits == 0 {
        (frac, -1074)
    } else {
        ((1u64 << 52) | frac, exp_bits - 1075)
    }
}

/// Aligns positive finite `val = m * 2^e` to `(num, den, exp10)` such that `1 <= num/den < 10`
/// and `val = (num / den) * 10^exp10`. The capacity holds the whole binary64 range, so the checked
/// steps cannot fail for an accepted value.
fn dragon4_align(val: f64) -> Result<(BigUint, BigUint, i32), FloatFmtError> {
    let (m, e) = decode_pos_f64(val);
    let bit_pos = e + (63 - m.leading_zeros() as i32);
    let mut exp10 = ((bit_pos as i64 * 78_913) >> 18) as i32;

    let mut num = BigUint::from_u64(m);
    let mut den = BigUint::from_u64(1);
    if e >= 0 {
        if !num.shl(e as u32) {
            return Err(FloatFmtError::Capacity);
        }
    } else if !den.shl((-e) as u32) {
        return Err(FloatFmtError::Capacity);
    }
    if exp10 >= 0 {
        if !den.mul_pow10(exp10 as u32) {
            return Err(FloatFmtError::Capacity);
        }
    } else if !num.mul_pow10((-exp10) as u32) {
        return Err(FloatFmtError::Capacity);
    }

    loop {
        let mut den10 = den.clone();
        if !den10.mul_u32(10) {
            return Err(FloatFmtError::Capacity);
        }
        if num.cmp(&den10) != core::cmp::Ordering::Less {
            den = den10;
            exp10 += 1;
            continue;
        }
        if num.cmp(&den) == core::cmp::Ordering::Less {
            if !num.mul_u32(10) {
                return Err(FloatFmtError::Capacity);
            }
            exp10 -= 1;
            continue;
        }
        break;
    }

    Ok((num, den, exp10))
}

/// Computes the exact decimal exponent `e` with `10^e <= |val| < 10^(e + 1)` for non-zero finite `val`.
pub(crate) fn exact_decimal_exp(val: f64) -> i32 {
    match dragon4_align(val.abs()) {
        Ok((_, _, exp10)) => exp10,
        Err(_) => 0,
    }
}

/// Extracts `count` (`1..=128`) exact decimal digits for positive finite `val` with
/// ECMA-262 ties-away-from-zero rounding, returning `(exp10_after_carry, digits_len)`.
fn extract_rounded_digits(val: f64, count: usize, digits: &mut [u8; 128]) -> Result<(i32, usize), FloatFmtError> {
    let (mut num, den, mut exp10) = dragon4_align(val)?;
    for i in 0..count {
        digits[i] = b'0' + num.div_digit(&den);
        if i + 1 < count && !num.mul_u32(10) {
            return Err(FloatFmtError::Capacity);
        }
    }
    // Round half away from zero: check `2 * rem >= den`.
    if !num.shl(1) {
        return Err(FloatFmtError::Capacity);
    }
    if num.cmp(&den) != core::cmp::Ordering::Less {
        let mut idx = count;
        let mut carry = true;
        while idx > 0 && carry {
            idx -= 1;
            if digits[idx] == b'9' {
                digits[idx] = b'0';
            } else {
                digits[idx] += 1;
                carry = false;
            }
        }
        if carry {
            digits[0] = b'1';
            digits[1..count].fill(b'0');
            exp10 += 1;
        }
    }
    Ok((exp10, count))
}

/// ECMA-262 `Number.prototype.toFixed(precision)` (`0 <= precision <= 100`).
pub fn fmt_f64_fixed(val: f64, precision: usize, b: &Budget) -> Result<KString, FloatFmtError> {
    if precision > 100 {
        return Err(FloatFmtError::PrecisionRange);
    }
    let mut out = KString::new_in(b);
    if append_non_finite(val, false, &mut out)? {
        return Ok(out);
    }
    if val == 0.0 {
        out.try_push('0')?;
        if precision > 0 {
            out.try_push('.')?;
            push_zeros(&mut out, precision)?;
        }
        return Ok(out);
    }
    let abs = if val < 0.0 {
        out.try_push('-')?;
        -val
    } else {
        val
    };
    if abs >= 1e21 {
        fmt_f64_js(abs, &mut out)?;
        return Ok(out);
    }

    let (num, den, exp10) = dragon4_align(abs)?;
    let total_sig = exp10 + 1 + precision as i32;
    if total_sig < 0 {
        out.try_push('0')?;
        if precision > 0 {
            out.try_push('.')?;
            push_zeros(&mut out, precision)?;
        }
        return Ok(out);
    }
    if total_sig == 0 {
        // First non-zero digit is at 10^-(precision + 1): round up iff num >= 5 * den (2 * num >= 10 * den).
        let mut den5 = den;
        if !den5.mul_u32(5) {
            return Err(FloatFmtError::Capacity);
        }
        let round_up = num.cmp(&den5) != core::cmp::Ordering::Less;
        if precision == 0 {
            out.try_push(if round_up { '1' } else { '0' })?;
        } else {
            out.try_push_str("0.")?;
            push_zeros(&mut out, precision - 1)?;
            out.try_push(if round_up { '1' } else { '0' })?;
        }
        return Ok(out);
    }

    let count = total_sig as usize;
    let mut digits = [0u8; 128];
    let (exp_after, _) = extract_rounded_digits(abs, count, &mut digits)?;
    if exp_after > exp10 {
        if exp_after >= 0 {
            let int_len = (exp_after + 1) as usize;
            out.try_push('1')?;
            push_zeros(&mut out, int_len - 1)?;
            if precision > 0 {
                out.try_push('.')?;
                push_zeros(&mut out, precision)?;
            }
        } else {
            let lead_zeros = (-exp_after - 1) as usize;
            out.try_push_str("0.")?;
            push_zeros(&mut out, lead_zeros)?;
            out.try_push('1')?;
            push_zeros(&mut out, precision - lead_zeros - 1)?;
        }
        return Ok(out);
    }
    let int_digits = if exp_after >= 0 {
        (exp_after + 1) as usize
    } else {
        0
    };

    if int_digits == 0 {
        out.try_push('0')?;
        if precision > 0 {
            out.try_push('.')?;
            let lead_zeros = (-exp_after - 1) as usize;
            push_zeros(&mut out, lead_zeros)?;
            push_ascii_bytes(&mut out, &digits[..count])?;
        }
    } else {
        push_ascii_bytes(&mut out, &digits[..int_digits])?;
        if precision > 0 {
            out.try_push('.')?;
            push_ascii_bytes(&mut out, &digits[int_digits..count])?;
        }
    }
    Ok(out)
}

/// ECMA-262 `Number.prototype.toExponential(precision)` (`0 <= precision <= 100`).
pub fn fmt_f64_exp(
    val: f64,
    precision: usize,
    upper: bool,
    two_digit_exp: bool,
    b: &Budget,
) -> Result<KString, FloatFmtError> {
    let mut out = KString::new_in(b);
    if append_non_finite(val, upper, &mut out)? {
        return Ok(out);
    }
    if precision > 100 {
        return Err(FloatFmtError::PrecisionRange);
    }
    if val == 0.0 {
        out.try_push('0')?;
        if precision > 0 {
            out.try_push('.')?;
            push_zeros(&mut out, precision)?;
        }
        push_exponent(&mut out, 0, upper, two_digit_exp)?;
        return Ok(out);
    }
    let abs = if val < 0.0 {
        out.try_push('-')?;
        -val
    } else {
        val
    };
    let mut digits = [0u8; 128];
    let (exp10, count) = extract_rounded_digits(abs, precision + 1, &mut digits)?;
    out.try_push(digits[0] as char)?;
    if count > 1 {
        out.try_push('.')?;
        push_ascii_bytes(&mut out, &digits[1..count])?;
    }
    push_exponent(&mut out, exp10, upper, two_digit_exp)?;
    Ok(out)
}

/// ECMA-262 `Number.prototype.toPrecision(significant)` (`1 <= significant <= 100`).
pub fn fmt_f64_prec(
    val: f64,
    significant: usize,
    upper: bool,
    keep_zeros: bool,
    two_digit_exp: bool,
    b: &Budget,
) -> Result<KString, FloatFmtError> {
    let mut out = KString::new_in(b);
    if append_non_finite(val, upper, &mut out)? {
        return Ok(out);
    }
    if significant == 0 || significant > 100 {
        return Err(FloatFmtError::PrecisionRange);
    }
    if val == 0.0 {
        out.try_push('0')?;
        if keep_zeros && significant > 1 {
            out.try_push('.')?;
            push_zeros(&mut out, significant - 1)?;
        }
        return Ok(out);
    }
    let abs = if val < 0.0 {
        out.try_push('-')?;
        -val
    } else {
        val
    };

    let mut digits = [0u8; 128];
    let (exp10, count) = extract_rounded_digits(abs, significant, &mut digits)?;
    let sig_digits = &digits[..count];

    if exp10 < -6 || exp10 >= significant as i32 {
        // Exponential form
        let mut frac_len = count - 1;
        if !keep_zeros {
            while frac_len > 0 && sig_digits[frac_len] == b'0' {
                frac_len -= 1;
            }
        }
        out.try_push(sig_digits[0] as char)?;
        if frac_len > 0 {
            out.try_push('.')?;
            push_ascii_bytes(&mut out, &sig_digits[1..=frac_len])?;
        }
        push_exponent(&mut out, exp10, upper, two_digit_exp)?;
    } else if exp10 < 0 {
        // 0.000...digits
        let lead_zeros = (-exp10 - 1) as usize;
        let mut sig_len = count;
        if !keep_zeros {
            while sig_len > 0 && sig_digits[sig_len - 1] == b'0' {
                sig_len -= 1;
            }
        }
        if sig_len == 0 {
            out.try_push('0')?;
        } else {
            out.try_push_str("0.")?;
            push_zeros(&mut out, lead_zeros)?;
            push_ascii_bytes(&mut out, &sig_digits[..sig_len])?;
        }
    } else {
        let int_len = (exp10 + 1) as usize;
        if int_len == count {
            push_ascii_bytes(&mut out, sig_digits)?;
        } else {
            let mut frac_len = count - int_len;
            if !keep_zeros {
                while frac_len > 0 && sig_digits[int_len + frac_len - 1] == b'0' {
                    frac_len -= 1;
                }
            }
            push_ascii_bytes(&mut out, &sig_digits[..int_len])?;
            if frac_len > 0 {
                out.try_push('.')?;
                push_ascii_bytes(&mut out, &sig_digits[int_len..int_len + frac_len])?;
            }
        }
    }
    Ok(out)
}

/// `no_std` IEEE-754 truncation toward zero.
#[inline]
pub(crate) fn f64_trunc(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32 - 1023;
    if exp < 0 {
        return f64::from_bits(bits & (1u64 << 63));
    }
    if exp >= 52 {
        return x;
    }
    let frac_mask = (1u64 << (52 - exp)) - 1;
    f64::from_bits(bits & !frac_mask)
}

/// `no_std` IEEE-754 floor toward `-Infinity`.
#[inline]
pub(crate) fn f64_floor(x: f64) -> f64 {
    let t = f64_trunc(x);
    if x < 0.0 && t != x { t - 1.0 } else { t }
}

/// Formats `|val|` as an IEEE-754 integer double in base 8 or 16, matching JS `Math.abs(val).toString(radix)`.
/// Only integer part is meaningful (`printf`/`awk` pass integerized/floored values; handles `> u64::MAX` via exact binary shifts).
pub(crate) fn fmt_f64_abs_radix(val: f64, radix: u8, upper: bool, out: &mut KString) -> Result<(), MemError> {
    debug_assert!(radix == 8 || radix == 16);
    if val.is_nan() {
        return out.try_push_str(if upper { "NAN" } else { "NaN" });
    }
    if val.is_infinite() {
        return out.try_push_str(if upper { "INFINITY" } else { "Infinity" });
    }
    let abs = f64_trunc(val.abs());
    if abs == 0.0 {
        return out.try_push('0');
    }

    let (m, e) = decode_pos_f64(abs);
    if e <= 0 {
        let int_val = m >> ((-e) as u32);
        return push_u64_radix(int_val, radix, upper, out);
    }

    let shift_bits = e as usize;
    let group_bits = if radix == 8 { 3usize } else { 4usize };
    let rem_bits = shift_bits % group_bits;
    let trailing_zeros = shift_bits / group_bits;
    let lead = m << rem_bits;
    push_u64_radix(lead, radix, upper, out)?;
    push_zeros(out, trailing_zeros)
}

fn push_u64_radix(mut v: u64, radix: u8, upper: bool, out: &mut KString) -> Result<(), MemError> {
    if v == 0 {
        return out.try_push('0');
    }
    let alpha = if upper { b"0123456789ABCDEF" } else { b"0123456789abcdef" };
    let mut buf = [0u8; 24];
    let mut i = buf.len();
    let r = radix as u64;
    while v > 0 {
        i -= 1;
        buf[i] = alpha[(v % r) as usize];
        v /= r;
    }
    push_ascii_bytes(out, &buf[i..])
}

// ----------------------------------------------------------------------------------------- Parsers

/// Parses an unsigned arithmetic literal token (`10`, `010`, `0x1f`, `64#@_`) per EVOL D1,
/// clamping values above `MAX_SAFE_INT` to `MAX_SAFE_INT_F64`.
pub fn parse_arith_literal(raw: &[u8]) -> Result<f64, ArithNumError> {
    if raw.is_empty() {
        return Err(ArithNumError::InvalidNumber);
    }
    if let Some(hash_pos) = raw.iter().position(|&b| b == b'#') {
        let base_bytes = &raw[..hash_pos];
        let digits = &raw[hash_pos + 1..];
        if base_bytes.is_empty() || digits.is_empty() || !base_bytes.iter().all(|b| b.is_ascii_digit()) {
            return Err(ArithNumError::ValueTooGreatForBase);
        }
        let mut base = 0u32;
        for &b in base_bytes {
            base = base.saturating_mul(10).saturating_add((b - b'0') as u32);
            if base > 64 {
                return Err(ArithNumError::ValueTooGreatForBase);
            }
        }
        if !(2..=64).contains(&base) {
            return Err(ArithNumError::ValueTooGreatForBase);
        }
        let mut acc = 0.0f64;
        for &ch in digits {
            let digit = match ch {
                b'0'..=b'9' => (ch - b'0') as u32,
                b'a'..=b'z' => (10 + ch - b'a') as u32,
                b'A'..=b'Z' => {
                    if base <= 36 {
                        (10 + ch - b'A') as u32
                    } else {
                        (36 + ch - b'A') as u32
                    }
                }
                b'@' => 62,
                b'_' => 63,
                _ => return Err(ArithNumError::ValueTooGreatForBase),
            };
            if digit >= base {
                return Err(ArithNumError::ValueTooGreatForBase);
            }
            acc = acc * (base as f64) + (digit as f64);
            if acc > MAX_SAFE_INT_F64 {
                return Ok(MAX_SAFE_INT_F64);
            }
        }
        return Ok(acc);
    }

    if raw.len() >= 2 && raw[0] == b'0' && (raw[1] == b'x' || raw[1] == b'X') {
        let rest = &raw[2..];
        if rest.is_empty() || !rest.iter().all(|b| b.is_ascii_hexdigit()) {
            return Err(ArithNumError::InvalidNumber);
        }
        let mut acc = 0.0f64;
        for &ch in rest {
            let d = match hex_val(ch) {
                Some(v) => v as f64,
                None => return Err(ArithNumError::InvalidNumber),
            };
            acc = acc * 16.0 + d;
            if acc > MAX_SAFE_INT_F64 {
                return Ok(MAX_SAFE_INT_F64);
            }
        }
        return Ok(acc);
    }

    if raw.len() > 1 && raw[0] == b'0' && raw.iter().all(|b| b.is_ascii_digit()) {
        if raw.iter().any(|&b| b == b'8' || b == b'9') {
            return Err(ArithNumError::ValueTooGreatForBase);
        }
        let mut acc = 0.0f64;
        for &ch in raw {
            let d = (ch - b'0') as f64;
            acc = acc * 8.0 + d;
            if acc > MAX_SAFE_INT_F64 {
                return Ok(MAX_SAFE_INT_F64);
            }
        }
        return Ok(acc);
    }

    if !raw.iter().all(|b| b.is_ascii_digit()) {
        return Err(ArithNumError::InvalidNumber);
    }
    let mut acc = 0.0f64;
    for &ch in raw {
        let d = (ch - b'0') as f64;
        acc = acc * 10.0 + d;
        if acc > MAX_SAFE_INT_F64 {
            return Ok(MAX_SAFE_INT_F64);
        }
    }
    Ok(acc)
}

#[inline]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(10 + b - b'a'),
        b'A'..=b'F' => Some(10 + b - b'A'),
        _ => None,
    }
}

/// Decodes one UTF-8 scalar with Latin-1 byte recovery (`0x80..=0xFF` -> `U+00XX`),
/// returning `(scalar_u32, byte_len)`.
#[inline]
pub(crate) fn next_utf8_recovery(bytes: &[u8]) -> (u32, usize) {
    let b0 = bytes[0];
    if b0 < 0x80 {
        return (b0 as u32, 1);
    }
    if (0xc2..=0xdf).contains(&b0) && bytes.len() >= 2 {
        let b1 = bytes[1];
        if (b1 & 0xc0) == 0x80 {
            let cp = (((b0 & 0x1f) as u32) << 6) | ((b1 & 0x3f) as u32);
            return (cp, 2);
        }
    } else if (0xe0..=0xef).contains(&b0) && bytes.len() >= 3 {
        let b1 = bytes[1];
        let b2 = bytes[2];
        if (b1 & 0xc0) == 0x80
            && (b2 & 0xc0) == 0x80
            && !(b0 == 0xe0 && b1 < 0xa0)
            && !(b0 == 0xed && b1 >= 0xa0)
        {
            let cp = (((b0 & 0x0f) as u32) << 12) | (((b1 & 0x3f) as u32) << 6) | ((b2 & 0x3f) as u32);
            return (cp, 3);
        }
    } else if (0xf0..=0xf4).contains(&b0) && bytes.len() >= 4 {
        let b1 = bytes[1];
        let b2 = bytes[2];
        let b3 = bytes[3];
        if (b1 & 0xc0) == 0x80
            && (b2 & 0xc0) == 0x80
            && (b3 & 0xc0) == 0x80
            && !(b0 == 0xf0 && b1 < 0x90)
            && !(b0 == 0xf4 && b1 >= 0x90)
        {
            let cp = (((b0 & 0x07) as u32) << 18)
                | (((b1 & 0x3f) as u32) << 12)
                | (((b2 & 0x3f) as u32) << 6)
                | ((b3 & 0x3f) as u32);
            return (cp, 4);
        }
    }
    (b0 as u32, 1)
}

#[inline]
pub(crate) fn is_js_ws_cp(cp: u32) -> bool {
    matches!(
        cp,
        0x0009..=0x000d
            | 0x0020
            | 0x00a0
            | 0x1680
            | 0x2000..=0x200a
            | 0x2028
            | 0x2029
            | 0x202f
            | 0x205f
            | 0x3000
            | 0xfeff
    )
}

/// Trims leading and trailing JS whitespace (in UTF-8 recovery space) from `raw` in O(N) with zero allocation.
/// Returns `(trimmed_slice, had_trailing_ws_after_non_ws)`.
fn trim_js_ws(raw: &[u8]) -> (&[u8], bool) {
    let mut start = 0usize;
    while start < raw.len() {
        let (cp, len) = next_utf8_recovery(&raw[start..]);
        if !is_js_ws_cp(cp) {
            break;
        }
        start += len;
    }
    let mut end = start;
    let mut pos = start;
    while pos < raw.len() {
        let (cp, len) = next_utf8_recovery(&raw[pos..]);
        pos += len;
        if !is_js_ws_cp(cp) {
            end = pos;
        }
    }
    (&raw[start..end], end < raw.len() && end > start)
}

#[inline]
fn first_utf16_unit(cp: u32) -> u16 {
    if cp <= 0xffff {
        cp as u16
    } else {
        (0xd800 + ((cp - 0x10000) >> 10)) as u16
    }
}

/// Significant decimal digits kept exactly: the value is carried as `mantissa * 10^power` with the
/// kept digits verbatim, and any longer tail can only make the value strictly greater than that
/// integer, so it feeds the sticky bit alone.
///
/// `770` is two digits above the number the longest rounding midpoint needs. A binary64 midpoint is
/// `(2 * m + 1) * 2^(e - 1)` with at most 54 significant bits and at most `1075` binary places in
/// the smallest binade, so its exact decimal form is `(2 * m + 1) * 5^1075 / 10^1075`. The longest
/// case is the midpoint between the two smallest subnormals (`3 * 2^-1075`): its numerator is
/// `3 * 5^1075`, and since `5^1075 = 2,497 bits` while `2^2497` has 752 digits, that numerator has
/// 752 decimal digits. The midpoint between `0` and `2^-1074` is shorter. The widest 54-bit factor
/// `2 * m + 1 < 2^55` at the same binary exponent would give at most `1 + 1,650 = 1,651` digits
/// (`5^1075 = 10^751.6`, `2^55 < 10^16.6`), so every midpoint, including the subnormal ties that
/// matter, stays under `770`. Keeping all of them lets the sticky bit decide what follows, and the
/// two digits of margin above the 752 digits of `3 * 2^-1075` leave the trimmed-zero adjustment
/// room.
const EXACT_DIGIT_LIMIT: usize = 770;

/// Significant decimal digits of the longest binary64 rounding midpoint; see [`EXACT_DIGIT_LIMIT`].
const ROUNDING_MIDPOINT_DIGITS: usize = 752;

/// The largest decimal power the exact path will scale by. The digit limit keeps at most
/// `EXACT_DIGIT_LIMIT` significant digits, and anything whose decimal exponent leaves
/// `[-324, 309]` is settled as 0 or INF before the scaling runs, so a real operand carries
/// `|exp| <= 1093 + 770 = 1863` decimal places. `1700` is below that, so this ceiling is not what
/// bounds a real parse: the digit limit is, and a power past this one is refused (reported as a
/// parse failure, never a wrong value) instead of being scaled into the capacity. `5^1700` alone
/// would be 3,948 bits, over the 3,456-bit capacity, which `mul_pow5` reports rather than fits.
const BOUNDED_POWER: u64 = 1700;

const _: () = assert!(
    EXACT_DIGIT_LIMIT >= ROUNDING_MIDPOINT_DIGITS && FLOAT_DIGITS >= ROUNDING_MIDPOINT_DIGITS
);

/// Exact powers of ten `10^0..=10^22` as `f64` (all are exactly representable).
const POW10: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12,
    1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

/// Clinger fast path for short decimals: at most 19 significant digits and `|power| <= 22`
/// with an exactly representable `u64` mantissa (`<= 2^53-1`) and an exact `10^|power|`.
/// One `f64` multiply/divide is correctly rounded, so no BigUint work is needed. Returns
/// `None` when the fast path does not apply (sticky, too many digits, power out of range,
/// mantissa not exactly representable); the caller falls back to the exact path.
fn try_fast_decimal(digits: &[u8], exp: i64, sticky: bool) -> Option<f64> {
    if sticky || digits.is_empty() {
        return None;
    }
    let mut start = 0usize;
    while start < digits.len() && digits[start] == b'0' {
        start += 1;
    }
    if start >= digits.len() {
        return Some(0.0);
    }
    let mut end = digits.len();
    let mut trailing: i64 = 0;
    while end > start && digits[end - 1] == b'0' {
        end -= 1;
        trailing += 1;
    }
    let sig = end - start;
    if sig == 0 || sig > 19 {
        return None;
    }
    let power = exp.checked_add(trailing)?;
    if !(-22..=22).contains(&power) {
        return None;
    }
    let mut mantissa: u64 = 0;
    for &b in &digits[start..end] {
        let d = u64::from(b - b'0');
        mantissa = mantissa.checked_mul(10)?.checked_add(d)?;
    }
    if mantissa > (1u64 << 53) - 1 {
        return None;
    }
    let m = mantissa as f64;
    let idx = power.unsigned_abs() as usize;
    Some(if power >= 0 { m * POW10[idx] } else { m / POW10[idx] })
}

/// Splits `digits` into `mantissa * 10^power` exactly, keeping at most `EXACT_DIGIT_LIMIT` significant
/// digits of the mantissa and folding the rest into `power` and the sticky bit (`sticky` reports
/// whether the caller already dropped non-zero digits past the string). Returns the number of
/// significant digits kept, which bounds the decimal exponent of the value, or `None` when the
/// mantissa does not fit the capacity, which the caller reads as a parse failure (INF/0).
fn exact_decimal(digits: &[u8], mut exp: i64, mut sticky: bool) -> Option<(BigUint, i64, i64, bool)> {
    let mut mantissa = BigUint::from_u64(0);
    let mut used = 0usize;
    let mut rest = digits;
    while let Some((&digit, tail)) = rest.split_first() {
        if used == EXACT_DIGIT_LIMIT {
            break;
        }
        if !digit.is_ascii_digit() {
            rest = tail;
            continue;
        }
        if used > 0 || digit != b'0' {
            // 770 digits stay below `10^770` (`2^2558`), so neither step can fail here; a failure
            // would still be reported rather than truncated.
            if !mantissa.mul_u32(10) {
                return None;
            }
            mantissa = mantissa.add(&BigUint::from_u64((digit - b'0') as u64))?;
            used += 1;
        }
        rest = tail;
    }
    let mut dropped = 0i64;
    for &digit in rest {
        dropped = dropped.saturating_add(1);
        sticky |= digit != b'0';
    }
    // Both counts only raise the exponent. `dropped` characters of the string are now worth one
    // power of ten each, because the mantissa stops before them: a longer tail only raises the
    // exponent. The mantissa's own trailing zeros are divided out of it below, and removing a factor
    // of ten from the mantissa raises the exponent by the same amount, keeping the value unchanged.
    let trimmed = mantissa.trim_zeros() as i64;
    exp = exp.saturating_add(dropped).saturating_add(trimmed);
    Some((mantissa, exp, used as i64 - trimmed, sticky))
}

/// Places `mantissa * 2^exponent`, with the mantissa's leading bit at `2^52`, into the binary64
/// fields. The mantissa is already rounded to the result unit, so nothing is dropped here.
fn assemble_binary64(mantissa: u64, exponent: i64) -> f64 {
    let mut value = mantissa;
    let mut exponent = exponent;
    if value == 1u64 << 53 {
        value >>= 1;
        exponent = exponent.saturating_add(1);
    }
    // The mantissa's leading bit sits at `2^52`, so the value is `1.f * 2^(exponent + 52)`.
    let biased = exponent.saturating_add(1075);
    if biased >= 2047 {
        return f64::INFINITY;
    }
    if biased >= 1 {
        return f64::from_bits((biased as u64) << 52 | (value & ((1u64 << 52) - 1)));
    }
    // Subnormal: the fraction counts `2^-1074` units, so it is the mantissa shifted down to that
    // scale, one place more than the exponent says because the mantissa carries its leading bit.
    match u32::try_from(1i64.saturating_sub(biased)) {
        Ok(k) if k <= 53 => f64::from_bits(value >> k),
        _ => 0.0,
    }
}

/// Rounds `value * 2^exponent` to the nearest binary64, ties to even. The kept width follows the
/// result unit in the last place: `53` bits of precision, never finer than the fixed `2^-1074` step
/// of the subnormal range. `exact` carries the `(remainder, divisor)` of a division the value came
/// from: a non-zero remainder puts the value strictly above the truncated integer, so a half-unit tie
/// is broken upward instead of to even. Returns `None` when `value` does not fit the capacity, which
/// only an oversized division divisor reaches.
fn round_binary64(value: &BigUint, exact: Option<(&BigUint, &BigUint)>, exponent: i64, sticky: bool) -> Option<f64> {
    let bits = value.bits();
    if bits == 0 {
        return Some(0.0);
    }
    let unit = (exponent.saturating_add(i64::from(bits) - 1) - 52).max(-1074);
    let drop = unit.saturating_sub(exponent);
    let (top, round_up, scale) = if drop <= 0 {
        // The value is already a whole number of result units and holds at most `53` bits, so its
        // own exponent is the unit it counts in.
        (value.to_u64(), false, exponent)
    } else {
        // Every bit may be dropped: a value below one unit in the last place still rounds up to it.
        let drop = u32::try_from(drop).unwrap_or(u32::MAX);
        let top = value.high(bits.saturating_sub(drop));
        // The kept high bits fit in `drop + 53` bits because `top` holds at most 53.
        let shifted = BigUint::from_u64(top).shl_to(drop)?;
        let mut tail = value.clone();
        tail.sub_assign(&shifted);
        let half = BigUint::from_u64(1).shl_to(drop - 1)?;
        let round_up = match tail.cmp(&half) {
            core::cmp::Ordering::Greater => true,
            core::cmp::Ordering::Less => false,
            core::cmp::Ordering::Equal => match exact {
                Some((remainder, _)) if !remainder.is_zero() => true,
                _ => sticky || top & 1 == 1,
            },
        };
        (top, round_up, unit)
    };
    let rounded = if round_up { top.saturating_add(1) } else { top };
    if rounded == 0 {
        return Some(0.0);
    }
    // Normalize the counted units into the 53-bit mantissa the assembly step expects.
    let lift = 53u32.saturating_sub(64 - rounded.leading_zeros());
    Some(assemble_binary64(
        rounded.checked_shl(lift).unwrap_or(rounded),
        scale.saturating_sub(i64::from(lift)),
    ))
}

/// Rounds the exact value `mantissa * 10^power`, `mantissa` non-zero and of a bounded magnitude, to
/// the nearest binary64, or returns `None` when the scaling does not fit the capacity.
///
/// `10^k` is `5^k * 2^k`, so the binary half only moves the exponent and the work below is on a
/// fifth power. A positive power multiplies the mantissa by `5^k`, a negative power divides it by
/// `5^k`, in one step each: the caller settles both ends of the range first, so `5^|k|` stays under
/// `2^3948` and every intermediate fits the capacity. A negative power must divide in one step
/// because only a single division keeps the exact remainder the rounding tie needs.
fn times_power_of_ten(mantissa: &BigUint, power: i64, sticky: bool) -> Option<f64> {
    let magnitude = power.unsigned_abs();
    if magnitude > BOUNDED_POWER as u64 {
        return None;
    }
    let mut fifth = BigUint::from_u64(1);
    if !fifth.mul_pow5(u32::try_from(magnitude).unwrap_or(u32::MAX)) {
        return None;
    }
    if power >= 0 {
        // `mantissa * 5^k * 2^k`: one exact product, then a single rounding of the whole thing.
        let product = mantissa.mul(&fifth)?;
        return round_binary64(&product, None, power, sticky);
    }

    // `mantissa / (5^k * 2^k)`: lifting the numerator by `k` binary places and by `lift` more leaves
    // the value unchanged and gives the quotient at least 54 bits to round. The lift is relative to
    // the divisor, not to a constant: the numerator must reach `54 + bits(5^k)` bits, so a fifth
    // power wider than the mantissa still leaves the quotient to round.
    let lift = numerator_lift(mantissa.bits(), fifth.bits());
    let numerator = mantissa.shl_to(lift)?;
    let (quotient, remainder) = numerator.div_rem(&fifth)?;
    round_binary64(
        &quotient,
        Some((&remainder, &fifth)),
        power.saturating_sub(i64::from(lift)),
        sticky,
    )
}

/// The scale-up that makes one division keep at least 54 bits of the quotient: the numerator is
/// lifted to `56` bits above the divisor, so the quotient keeps `56` bits, two more than the `53`
/// the rounding needs and enough for the truncation to leave a middle bit and a remainder behind.
/// It is the divisor that fixes what the numerator must reach, so a mantissa narrower than the
/// divisor (`9` four hundred times against `5^600`) still gets the lift; a zero lift would truncate
/// that quotient to zero and report `0.0` for `1e-200`.
fn numerator_lift(mantissa_bits: u32, divisor_bits: u32) -> u32 {
    let target = u64::from(divisor_bits) + 56;
    u32::try_from(target.saturating_sub(u64::from(mantissa_bits))).unwrap_or(u32::MAX)
}

/// Correctly rounded binary64 for a non-empty ASCII decimal digit string, scaled by `10^exp`.
/// `sticky` reports whether the caller dropped non-zero digits past `digits`. `None` reports a
/// scaling that did not fit the capacity, which every caller turns into a parse failure: INF for a
/// format and 0 for a conversion, never a truncated value.
pub(crate) fn decimal_binary64(digits: &[u8], exp: i64, sticky: bool) -> Option<f64> {
    if let Some(v) = try_fast_decimal(digits, exp, sticky) {
        return Some(v);
    }
    slow_decimal_binary64(digits, exp, sticky)
}

/// Exact slow path (BigUint) used when the fast path does not apply.
fn slow_decimal_binary64(digits: &[u8], exp: i64, sticky: bool) -> Option<f64> {
    let (mantissa, power, significant, sticky) = exact_decimal(digits, exp, sticky)?;
    if mantissa.is_zero() {
        return Some(0.0);
    }
    // The value lies in `[10^(power + significant - 1), 10^(power + significant))`, which settles the
    // two ends of the binary64 range before any arithmetic runs: everything at or above `10^309`
    // overflows, and everything below `10^-324` is under half the smallest subnormal. The band just
    // above that still rounds either way, so it takes the exact path.
    let decimal_exponent = power.saturating_add(significant);
    if decimal_exponent >= 310 {
        return Some(f64::INFINITY);
    }
    if decimal_exponent <= -324 {
        return Some(0.0);
    }
    times_power_of_ten(&mantissa, power, sticky)
}

fn parse_radix_digits_f64(digits: &[u8], radix_bits: u32) -> f64 {
    let mut acc = 0.0f64;
    let base = (1u32 << radix_bits) as f64;
    for &b in digits {
        let d = match radix_bits {
            1 => (b - b'0') as f64,
            3 => (b - b'0') as f64,
            4 => match hex_val(b) {
                Some(v) => v as f64,
                None => 0.0,
            },
            _ => 0.0,
        };
        acc = acc * base + d;
    }
    acc
}

/// Parses a `printf` integer argument (`%d`, `%i`, `%o`, `%u`, `%x`, `%X`), reproducing
/// character constants, whitespace rules, and partial-parse error recovery.
pub fn parse_printf_int(raw: &[u8]) -> PrintfInt {
    let mut scan = PrintfIntScan::default();
    loop {
        if let Some(number) = scan.step(raw) {
            return number;
        }
    }
}

#[derive(Default)]
pub(crate) struct PrintfIntScan {
    offset: usize,
    start: usize,
    end: usize,
    digits: IntDigits,
}

impl PrintfIntScan {
    pub(crate) fn step(&mut self, raw: &[u8]) -> Option<PrintfInt> {
        if self.offset < raw.len() {
            let (cp, len) = next_utf8_recovery(&raw[self.offset..]);
            self.offset += len;
            if !is_js_ws_cp(cp) {
                self.end = self.offset;
            } else if self.end == 0 {
                self.start = self.offset;
            }
            return None;
        }
        let end = self.start.max(self.end);
        self.digits.step(&raw[self.start..end], end < raw.len())
    }
}

#[derive(Default)]
struct IntDigits {
    cursor: usize,
    significant: Option<usize>,
    radix_value: f64,
    octal: bool,
}

impl IntDigits {
    fn step(&mut self, trimmed: &[u8], has_trailing_ws: bool) -> Option<PrintfInt> {
        if trimmed.is_empty() {
            return Some(PrintfInt { value: 0.0, invalid: false });
        }

        // Character constants: 'c, "c, \'c, \"c
        if trimmed[0] == b'\'' || trimmed[0] == b'"' {
            if trimmed.len() >= 2 {
                let (cp, _) = next_utf8_recovery(&trimmed[1..]);
                return Some(PrintfInt { value: first_utf16_unit(cp) as f64, invalid: false });
            }
        } else if trimmed.len() >= 3 && trimmed[0] == b'\\' && (trimmed[1] == b'\'' || trimmed[1] == b'"') {
            let (cp, _) = next_utf8_recovery(&trimmed[2..]);
            return Some(PrintfInt { value: first_utf16_unit(cp) as f64, invalid: false });
        }

        // Strip a single leading '+'
        let s = if trimmed[0] == b'+' { &trimmed[1..] } else { trimmed };
        if s.is_empty() {
            return Some(PrintfInt { value: 0.0, invalid: true });
        }

        // A nonempty hex prefix permits a suffix. The other radices require all digits.
        if s.len() >= 3 && s[0] == b'0' && matches!(s[1], b'x' | b'X') && s[2].is_ascii_hexdigit() {
            self.cursor = self.cursor.max(2);
            if let Some(digit) = s.get(self.cursor).and_then(|&byte| hex_val(byte)) {
                self.radix_value = self.radix_value * 16.0 + digit as f64;
                self.cursor += 1;
                return None;
            }
            return Some(PrintfInt { value: self.radix_value, invalid: has_trailing_ws });
        }

        let sign = usize::from(matches!(s[0], b'+' | b'-'));
        if self.cursor == 0 {
            self.cursor = sign;
            self.octal = s.len() > 1 && s[0] == b'0';
        }
        if let Some(&digit) = s.get(self.cursor).filter(|b| b.is_ascii_digit()) {
            if self.octal {
                self.octal = digit <= b'7';
                self.radix_value = self.radix_value * 8.0 + (digit - b'0') as f64;
            }
            if digit != b'0' && self.significant.is_none() {
                self.significant = Some(self.cursor);
            }
            self.cursor += 1;
            return None;
        }

        let invalid = has_trailing_ws || self.cursor != s.len() || self.cursor == sign || s[0] == b'+';
        let value = if self.octal && self.cursor == s.len() {
            self.radix_value
        } else if let Some(start) = self.significant {
            // A magnitude whose scaling does not fit the capacity is a parse failure, which a format
            // reports as INF: a decimal integer this long is far past the largest finite binary64.
            let magnitude = if self.cursor - start > 309 {
                f64::INFINITY
            } else {
                decimal_binary64(&s[start..self.cursor], 0, false).unwrap_or(f64::INFINITY)
            };
            if s[0] == b'-' { -magnitude } else { magnitude }
        } else {
            0.0
        };
        Some(PrintfInt { value, invalid })
    }
}

/// JavaScript Number.parseFloat prefix parser.
pub fn parse_f64_prefix(raw: &[u8]) -> Option<f64> {
    let mut scan = PrintfFloatScan::default();
    loop {
        if let Some(number) = scan.step(raw) {
            return number;
        }
    }
}

#[derive(Default)]
pub(crate) struct PrintfFloatScan {
    offset: usize,
    started: bool,
    negative: bool,
    saw_digit: bool,
    dot: bool,
    first: Option<usize>,
    kept: usize,
    power: i64,
    sticky: bool,
    exponent: Option<i64>,
    exponent_negative: bool,
}

/// Significant digits the float scanner keeps, fed straight to [`decimal_binary64`].
///
/// A binary64 rounding midpoint `(2 * m + 1) * 2^(e - 1)` has at most 54 significant bits and at
/// most `1075` binary places, so its exact decimal expansion `(2 * m + 1) * 5^1075 / 10^1075` needs
/// at most 768 significant digits, 768 being the longest case, the midpoint between `0` and
/// `2^-1074`. A parser that keeps fewer cannot tell a midpoint from a value one unit above it;
/// anything after the kept prefix only feeds the sticky bit.
const FLOAT_DIGITS: usize = 769;

impl PrintfFloatScan {
    pub(crate) fn step(&mut self, raw: &[u8]) -> Option<Option<f64>> {
        if !self.started {
            let bytes = &raw[self.offset..];
            if !bytes.is_empty() {
                let (cp, len) = next_utf8_recovery(bytes);
                if is_js_ws_cp(cp) {
                    self.offset += len;
                    return None;
                }
            }
            self.started = true;
            if matches!(bytes.first(), Some(b'+' | b'-')) {
                self.negative = bytes[0] == b'-';
                self.offset += 1;
            }
            if raw[self.offset..].starts_with(b"Infinity") {
                return Some(Some(if self.negative { f64::NEG_INFINITY } else { f64::INFINITY }));
            }
        }

        let byte = raw.get(self.offset).copied();
        if let Some(exponent) = &mut self.exponent {
            if let Some(digit) = byte.filter(u8::is_ascii_digit) {
                *exponent = exponent.saturating_mul(10).saturating_add((digit - b'0') as i64);
                self.offset += 1;
                return None;
            }
        } else {
            match byte {
                Some(digit) if digit.is_ascii_digit() => {
                    self.saw_digit = true;
                    if digit != b'0' {
                        self.first.get_or_insert(self.offset);
                    }
                    if self.first.is_none() {
                        // A zero before the first significant digit only weighs once past the point.
                        self.power -= i64::from(self.dot);
                    } else if self.kept < FLOAT_DIGITS {
                        self.kept += 1;
                        self.power -= i64::from(self.dot);
                    } else {
                        self.sticky |= digit != b'0';
                        self.power += i64::from(!self.dot);
                    }
                    self.offset += 1;
                    return None;
                }
                Some(b'.') if !self.dot => {
                    self.dot = true;
                    self.offset += 1;
                    return None;
                }
                Some(b'e' | b'E') if self.saw_digit => {
                    let sign = raw.get(self.offset + 1);
                    let digits = self.offset + 1 + usize::from(matches!(sign, Some(b'+' | b'-')));
                    if raw.get(digits).is_some_and(u8::is_ascii_digit) {
                        self.exponent_negative = sign == Some(&b'-');
                        self.exponent = Some(0);
                        self.offset = digits;
                        return None;
                    }
                }
                _ => {}
            }
        }
        Some(self.finish(raw))
    }

    fn finish(&self, raw: &[u8]) -> Option<f64> {
        let Some(start) = self.first else {
            return self.saw_digit.then_some(if self.negative { -0.0 } else { 0.0 });
        };
        // `kept` significant digits are kept verbatim: the first one is `first`, then the following
        // characters of `raw` skipping the decimal point. `power` already carries the dropped decimal
        // places, and the sticky flag makes the value a lower bound (an exact midpoint moves up).
        let mut digits = [0u8; FLOAT_DIGITS];
        let mut n = 0;
        for &b in raw[start..].iter() {
            if b == b'.' {
                continue;
            }
            if !b.is_ascii_digit() || n == self.kept {
                break;
            }
            digits[n] = b;
            n += 1;
        }
        let exp = match self.exponent {
            Some(v) => v,
            None => 0,
        };
        let exp = if self.exponent_negative { -exp } else { exp };
        let power = self.power.saturating_add(exp);
        // A conversion whose scaling does not fit the capacity yields 0, matching the `None` the
        // prefix parser reports for an input it cannot read.
        let value = decimal_binary64(&digits[..n], power, self.sticky).unwrap_or(0.0);
        Some(if self.negative { -value } else { value })
    }
}

/// JavaScript `Number(s)` full-string parser.
pub fn parse_f64_strict(raw: &[u8]) -> Option<f64> {
    let (s, _) = trim_js_ws(raw);
    if s.is_empty() {
        return Some(0.0);
    }
    if s == b"Infinity" || s == b"+Infinity" {
        return Some(f64::INFINITY);
    }
    if s == b"-Infinity" {
        return Some(f64::NEG_INFINITY);
    }
    if s.len() > 2 && s[0] == b'0' {
        if (s[1] == b'x' || s[1] == b'X') && s[2..].iter().all(|b| b.is_ascii_hexdigit()) {
            return Some(parse_radix_digits_f64(&s[2..], 4));
        }
        if (s[1] == b'b' || s[1] == b'B') && s[2..].iter().all(|&b| b == b'0' || b == b'1') {
            return Some(parse_radix_digits_f64(&s[2..], 1));
        }
        if (s[1] == b'o' || s[1] == b'O') && s[2..].iter().all(|b| matches!(b, b'0'..=b'7')) {
            return Some(parse_radix_digits_f64(&s[2..], 3));
        }
    }
    let mut scan = PrintfFloatScan::default();
    loop {
        if let Some(number) = scan.step(s) {
            return if scan.offset == s.len() { number } else { None };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::LimitId;

    fn budget() -> Budget {
        Budget::root(LimitId(30), u64::MAX).unwrap()
    }

    #[test]
    fn arith_literals_and_bases() {
        assert_eq!(parse_arith_literal(b"0"), Ok(0.0));
        assert_eq!(parse_arith_literal(b"42"), Ok(42.0));
        assert_eq!(parse_arith_literal(b"010"), Ok(8.0));
        assert_eq!(parse_arith_literal(b"0x1f"), Ok(31.0));
        assert_eq!(parse_arith_literal(b"0XFF"), Ok(255.0));
        assert_eq!(parse_arith_literal(b"08"), Err(ArithNumError::ValueTooGreatForBase));
        assert_eq!(parse_arith_literal(b"2#1010"), Ok(10.0));
        assert_eq!(parse_arith_literal(b"2#102"), Err(ArithNumError::ValueTooGreatForBase));
        assert_eq!(parse_arith_literal(b"36#Z"), Ok(35.0));
        assert_eq!(parse_arith_literal(b"37#Z"), Err(ArithNumError::ValueTooGreatForBase));
        assert_eq!(parse_arith_literal(b"37#A"), Ok(36.0));
        assert_eq!(parse_arith_literal(b"62#Z"), Ok(61.0));
        assert_eq!(parse_arith_literal(b"64#@_"), Ok(4031.0));
        assert_eq!(parse_arith_literal(b"65#1"), Err(ArithNumError::ValueTooGreatForBase));
        assert_eq!(parse_arith_literal(b"9007199254740992"), Ok(MAX_SAFE_INT_F64));
        assert_eq!(parse_arith_literal(b"abc"), Err(ArithNumError::InvalidNumber));
    }

    #[test]
    fn printf_int_rules() {
        assert_eq!(parse_printf_int(b"+42"), PrintfInt { value: 42.0, invalid: false });
        assert_eq!(parse_printf_int(b"-42"), PrintfInt { value: -42.0, invalid: false });
        assert_eq!(parse_printf_int(b"0x10zz"), PrintfInt { value: 16.0, invalid: false });
        assert_eq!(parse_printf_int(b"-0x10"), PrintfInt { value: 0.0, invalid: true });
        assert_eq!(parse_printf_int(b"+010"), PrintfInt { value: 8.0, invalid: false });
        assert_eq!(parse_printf_int(b"-010"), PrintfInt { value: -10.0, invalid: false });
        assert_eq!(parse_printf_int(b"08"), PrintfInt { value: 8.0, invalid: false });
        assert_eq!(parse_printf_int(b"64#a"), PrintfInt { value: 64.0, invalid: true });
        assert_eq!(parse_printf_int(b"3abc"), PrintfInt { value: 3.0, invalid: true });
        assert_eq!(parse_printf_int(b"42 "), PrintfInt { value: 42.0, invalid: true });
        assert_eq!(parse_printf_int(b"   "), PrintfInt { value: 0.0, invalid: false });
        assert_eq!(parse_printf_int("'é".as_bytes()), PrintfInt { value: 233.0, invalid: false });
        assert_eq!(parse_printf_int(b"'"), PrintfInt { value: 0.0, invalid: true });
    }

    #[test]
    fn float_prefix_and_strict_parsers() {
        assert_eq!(parse_f64_prefix(b"  3.5abc"), Some(3.5));
        assert_eq!(parse_f64_prefix(b"0x10"), Some(0.0));
        assert_eq!(parse_f64_prefix(b"+Infinity!"), Some(f64::INFINITY));
        assert_eq!(parse_f64_prefix(b"infinity"), None);
        assert_eq!(parse_f64_prefix(b"1ex"), Some(1.0));

        assert_eq!(parse_f64_strict(b"  \t "), Some(0.0));
        assert_eq!(parse_f64_strict(b"0x10"), Some(16.0));
        assert_eq!(parse_f64_strict(b"0b1011"), Some(11.0));
        assert_eq!(parse_f64_strict(b"0o77"), Some(63.0));
        assert_eq!(parse_f64_strict(b"-0x10"), None);
        assert_eq!(parse_f64_strict(b"3.5abc"), None);
        assert_eq!(parse_f64_strict(b"  -1.25e2  "), Some(-125.0));
    }

    #[test]
    fn js_number_fixture_replay() {
        let raw = include_str!("../../../test/fixtures/l8b-js-numbers.json");
        let b = budget();
        let mut count = 0usize;
        for chunk in raw.split("\"bits\": \"").skip(1) {
            let bits_end = chunk.find('"').unwrap();
            let bits_hex = &chunk[2..bits_end];
            let bits = u64::from_str_radix(bits_hex, 16).unwrap();
            let val = f64::from_bits(bits);

            let extract = |key: &str| -> &str {
                let idx = chunk.find(key).unwrap() + key.len();
                let rest = &chunk[idx..];
                let end = rest.find('"').unwrap();
                &rest[..end]
            };

            let exp_js = extract("\"js\": \"");
            let exp_f0 = extract("\"fixed0\": \"");
            let exp_f6 = extract("\"fixed6\": \"");
            let exp_e6 = extract("\"exp6\": \"");
            let exp_p6 = extract("\"prec6\": \"");

            let got_js = f64_to_js_string(val, &b).unwrap();
            assert_eq!(got_js.as_str(), exp_js, "js mismatch for bits=0x{bits_hex}");

            let got_f0 = fmt_f64_fixed(val, 0, &b).unwrap();
            assert_eq!(got_f0.as_str(), exp_f0, "fixed0 mismatch for bits=0x{bits_hex}");

            let got_f6 = fmt_f64_fixed(val, 6, &b).unwrap();
            assert_eq!(got_f6.as_str(), exp_f6, "fixed6 mismatch for bits=0x{bits_hex}");

            let got_e6 = fmt_f64_exp(val, 6, false, false, &b).unwrap();
            assert_eq!(got_e6.as_str(), exp_e6, "exp6 mismatch for bits=0x{bits_hex}");

            let got_p6 = fmt_f64_prec(val, 6, false, true, false, &b).unwrap();
            assert_eq!(got_p6.as_str(), exp_p6, "prec6 mismatch for bits=0x{bits_hex}");

            count += 1;
        }
        assert!(count >= 600, "expected >= 600 vectors, got {count}");
    }

    #[test]
    fn float_formatting_edges() {
        let b = budget();
        assert_eq!(fmt_f64_fixed(-0.0, 2, &b).unwrap().as_str(), "0.00");
        assert_eq!(fmt_f64_fixed(0.5, 0, &b).unwrap().as_str(), "1");
        assert_eq!(fmt_f64_fixed(2.5, 0, &b).unwrap().as_str(), "3");
        assert_eq!(fmt_f64_fixed(1.15, 1, &b).unwrap().as_str(), "1.1");
        assert_eq!(fmt_f64_fixed(1.25, 1, &b).unwrap().as_str(), "1.3");
        assert_eq!(fmt_f64_fixed(f64::NAN, 101, &b).unwrap_err(), FloatFmtError::PrecisionRange);
        assert_eq!(fmt_f64_exp(f64::INFINITY, 101, true, true, &b).unwrap().as_str(), "INFINITY");
        assert_eq!(fmt_f64_prec(100_000.0, 6, false, false, true, &b).unwrap().as_str(), "100000");
        assert_eq!(fmt_f64_prec(0.0, 1, false, false, true, &b).unwrap().as_str(), "0");
        assert_eq!(fmt_f64_prec(1.23, 0, false, false, true, &b).unwrap_err(), FloatFmtError::PrecisionRange);
    }

    #[test]
    fn js_fmt_specials_and_cutoffs() {
        let b = budget();
        assert_eq!(f64_to_js_string(f64::NAN, &b).unwrap().as_str(), "NaN");
        assert_eq!(f64_to_js_string(-0.0, &b).unwrap().as_str(), "0");
        assert_eq!(f64_to_js_string(f64::INFINITY, &b).unwrap().as_str(), "Infinity");
        assert_eq!(f64_to_js_string(f64::NEG_INFINITY, &b).unwrap().as_str(), "-Infinity");
        assert_eq!(f64_to_js_string(1e-6, &b).unwrap().as_str(), "0.000001");
        assert_eq!(f64_to_js_string(1e-7, &b).unwrap().as_str(), "1e-7");
        assert_eq!(f64_to_js_string(1e20, &b).unwrap().as_str(), "100000000000000000000");
        assert_eq!(f64_to_js_string(1e21, &b).unwrap().as_str(), "1e+21");
        assert_eq!(f64_to_js_string(5e-324, &b).unwrap().as_str(), "5e-324");
    }

    #[test]
    fn fixed_round_up_across_decimal_boundaries() {
        let b = budget();
        assert_eq!(fmt_f64_fixed(0.099, 2, &b).unwrap().as_str(), "0.10");
        assert_eq!(fmt_f64_fixed(0.0099, 3, &b).unwrap().as_str(), "0.010");
        assert_eq!(fmt_f64_fixed(0.99, 1, &b).unwrap().as_str(), "1.0");
        assert_eq!(fmt_f64_fixed(9.99, 1, &b).unwrap().as_str(), "10.0");
        assert_eq!(fmt_f64_fixed(0.04, 0, &b).unwrap().as_str(), "0");
        assert_eq!(fmt_f64_fixed(-0.5, 0, &b).unwrap().as_str(), "-1");
        assert_eq!(fmt_f64_fixed(1e21, 2, &b).unwrap().as_str(), "1e+21");
    }

    #[test]
    fn exp_and_prec_two_digit_and_keep_zeros() {
        let b = budget();
        assert_eq!(fmt_f64_exp(1.5, 2, false, true, &b).unwrap().as_str(), "1.50e+00");
        assert_eq!(fmt_f64_exp(1.5, 2, false, false, &b).unwrap().as_str(), "1.50e+0");
        assert_eq!(fmt_f64_exp(1234.5, 2, true, true, &b).unwrap().as_str(), "1.23E+03");
        assert_eq!(fmt_f64_exp(0.0, 2, false, true, &b).unwrap().as_str(), "0.00e+00");
        assert_eq!(fmt_f64_exp(f64::NAN, 101, true, false, &b).unwrap().as_str(), "NAN");
        assert_eq!(fmt_f64_prec(100.0, 6, false, true, true, &b).unwrap().as_str(), "100.000");
        assert_eq!(fmt_f64_prec(100.0, 6, false, false, true, &b).unwrap().as_str(), "100");
        assert_eq!(fmt_f64_prec(123.4, 2, false, false, true, &b).unwrap().as_str(), "1.2e+02");
    }

    #[test]
    fn radix_abs_formatting_for_large_doubles() {
        let b = budget();
        let mut s = KString::new_in(&b);
        fmt_f64_abs_radix(1e25, 16, false, &mut s).unwrap();
        let expected_hex = format!("{:x}", 1e25_f64 as u128);
        assert_eq!(s.as_str(), expected_hex);

        s.clear();
        fmt_f64_abs_radix(1e25, 8, false, &mut s).unwrap();
        let expected_oct = format!("{:o}", 1e25_f64 as u128);
        assert_eq!(s.as_str(), expected_oct);

        s.clear();
        fmt_f64_abs_radix(f64::NEG_INFINITY, 16, true, &mut s).unwrap();
        assert_eq!(s.as_str(), "INFINITY");
    }

    #[test]
    fn arith_edge_cases_and_clamping() {
        assert_eq!(parse_arith_literal(b""), Err(ArithNumError::InvalidNumber));
        assert_eq!(parse_arith_literal(b"0x"), Err(ArithNumError::InvalidNumber));
        assert_eq!(parse_arith_literal(b"0x1g"), Err(ArithNumError::InvalidNumber));
        assert_eq!(parse_arith_literal(b"1#0"), Err(ArithNumError::ValueTooGreatForBase));
        assert_eq!(parse_arith_literal(b"16#"), Err(ArithNumError::ValueTooGreatForBase));
        assert_eq!(parse_arith_literal(b"#1"), Err(ArithNumError::ValueTooGreatForBase));
        assert_eq!(parse_arith_literal(b"16#g"), Err(ArithNumError::ValueTooGreatForBase));
        assert_eq!(parse_arith_literal(b"077"), Ok(63.0));
        assert_eq!(parse_arith_literal(b"0xFFFFFFFFFFFFFFFF"), Ok(MAX_SAFE_INT_F64));
    }

    #[test]
    fn printf_int_whitespace_and_char_units() {
        assert_eq!(parse_printf_int(b""), PrintfInt { value: 0.0, invalid: false });
        assert_eq!(parse_printf_int(b"  +0x10  "), PrintfInt { value: 16.0, invalid: true });
        assert_eq!(parse_printf_int(b"\"A "), PrintfInt { value: 65.0, invalid: false });
        assert_eq!(parse_printf_int(b"\\'z"), PrintfInt { value: 122.0, invalid: false });
        assert_eq!(parse_printf_int("\'😀".as_bytes()), PrintfInt { value: 0xd83d as f64, invalid: false });
        assert_eq!(parse_printf_int(b"0x"), PrintfInt { value: 0.0, invalid: true });
        assert_eq!(parse_printf_int(b"-0"), PrintfInt { value: 0.0, invalid: false });
        assert_eq!(parse_printf_int(b"++5"), PrintfInt { value: 5.0, invalid: true });
    }

    #[test]
    fn f64_prefix_and_strict_unicode_ws() {
        assert_eq!(parse_f64_prefix("\u{00a0}  -2.5e-1xyz".as_bytes()), Some(-0.25));
        assert_eq!(parse_f64_prefix(b"."), None);
        assert_eq!(parse_f64_prefix(b"+"), None);
        assert_eq!(parse_f64_prefix(b"-InfinityAndBeyond"), Some(f64::NEG_INFINITY));
        assert_eq!(parse_f64_strict("\u{feff} 42 \u{3000}".as_bytes()), Some(42.0));
        assert_eq!(parse_f64_strict(b"+0b10"), None);
        assert_eq!(parse_f64_strict(b"0x"), None);
        assert_eq!(parse_f64_strict(b"NaN"), None);
        assert_eq!(parse_f64_strict(b".5"), Some(0.5));
    }

    #[test]
    fn f64_trunc_and_floor_no_std() {
        assert_eq!(f64_trunc(3.9), 3.0);
        assert_eq!(f64_trunc(-3.9), -3.0);
        assert_eq!(f64_trunc(0.5), 0.0);
        assert_eq!(f64_floor(-1.5), -2.0);
        assert_eq!(f64_floor(-0.1), -1.0);
        assert_eq!(f64_floor(2.9), 2.0);
        assert_eq!(f64_floor(-2.0), -2.0);
    }

    #[test]
    fn exact_decimal_exp_powers_of_ten() {
        assert_eq!(exact_decimal_exp(1.0), 0);
        assert_eq!(exact_decimal_exp(9.999999999999998), 0);
        assert_eq!(exact_decimal_exp(10.0), 1);
        assert_eq!(exact_decimal_exp(0.0001), -4);
        assert_eq!(exact_decimal_exp(0.00009999999999999999), -5);
    }

    #[test]
    fn seeded_random_f64_round_trip_native() {
        let b = budget();
        let mut s = 0x5345_4e54_4c38_4231_u64;
        for _ in 0..500 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let v = f64::from_bits(s);
            let formatted = f64_to_js_string(v, &b).unwrap();
            if v.is_nan() {
                assert_eq!(formatted.as_str(), "NaN");
            } else if v == 0.0 {
                assert_eq!(formatted.as_str(), "0");
            } else if v.is_infinite() {
                assert!(formatted.as_str().ends_with("Infinity"));
            } else {
                let reparsed: f64 = formatted.as_str().parse().unwrap();
                assert_eq!(reparsed.to_bits(), v.to_bits());
            }
        }
    }

    #[test]
    fn to_fixed_subnormal_and_tiny() {
        let b = budget();
        assert_eq!(fmt_f64_fixed(5e-324, 6, &b).unwrap().as_str(), "0.000000");
        assert_eq!(fmt_f64_fixed(-5e-324, 6, &b).unwrap().as_str(), "-0.000000");
        assert_eq!(fmt_f64_fixed(0.05, 1, &b).unwrap().as_str(), "0.1");
    }

    #[test]
    fn to_exp_subnormal_and_negative_zero() {
        let b = budget();
        assert_eq!(fmt_f64_exp(-0.0, 3, false, false, &b).unwrap().as_str(), "0.000e+0");
        assert_eq!(fmt_f64_exp(5e-324, 2, false, false, &b).unwrap().as_str(), "4.94e-324");
        assert_eq!(fmt_f64_exp(5e-324, 2, true, true, &b).unwrap().as_str(), "4.94E-324");
    }

    #[test]
    fn to_prec_rounding_shifts_exp() {
        let b = budget();
        assert_eq!(fmt_f64_prec(9.99e-7, 2, false, true, false, &b).unwrap().as_str(), "0.0000010");
        assert_eq!(fmt_f64_prec(999_999.9, 6, false, true, false, &b).unwrap().as_str(), "1.00000e+6");
        assert_eq!(fmt_f64_prec(999_999.9, 6, false, false, true, &b).unwrap().as_str(), "1e+06");
    }

    #[test]
    fn parse_arith_all_bases_2_to_64() {
        for base in 2u32..=64 {
            let mut buf = [0u8; 8];
            let s = if base < 10 {
                buf[0] = b'0' + base as u8;
                buf[1] = b'#';
                buf[2] = b'1';
                buf[3] = b'0';
                &buf[..4]
            } else {
                buf[0] = b'0' + (base / 10) as u8;
                buf[1] = b'0' + (base % 10) as u8;
                buf[2] = b'#';
                buf[3] = b'1';
                buf[4] = b'0';
                &buf[..5]
            };
            assert_eq!(parse_arith_literal(s), Ok(base as f64));
        }
    }

    #[test]
    fn parse_printf_int_all_unicode_ws() {
        assert_eq!(parse_printf_int("\u{2003}17\u{3000}".as_bytes()), PrintfInt { value: 17.0, invalid: true });
        assert_eq!(parse_printf_int("\u{feff} 99".as_bytes()), PrintfInt { value: 99.0, invalid: false });
    }

    #[test]
    fn parse_f64_strict_extremes() {
        assert_eq!(parse_f64_strict(b"1e309"), Some(f64::INFINITY));
        assert_eq!(parse_f64_strict(b"-1e309"), Some(f64::NEG_INFINITY));
        assert_eq!(parse_f64_strict(b"1e-400"), Some(0.0));
        assert_eq!(parse_f64_strict(b"1.7976931348623157e308"), Some(f64::MAX));
    }

    #[test]
    fn parse_f64_prefix_malformed_exponents() {
        assert_eq!(parse_f64_prefix(b"12e"), Some(12.0));
        assert_eq!(parse_f64_prefix(b"12e+"), Some(12.0));
        assert_eq!(parse_f64_prefix(b"12e-x"), Some(12.0));
        assert_eq!(parse_f64_prefix(b"+.25e2"), Some(25.0));
    }

    /// Every binary64 midpoint is exactly representable in decimal, so a tie is decided by the digit
    /// after it. These spell the midpoints of `1.0`, of the largest subnormal and of the smallest
    /// subnormal, where the exponent sweep and the `2^-1074` step both matter.
    #[test]
    fn parse_f64_rounds_ties_to_even() {
        let ties = [
            "1.00000000000000011102230246251565404236316680908203125",
            "1.000000000000000111022302462515654042363166809082031250000000001",
            "2.2250738585072011e-308",
            "2.4703282292062327208828439643411068618252990130716238221279284125033775363510437593264991818081799618989828234772285886546332835517796989819938739800539093906315035659515570226392290858392449105184435931802849936536152500319370457678249219365623669863658480757001585769269903706311928279558551332927834338409351978015531246597263579574622766465272827220056374006485499977096599470454020828166226237857393450736339007967761930577506740176324673600968951340535537458516661134223766678604162159680461914467291840300530057530849048765391711386591646239524912623653881879636239373280423891018672348497668235089863388587925628302755995657524455507255189313690836254779186948667994968324049705821028513185451396213837722826145437693412532098591327667236328124e-324",
            "2.47032822920623272088284396434110686182529901307162382212792841250337753635104375932649918180817996189898282347722858865463328355177969898199387398005390939063150356595155702263922908583924491051844359318028499365361525003193704576782492193656236698636584807570015857692699037063119282795585513329278343384093519780155312465972635795746227664652728272200563740064854999770965994704540208281662262378573934507363390079677619305775067401763246736009689513405355374585166611342237666786041621596804619144672918403005300575308490487653917113865916462395249126236538818796362393732804238910186723484976682350898633885879256283027559956575244555072551893136908362547791869486679949683240497058210285131854513962138377228261454376934125320985913276672363281251",
        ];
        for raw in ties {
            let expected = raw.parse::<f64>().unwrap().to_bits();
            assert_eq!(parse_f64_strict(raw.as_bytes()).unwrap().to_bits(), expected, "{raw}");
            assert_eq!(parse_f64_prefix(raw.as_bytes()).unwrap().to_bits(), expected, "{raw}");
        }
    }

    /// A seeded sweep of random decimal strings, exponents included, against the reference parser:
    /// it covers the normal range, the subnormals and both ends of the exponent range.
    #[test]
    fn parse_f64_matches_reference_corpus() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..2000 {
            let digits = 1 + (next() % 60) as usize;
            let mut text = String::new();
            if next() % 2 == 0 {
                text.push('-');
            }
            for index in 0..digits {
                let digit = (next() % 10) as u8;
                if index == 0 && digit == 0 {
                    text.push('7');
                } else {
                    text.push((b'0' + digit) as char);
                }
            }
            let point = (next() % (digits as u64 + 1)) as usize;
            if point < digits {
                text.insert(point + usize::from(text.starts_with('-')), '.');
            }
            // Exponents reach past both ends of the binary64 range on purpose.
            if round % 3 != 0 {
                text.push('e');
                text.push(if next() % 2 == 0 { '-' } else { '+' });
                text.push_str(&std::format!("{}", next() % 800));
            }
            let expected = text.parse::<f64>().unwrap().to_bits();
            assert_eq!(parse_f64_strict(text.as_bytes()).unwrap().to_bits(), expected, "{text}");
            assert_eq!(parse_f64_prefix(text.as_bytes()).unwrap().to_bits(), expected, "{text}");
        }
    }

    /// The longest significant prefixes a caller can hand the parser (770 digits, `FLOAT_DIGITS`)
    /// at the extreme powers, checked against `core`'s parser: the whole exact path fits the
    /// capacity there, and no checked step fails on the way.
    #[test]
    fn cap_edge_max_digit_and_exponent_matches_reference() {
        let nines = "9".repeat(EXACT_DIGIT_LIMIT);
        let mut mixed = String::new();
        for index in 0..EXACT_DIGIT_LIMIT {
            mixed.push((b'1' + (index % 9) as u8) as char);
        }
        for digits in [&nines, &mixed] {
            for power in [-1093i64, -1075, -1074, -400, -324, -323, 0, 22, 290, 308, 309] {
                let raw = std::format!("{digits}e{power}");
                let expected = raw.parse::<f64>().unwrap().to_bits();
                let got = decimal_binary64(digits.as_bytes(), power, false)
                    .expect("a bounded operand must fit the capacity");
                assert_eq!(got.to_bits(), expected, "digits={} power={power}", digits.len());
            }
        }
        // The digit limit itself is what bounds the operands: one digit past it is folded into the
        // sticky bit and into the exponent, so the result still matches the full-length reference.
        let over_digits = "9".repeat(EXACT_DIGIT_LIMIT + 1);
        for power in [-700i64, 0] {
            let raw = std::format!("{over_digits}e{power}");
            let expected = raw.parse::<f64>().unwrap().to_bits();
            let got = decimal_binary64(over_digits.as_bytes(), power, false)
                .expect("the kept prefix plus the folded digit must fit the capacity");
            assert_eq!(got.to_bits(), expected, "power={power}");
        }
    }

    /// `2^-1093` and `2^-1092`: two decimal powers far below half the smallest subnormal, so both
    /// round to zero, yet they still reach the exact path with a numerator far narrower than the
    /// divisor, which has to report a zero quotient without losing the remainder.
    #[test]
    fn powers_just_below_the_smallest_subnormal() {
        let halves = ["1e-1092", "1e-1093", "1e-1094", "9e-1075"];
        for raw in halves {
            let (digits, exp) = raw.split_once('e').unwrap();
            let power: i64 = exp.parse().unwrap();
            let got = decimal_binary64(digits.as_bytes(), power, false).unwrap();
            assert_eq!(got.to_bits(), 0.0f64.to_bits(), "{raw}");
            assert_eq!(got.to_bits(), raw.parse::<f64>().unwrap().to_bits(), "{raw}");
        }
        // `2^-1074` is the smallest subnormal and `2^-1075` is its half, which ties to even at zero.
        assert_eq!(parse_f64_strict(b"4.9406564584124654e-324"), Some(f64::from_bits(1)));
        assert_eq!(parse_f64_strict(b"2.4703282292062327e-324"), Some(0.0));
    }

    /// Exact midpoints, in the normal range and in the subnormal range, spelled with 752 and 768
    /// significant digits: the exact midpoint rounds to even, and one digit more at the end moves it
    /// up to the next value. Both the `e-1075` form and the `0.000...` form are covered.
    #[test]
    fn exact_midpoints_and_one_digit_perturbation() {
        // (2^-1074 + 2^-1073) / 2, 752 significant digits.
        const SUB_MID: &str = "74109846876186981626485318930233205854758970392148714663837852375101326090531312779794975454245398856969484704316857659638998506553390969459816219401617281718945106978546710679176872575177347315553307795408549809608457500958111373034747658096871009590975442271004757307809711118935784838675653998783503015228055934046593739791790738723868299395818481660169122019456499931289798411362062484498678713572180352209017023903285791732520220528974020802906854021606612375549983402671300035812486479041385743401875520901590172592547146296175134159774938718574737870961645638908718119841271673056017045493004705269590165763776884908267986972573366521765567941072508764337560846003984904972149117463085539556354188641513168478436313080237596295773983001708984375";
        // (2^-1022 + 2^-1074 / 2), 768 significant digits, the longest midpoint.
        const NORMAL_MID: &str = "222507385850720163012305563795567615250361241457301801308322872404958664760675944619203679411688695321398552054903200090343478188441232557218436756334761702051817599892294139362996674259828589999483014897143355557856769327930601597818316214242506796246078529588519927249357768832073249247992481686923224716596493432925878395010225097395757951057160073834364573849432419299709217920738991976169431413149717326525502008499797367678374315520581880443916381057236779117517775622749741380425338708447819365553307386742083452616251302946202273010905482006765402020154711200202813970014157525912344017736224427371246815175018974555997865323425588621961151633592416795802960447706494647018477736093430045142168360701364747951396213837722826145437693412532098591327667236328125";

        for (mid, exact) in [
            // `3 * 2^-1075` sits between the two smallest subnormals, and the even one is the upper,
            // so the tie rounds up to `f64::from_bits(2)`.
            (SUB_MID, f64::from_bits(2)),
            // `(2^53 + 1) * 2^-1075` sits between the smallest normal and its successor; the smallest
            // normal has an even mantissa, so the tie stays there.
            (NORMAL_MID, f64::MIN_POSITIVE),
        ] {
            let form = std::format!("{mid}e-1075");
            let expected = form.parse::<f64>().unwrap();
            assert_eq!(expected.to_bits(), exact.to_bits(), "core agrees on the tie");
            assert_eq!(
                decimal_binary64(mid.as_bytes(), -1075, false).unwrap().to_bits(),
                exact.to_bits(),
                "the exact midpoint must tie to even"
            );
            assert_eq!(
                parse_f64_strict(form.as_bytes()).unwrap().to_bits(),
                exact.to_bits(),
                "{form}"
            );
            // One decimal unit past the midpoint is no longer a tie; whichever way it falls, the
            // exact digits and `core` must agree.
            let mut neighbour = mid.as_bytes().to_vec();
            let last = neighbour.len() - 1;
            neighbour[last] += 1;
            let above_digits = std::string::String::from_utf8(neighbour).unwrap();
            let above = std::format!("{above_digits}e-1075");
            assert_eq!(
                decimal_binary64(above_digits.as_bytes(), -1075, false).unwrap().to_bits(),
                above.parse::<f64>().unwrap().to_bits(),
                "one unit past the midpoint must match the reference"
            );
            assert_eq!(
                parse_f64_strict(above.as_bytes()).unwrap().to_bits(),
                above.parse::<f64>().unwrap().to_bits(),
                "{above}"
            );
        }
    }

    /// The midpoint between `1.0` and its successor, `1.00000000000000011102230246251565404236316
    /// 680908203125`: the exact midpoint ties to even and stays at `1.0`, and one decimal unit on
    /// each side must not be treated as a tie.
    #[test]
    fn midpoint_of_one_and_its_decimal_perturbation() {
        let midpoint = "1.00000000000000011102230246251565404236316680908203125";
        let below = "1.0000000000000001110223024625156540423631668090820312499999";
        let above = "1.0000000000000001110223024625156540423631668090820312500001";
        assert_eq!(parse_f64_prefix(midpoint.as_bytes()), Some(1.0));
        assert_eq!(parse_f64_prefix(below.as_bytes()), Some(1.0));
        assert_eq!(parse_f64_prefix(above.as_bytes()), Some(1.0 + f64::EPSILON));
    }

    /// The overflow boundary: `f64::MAX` is `2^1024 - 2^971`, and the midpoint between it and
    /// `2^1024` is `2^1024 - 2^970`, which is exactly representable in decimal. `f64::MAX` has an
    /// odd mantissa (`2^53 - 1`) while `2^1024` would carry an even one, so the midpoint ties to
    /// even and overflows to infinity; one decimal unit below it stays at `f64::MAX`.
    #[test]
    fn overflow_midpoint_rounds_to_infinity() {
        const MAX: &str = "179769313486231570814527423731704356798070567525844996598917476803157260780028538760589558632766878171540458953514382464234321326889464182768467546703537516986049910576551282076245490090389328944075868508455133942304583236903222948165808559332123348274797826204144723168738177180919299881250404026184124858368";
        const MID: &str = "179769313486231580793728971405303415079934132710037826936173778980444968292764750946649017977587207096330286416692887910946555547851940402630657488671505820681908902000708383676273854845817711531764475730270069855571366959622842914819860834936475292719074168444365510704342711559699508093042880177904174497792";
        assert_eq!(parse_f64_strict(MAX.as_bytes()), Some(f64::MAX));
        assert_eq!(parse_f64_strict(MID.as_bytes()), Some(f64::INFINITY));
        assert_eq!(parse_f64_prefix(MID.as_bytes()), Some(f64::INFINITY));
        for raw in [MAX, MID] {
            assert_eq!(
                parse_f64_strict(raw.as_bytes()).unwrap().to_bits(),
                raw.parse::<f64>().unwrap().to_bits(),
                "the reference agrees on {} digits",
                raw.len()
            );
        }
        // One decimal unit below the midpoint stays finite, and one digit appended to `f64::MAX`
        // makes a 310-digit value, which is past `10^309` and overflows.
        let below = "179769313486231580793728971405303415079934132710037826936173778980444968292764750946649017977587207096330286416692887910946555547851940402630657488671505820681908902000708383676273854845817711531764475730270069855571366959622842914819860834936475292719074168444365510704342711559699508093042880177904174497790";
        assert_eq!(parse_f64_strict(below.as_bytes()), Some(f64::MAX));
        assert_eq!(parse_f64_strict(std::format!("{MAX}1").as_bytes()), Some(f64::INFINITY));
    }

    /// Truncation past `EXACT_DIGIT_LIMIT`: the exponent must rise by the number of dropped digits
    /// whether the tail is zero or not, and the value must stay exact. `9` repeated 771 times with
    /// exponent `-770` is `9.99...e0`, which rounds to 10.
    #[test]
    fn truncation_beyond_the_digit_limit_keeps_the_exponent() {
        let nines = "9".repeat(EXACT_DIGIT_LIMIT + 1);
        assert_eq!(decimal_binary64(nines.as_bytes(), -770, false).unwrap(), 10.0);
        // A zero tail adds no value but still moves the exponent: the 771-character string is the
        // same integer with the same scaling as the line above.
        let zeros = std::format!("{}0", "9".repeat(EXACT_DIGIT_LIMIT));
        assert_eq!(decimal_binary64(zeros.as_bytes(), -770, false).unwrap(), 10.0);
        // A non-zero tail past the kept digits only feeds the sticky bit, so it cannot move the
        // exponent either: 40 dropped digits make the value ten times larger again.
        let sticky = std::format!("{}{}", "9".repeat(EXACT_DIGIT_LIMIT), "9".repeat(40));
        assert_eq!(decimal_binary64(sticky.as_bytes(), -770, true).unwrap(), 1e40);
        for digits in [&nines, &zeros, &sticky] {
            for power in [-900i64, -811, -771, -770, -20, 0] {
                let raw = std::format!("{digits}e{power}");
                let expected = raw.parse::<f64>().unwrap().to_bits();
                assert_eq!(
                    decimal_binary64(digits.as_bytes(), power, false).unwrap().to_bits(),
                    expected,
                    "digits={} power={power}",
                    digits.len()
                );
            }
        }
    }

    /// Parity of PrintfIntScan with f64::from_str for 309/310-digit inputs, signs, -Infinity.
    #[test]
    fn printf_int_scan_parity_309_310_digits_and_signs() {
        fn expected_of(s: &str) -> f64 {
            s.parse::<f64>().unwrap()
        }
        // 309 digits: "1" + 308 zeros == 1e308 finite; 310 digits => INF
        let mut cases: Vec<String> = Vec::new();
        cases.push("1".to_owned() + &"0".repeat(308));
        cases.push("1".to_owned() + &"0".repeat(309));
        cases.push("-".to_owned() + &"1" + &"0".repeat(308));
        cases.push("-".to_owned() + &"1" + &"0".repeat(309));
        cases.push("+42".to_owned());
        cases.push("-42".to_owned());
        cases.push("179769313486231570814527423731704356798070567525844996598917476803157260780028538760589558632766878171540458953514382464234321326889464182768467546703537516986049910576551282076245490090389328944075868508455133942304583236903222948165808559332123348274797826204144723168738177180919299881250404026184124858368".to_owned());
        for raw in cases {
            let exp = expected_of(&raw);
            let got = parse_printf_int(raw.as_bytes());
            assert_eq!(got.value.to_bits(), exp.to_bits(), "raw={raw}");
        }
        // 309/310-digit negative infinity through the int path
        let neg309 = "-".to_owned() + &"9".repeat(309);
        let neg310 = "-".to_owned() + &"9".repeat(310);
        let pos309: String = "9".repeat(309);
        let pos310: String = "9".repeat(310);
        assert_eq!(parse_printf_int(pos309.as_bytes()).value.to_bits(), expected_of(&pos309).to_bits());
        assert_eq!(parse_printf_int(pos310.as_bytes()).value.to_bits(), expected_of(&pos310).to_bits());
        assert_eq!(parse_printf_int(neg309.as_bytes()).value.to_bits(), expected_of(&neg309).to_bits());
        assert_eq!(parse_printf_int(neg310.as_bytes()).value.to_bits(), expected_of(&neg310).to_bits());
        assert_eq!(parse_printf_int(neg310.as_bytes()).value, f64::NEG_INFINITY);
        assert_eq!(parse_printf_int(pos310.as_bytes()).value, f64::INFINITY);
        // A leading integer of 1,540 nines is far past `f64::MAX`, and the digit-limit truncation
        // must not turn it into a finite value: the exponent rises with every dropped digit.
        let pos1540 = "9".repeat(1540);
        let neg1540 = "-".to_owned() + &pos1540;
        assert_eq!(parse_printf_int(pos1540.as_bytes()).value, f64::INFINITY);
        assert_eq!(parse_printf_int(neg1540.as_bytes()).value, f64::NEG_INFINITY);
        assert_eq!(parse_f64_strict(pos1540.as_bytes()), Some(f64::INFINITY));
        assert_eq!(parse_f64_strict(neg1540.as_bytes()), Some(f64::NEG_INFINITY));
        // signs with zeros and leading spaces
        assert_eq!(parse_printf_int(b"   -42").value, -42.0);
        assert_eq!(parse_printf_int(b"  +42").value, 42.0);
    }

    /// Fast path (Clinger) and slow path agree on random short inputs.
    #[test]
    fn fast_path_agrees_with_slow_on_random_short() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64 ^ 0x5345_4e54;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..2000 {
            // random mantissa <= 2^53-1 without trailing zeros (so power stays in [-22,22])
            let mut mantissa = next() % ((1u64 << 53) - 1);
            if mantissa == 0 {
                mantissa = 1;
            }
            // strip trailing zeros so the folded power stays bounded
            let mut power = ((next() % 45) as i64) - 22;
            // adjust power down when mantissa has trailing zeros that would push it out
            let mut tmp = mantissa;
            let mut tz = 0;
            while tmp % 10 == 0 && tmp > 0 {
                tmp /= 10;
                tz += 1;
            }
            if power + tz > 22 || power + tz < -22 {
                power = power.saturating_sub(tz.max(0));
            }
            let text = std::format!("{mantissa}");
            let digits = text.as_bytes();
            // fast must apply for these bounded short inputs
            let fast = try_fast_decimal(digits, power, false).expect("fast must apply for random short");
            let slow = slow_decimal_binary64(digits, power, false);
            assert_eq!(fast.to_bits(), slow.unwrap().to_bits(), "mantissa={mantissa} power={power}");
            // also compare against the reference parser for the same textual input
            let raw = std::format!("{mantissa}e{power}");
            let expected = raw.parse::<f64>().unwrap().to_bits();
            assert_eq!(fast.to_bits(), expected, "raw={raw}");
        }
        // trailing zeros are folded into power: "12300" == 123*10^2
        assert_eq!(
            decimal_binary64(b"12300", 0, false).unwrap().to_bits(),
            slow_decimal_binary64(b"12300", 0, false).unwrap().to_bits()
        );
        // fast path must not trigger when sticky is set or sig >19 or |power|>22
        assert!(try_fast_decimal(b"123", 0, true).is_none());
        assert!(try_fast_decimal(b"12345678901234567890", 0, false).is_none());
        assert!(try_fast_decimal(b"1", 30, false).is_none());
    }

    /// Broad differential sweep against `core`'s `f64::from_str`, which native tests have and a wasm
    /// build does not. Every case must be bit-identical, signs included.
    ///
    /// The generator is a seeded xorshift64*; the exponent is drawn mostly uniformly over
    /// `[-344, 409]` with extra weight on the subnormal range (`[-345, -290]`), its lower edge
    /// (`[-324, -320]`) and the overflow edge (`[300, 310]`); the mantissa digit count spans 1-20,
    /// 20-60, 60-400 and 60-800. When the drawn exponent is below `-324`, a drawn digit count of 60
    /// or more is replaced by a digit-relative exponent: the power becomes
    /// `digits - 1 - 324 - band`, which puts the decimal exponent `power + digits` one to
    /// `band + 1` places below `10^-324`, so the value lands near or under the smallest subnormal.
    /// `band` spans `0..=776`, which reaches `power` down to `-1100` for a 1-digit mantissa and
    /// `-1100 + 735 + 776 = -1100` for the widest kept mantissa, so a regression in the subnormal
    /// range and in the 770-digit powers that leave before dividing stays inside the sweep.
    struct XorShift(u64);

    impl XorShift {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        /// Uniform in `0..bound`, `bound > 0`.
        fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }
    }

    /// Decimal exponent of a sweep case.
    fn sweep_power(rng: &mut XorShift) -> i64 {
        match rng.below(20) {
            0..=3 => -290 - rng.below(56) as i64,
            4 => -324 + rng.below(5) as i64,
            5..=6 => 300 + rng.below(11) as i64,
            7..=8 => -14 - rng.below(325) as i64,
            _ => -344 + rng.below(754) as i64,
        }
    }

    /// Mantissa digit count of a sweep case, with a digit-relative exponent past the subnormal edge.
    /// Returns the count and the power the case actually uses.
    fn sweep_digits(rng: &mut XorShift, power: i64) -> (usize, i64) {
        let drawn = match rng.below(20) {
            0..=3 => 1 + rng.below(20) as usize,
            4..=9 => 20 + rng.below(41) as usize,
            10..=13 => 60 + rng.below(341) as usize,
            _ => 60 + rng.below(741) as usize,
        };
        if drawn >= 60 && power < -324 {
            let band = rng.below(777) as i64;
            return (drawn, 1 - drawn as i64 - 324 - band);
        }
        (drawn, power)
    }

    /// `count` digit characters: uniform digits, all nines, or a value near one power of ten
    /// (`1000...`, `1000...1`), which puts the kept prefix on a rounding boundary.
    fn sweep_mantissa(rng: &mut XorShift, count: usize) -> std::string::String {
        let shape = rng.below(10);
        let mut text = std::string::String::with_capacity(count);
        for position in 0..count {
            let digit = match shape {
                0..=4 => rng.below(10) as u8,
                5 | 6 => 9,
                7 => u8::from(position == 0),
                _ => {
                    if position == 0 || (position + 1 == count && count > 1) {
                        1
                    } else {
                        0
                    }
                }
            };
            text.push(char::from(b'0' + digit));
        }
        text
    }

    /// One case: the parser on `digits * 10^power` and `core` on the same spelling must agree bit for
    /// bit, through both the exact entry point and the strict scanner, and the leading `-` must flip
    /// exactly the sign bit of the positive result.
    fn sweep_case(digits: &str, power: i64) -> f64 {
        let raw = std::format!("{}e{}", digits, power);
        let expected = raw.parse::<f64>().expect("core parses the sweep input");
        let got = decimal_binary64(digits.as_bytes(), power, false).unwrap_or_else(|| {
            panic!("capacity failure on {} digits at {}\n{}", digits.len(), power, raw)
        });
        assert_eq!(
            got.to_bits(),
            expected.to_bits(),
            "{} digits at {}: got {:?}, want {:?}\n{}",
            digits.len(),
            power,
            got,
            expected,
            raw
        );
        assert_eq!(
            parse_f64_strict(raw.as_bytes()).expect("strict parse").to_bits(),
            expected.to_bits(),
            "{raw}"
        );
        // The sign is the sign bit and nothing else, including `-0.0` for a value under half the
        // smallest subnormal.
        let negative = std::format!("-{raw}");
        let expected_negative = negative.parse::<f64>().expect("core parses the negated input");
        assert_eq!(
            expected_negative.to_bits(),
            expected.to_bits() ^ (1u64 << 63),
            "the reference agrees on the sign of {negative}"
        );
        assert_eq!(
            decimal_binary64(digits.as_bytes(), power, false).map(|v| (-v).to_bits()),
            Some(expected_negative.to_bits()),
            "{negative}"
        );
        assert_eq!(
            parse_f64_strict(negative.as_bytes()).expect("strict parse").to_bits(),
            expected_negative.to_bits(),
            "{negative}"
        );
        got
    }

    /// The sweep shared by the fast and the long run.
    fn sweep_run(cases: u64, seed: u64) {
        let mut rng = XorShift(seed);
        for _ in 0..cases {
            let drawn = sweep_power(&mut rng);
            let (count, power) = sweep_digits(&mut rng, drawn);
            let digits = sweep_mantissa(&mut rng, count);
            sweep_case(&digits, power);
        }
    }

    const DIFFERENTIAL_SEED: u64 = 0x5a17_2b3c_4d5e_6f70;

    /// The always-on sweep: 5,000 cases plus the named cases of every round of review.
    #[test]
    fn differential_against_core_is_bit_identical() {
        sweep_run(5_000, DIFFERENTIAL_SEED);
        differential_explicit_cases();
    }

    /// The long sweep, 50,000 cases: `cargo test --lib num -- --ignored`.
    #[test]
    #[ignore = "50,000-case sweep; run with --ignored"]
    fn differential_against_core_is_bit_identical_long() {
        sweep_run(50_000, DIFFERENTIAL_SEED ^ 0x9e37_79b9);
    }

    /// The named cases each round of review has produced.
    fn differential_explicit_cases() {
        // A 400-digit mantissa against `5^600`: the numerator is narrower than the divisor, so a
        // lift measured from a constant truncated the quotient to `0.0` instead of `1e-200`.
        assert_eq!(
            sweep_case(&"9".repeat(400), -600).to_bits(),
            1e-200f64.to_bits()
        );
        // The widest kept mantissa at the two powers at the bottom of the range: a quotient at the
        // very bottom of the subnormal range, still one division.
        for power in [-1092i64, -1093] {
            let nines = "9".repeat(EXACT_DIGIT_LIMIT);
            let value = sweep_case(&nines, power);
            assert!(value != 0.0 && value < f64::MIN_POSITIVE, "770 nines at {power}: {value:e}");
            let mut leading = std::string::String::from("1");
            leading.push_str(&"0".repeat(EXACT_DIGIT_LIMIT - 2));
            leading.push('1');
            sweep_case(&leading, power + 1);
        }
        // Truncation past the digit limit: `9` 771 times with exponent `-770` is `9.99...e0`.
        sweep_case(&"9".repeat(EXACT_DIGIT_LIMIT + 1), -770);
        // Exact midpoints spelled digit for digit, one decimal unit either side of each: above
        // (last digit `+1`), below (the same spelling with the final digit replaced by `...9`),
        // and the spelled midpoint itself, which ties to even.
        const SUB_MID: &str = "74109846876186981626485318930233205854758970392148714663837852375101326090531312779794975454245398856969484704316857659638998506553390969459816219401617281718945106978546710679176872575177347315553307795408549809608457500958111373034747658096871009590975442271004757307809711118935784838675653998783503015228055934046593739791790738723868299395818481660169122019456499931289798411362062484498678713572180352209017023903285791732520220528974020802906854021606612375549983402671300035812486479041385743401875520901590172592547146296175134159774938718574737870961645638908718119841271673056017045493004705269590165763776884908267986972573366521765567941072508764337560846003984904972149117463085539556354188641513168478436313080237596295773983001708984375";
        const NORMAL_MID: &str = "222507385850720163012305563795567615250361241457301801308322872404958664760675944619203679411688695321398552054903200090343478188441232557218436756334761702051817599892294139362996674259828589999483014897143355557856769327930601597818316214242506796246078529588519927249357768832073249247992481686923224716596493432925878395010225097395757951057160073834364573849432419299709217920738991976169431413149717326525502008499797367678374315520581880443916381057236779117517775622749741380425338708447819365553307386742083452616251302946202273010905482006765402020154711200202813970014157525912344017736224427371246815175018974555997865323425588621961151633592416795802960447706494647018477736093430045142168360701364747951396213837722826145437693412532098591327667236328125";
        for (mid, power) in [(SUB_MID, -1075i64), (NORMAL_MID, -1075)] {
            sweep_case(mid, power);
            let mut bytes = mid.as_bytes().to_vec();
            let last = bytes.len() - 1;
            bytes[last] += 1;
            let above = std::string::String::from_utf8(bytes).unwrap();
            sweep_case(&above, power);
            // One decimal unit below the midpoint: the same digits with the last one dropped to a
            // `9`, so the next spelling down is reachable without arithmetic.
            let below = std::format!("{}9", &mid[..mid.len() - 1]);
            let below_value = sweep_case(&below, power);
            assert!(below_value < mid.parse::<f64>().expect("the midpoint parses"), "{below}");
        }
        // The overflow midpoint `2^1024 - 2^970` ties to even and overflows.
        const MAX_MID: &str = "179769313486231580793728971405303415079934132710037826936173778980444968292764750946649017977587207096330286416692887910946555547851940402630657488671505820681908902000708383676273854845817711531764475730270069855571366959622842914819860834936475292719074168444365510704342711559699508093042880177904174497792";
        assert_eq!(sweep_case(MAX_MID, 0), f64::INFINITY);
        // The review's inputs, both ends of the kept-digit window, and the fast path's neighbours.
        sweep_case(&"9".repeat(EXACT_DIGIT_LIMIT), -323);
        sweep_case(&"1".repeat(EXACT_DIGIT_LIMIT), -323);
        for power in [-22i64, -1, 0, 22] {
            sweep_case("1234567890123456", power);
        }
    }

    /// The sign is the sign bit and nothing else: `"-x"` must be `-(parse "x")` bit for bit, down to
    /// `-0.0` for a value under half the smallest subnormal and `-Infinity` past the top.
    #[test]
    fn signed_input_negates_the_unsigned_result() {
        let zeros = "0".repeat(400);
        let long = std::format!("9{}", "1".repeat(EXACT_DIGIT_LIMIT));
        for raw in [
            std::string::String::from("0"),
            std::string::String::from("1"),
            std::string::String::from("2.5"),
            std::string::String::from("5e-324"),
            std::string::String::from("1e-323"),
            std::string::String::from("1.7976931348623157e308"),
            std::string::String::from("1e309"),
            std::string::String::from("4.9e-325"),
            std::string::String::from("0.0"),
            std::format!("0.{zeros}4e-324"),
            std::format!("{long}e-330"),
            std::format!("{long}e100"),
            std::format!("{zeros}1"),
        ] {
            let positive = parse_f64_strict(raw.as_bytes()).expect("strict parse");
            let negative = std::format!("-{raw}");
            let negated = parse_f64_strict(negative.as_bytes()).expect("strict parse");
            assert_eq!(
                negated.to_bits(),
                positive.to_bits() ^ (1u64 << 63),
                "{negative} must be the negated bits of {raw}"
            );
            assert_eq!(
                negated.to_bits(),
                negative.parse::<f64>().expect("core parses the negated spelling").to_bits(),
                "{negative}"
            );
        }
        let zero = parse_f64_strict(b"-0").expect("strict parse");
        assert_eq!(zero.to_bits(), (-0.0f64).to_bits(), "-0 is negative zero");
        assert!(zero.is_sign_negative());
    }

    /// Fewer than 53 quotient bits: a short mantissa divided by a far wider fifth power leaves a
    /// quotient narrower than the rounding width, which a constant lift truncated to zero.
    #[test]
    fn short_quotients_still_round() {
        for power in [-350i64, -290, -280, -20, -1] {
            for digits in ["1", "9", "12", "150000000009"] {
                let got = decimal_binary64(digits.as_bytes(), power, false).unwrap();
                let expected: f64 = std::format!("{}e{}", digits, power).parse().unwrap();
                assert_eq!(got.to_bits(), expected.to_bits(), "{digits}e{power}");
            }
        }
    }

    /// Decimal exponents below the subnormal edge, at the bottom of the named range: `power` reaches
    /// `-1100` for a short mantissa and for the widest kept mantissa, and every value below half the
    /// smallest subnormal must be `+0.0` with a clean sign bit.
    #[test]
    fn the_bottom_of_the_range_is_zero_and_keeps_its_sign() {
        let zeros = "0".repeat(64);
        let wide = "9".repeat(EXACT_DIGIT_LIMIT);
        for (digits, power) in [
            (std::string::String::from("1"), -1100i64),
            (std::string::String::from("1"), -1094),
            (std::string::String::from("9"), -1094),
            (std::string::String::from("12345678901234567890"), -1094),
            (zeros.clone(), -1100),
            (wide.clone(), -1100),
            (wide, -1094),
        ] {
            let value = sweep_case(&digits, power);
            assert_eq!(value, 0.0, "{} digits at {power} underflows to zero", digits.len());
            let spelled = std::format!("-{}e{}", digits, power);
            let negative = parse_f64_strict(spelled.as_bytes()).expect("strict parse");
            assert_eq!(negative.to_bits(), (-0.0f64).to_bits(), "{spelled}");
        }
    }

    #[test]
    fn printf_float_rounds_long_mantissas_and_exponents() {
        let midpoint = "1.00000000000000011102230246251565404236316680908203125";
        let zeros = "0".repeat(2_048);
        let at_midpoint = std::format!("{midpoint}{zeros}");
        let above_midpoint = std::format!("{at_midpoint}1");
        assert_eq!(parse_f64_prefix(at_midpoint.as_bytes()), Some(1.0));
        assert_eq!(parse_f64_prefix(above_midpoint.as_bytes()), Some(1.0 + f64::EPSILON));
        for raw in [
            std::format!("125{zeros}e-2050"),
            std::format!("-0.{zeros}125e2050"),
            std::format!("1.{zeros}11e-{zeros}324"),
            std::format!("1e9{zeros}"),
            std::format!("-1e-9{zeros}"),
        ] {
            let expected = raw.parse::<f64>().unwrap().to_bits();
            assert_eq!(parse_f64_prefix(raw.as_bytes()).unwrap().to_bits(), expected, "{raw}");
            assert_eq!(parse_f64_strict(raw.as_bytes()).unwrap().to_bits(), expected, "{raw}");
        }
    }
}
