//! Shared `libm`-free `f64` transcendental helpers reused by `awk` and `jq_core`.
use super::f64_trunc;

const LN2_HI: f64 = 0.6931471803691238;
const LN2_LO: f64 = 1.9082149292705877e-10;

fn ln_parts(x: f64) -> (i32, f64) {
    let (mut m, mut k) = (x, 0i32);
    if (x.to_bits() >> 52) & 0x7ff == 0 { m *= 1.8014398509481984e16; k -= 54; }
    let bits = m.to_bits();
    k += (((bits >> 52) & 0x7ff) as i32) - 1023;
    let mut m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    if m > core::f64::consts::SQRT_2 { m *= 0.5; k += 1; }
    let u = (m - 1.0) / (m + 1.0);
    let u2 = u * u;
    let (mut term, mut sum) = (u, u);
    for d in [3.0, 5.0, 7.0, 9.0, 11.0, 13.0, 15.0, 17.0, 19.0, 21.0] { term *= u2; sum += term / d; }
    (k, 2.0 * sum)
}

pub(crate) fn ln_f64(x: f64) -> f64 {
    let (k, s) = ln_parts(x);
    (k as f64) * LN2_HI + ((k as f64) * LN2_LO + s)
}

pub(crate) fn exp_f64(x: f64) -> f64 {
    if x > 709.782712893384 { return f64::INFINITY; }
    if x < -745.1332191019412 { return 0.0; }
    let k = f64_trunc(x * core::f64::consts::LOG2_E + if x >= 0.0 { 0.5 } else { -0.5 }) as i32;
    let r = (x - (k as f64) * LN2_HI) - (k as f64) * LN2_LO;
    let (mut term, mut sum) = (1.0, 1.0);
    for d in 1..=14 { term *= r / (d as f64); sum += term; }
    let (sk, tail) = if k < -1022 {
        (k + 54, 5.551115123125783e-17)
    } else if k > 1023 {
        (k - 54, 18014398509481984.0)
    } else {
        (k, 1.0)
    };
    sum * f64::from_bits(((sk + 1023) as u64) << 52) * tail
}

pub(crate) fn pow_f64(base: f64, exp: f64) -> f64 {
    if exp == 0.0 { return 1.0; }
    if base.is_nan() || exp.is_nan() || (base.abs() == 1.0 && exp.is_infinite()) { return f64::NAN; }
    if base == 1.0 { return 1.0; }
    if exp == f64_trunc(exp) && exp.abs() <= (u64::MAX as f64) {
        let (mut n, mut b, mut acc) = (exp.abs() as u64, base, 1.0f64);
        while n > 0 {
            if n & 1 != 0 { acc *= b; }
            n >>= 1;
            if n > 0 { b *= b; }
        }
        return if exp < 0.0 { 1.0 / acc } else { acc };
    }
    if base == 0.0 { return if exp > 0.0 { 0.0 } else { f64::INFINITY }; }
    if base < 0.0 { return if base.is_infinite() && exp > 0.0 { f64::INFINITY } else if base.is_infinite() { 0.0 } else { f64::NAN }; }
    if base.is_infinite() { return if exp > 0.0 { f64::INFINITY } else { 0.0 }; }
    if exp.is_infinite() { return if (base > 1.0) == (exp > 0.0) { f64::INFINITY } else { 0.0 }; }
    if exp == 0.5 { return base.sqrt(); }
    if exp == -0.5 { return 1.0 / base.sqrt(); }
    exp_f64(exp * ln_f64(base))
}
