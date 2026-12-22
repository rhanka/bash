//! Shared `libm`-free `f64` transcendental helpers reused by `awk` and `jq_core`.
use super::f64_trunc;

const DD_SPLIT: f64 = 134_217_729.0;
const LN2_DD: (f64, f64) = (0.693_147_180_559_945_3, 2.319_046_813_846_299_6e-17);
const POW54: f64 = 18_014_398_509_481_984.0;
const INV_POW54: f64 = 5.551_115_123_125_783e-17;

#[inline]
fn q_two_sum(a: f64, b: f64) -> (f64, f64) { let s = a + b; (s, b - (s - a)) }
#[inline]
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b; let bb = s - a; (s, (a - (s - bb)) + (b - bb))
}
#[inline]
fn two_prod(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    let ca = DD_SPLIT * a; let ah = ca - (ca - a); let al = a - ah;
    let cb = DD_SPLIT * b; let bh = cb - (cb - b); let bl = b - bh;
    (p, ((ah * bh - p) + ah * bl + al * bh) + al * bl)
}
fn dd_add(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (s1, s2) = two_sum(a.0, b.0); let (t1, t2) = two_sum(a.1, b.1);
    let (v1, v2) = two_sum(s1, s2 + t1); two_sum(v1, v2 + t2)
}
fn dd_mul(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (p1, p2) = two_prod(a.0, b.0); q_two_sum(p1, p2 + a.0 * b.1 + a.1 * b.0)
}
fn dd_div_f(a: (f64, f64), b: f64) -> (f64, f64) {
    let q1 = a.0 / b; let (p1, p2) = two_prod(q1, b);
    let (s1, s2) = two_sum(a.0, -p1); q_two_sum(q1, (s1 + (s2 + a.1 - p2)) / b)
}
fn dd_div(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let q1 = a.0 / b.0; let r = dd_add(a, dd_mul((-q1, 0.0), b));
    let q2 = r.0 / b.0; let r2 = dd_add(r, dd_mul((-q2, 0.0), b));
    dd_add(q_two_sum(q1, q2), (r2.0 / b.0, 0.0))
}

fn dd_ln_parts(x: f64) -> (i32, (f64, f64)) {
    let (mut m, mut k) = (x, 0i32);
    if (x.to_bits() >> 52) & 0x7ff == 0 { m *= POW54; k -= 54; }
    let bits = m.to_bits();
    k += (((bits >> 52) & 0x7ff) as i32) - 1023;
    let mut m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    if m > core::f64::consts::SQRT_2 { m *= 0.5; k += 1; }
    let u = dd_div((m - 1.0, 0.0), dd_add((m, 0.0), (1.0, 0.0)));
    let u2 = dd_mul(u, u);
    let (mut s, mut d) = (dd_div_f((1.0, 0.0), 43.0), 41.0);
    while d >= 1.0 { s = dd_add(dd_div_f((1.0, 0.0), d), dd_mul(u2, s)); d -= 2.0; }
    let l = dd_mul(u, s);
    (k, (2.0 * l.0, 2.0 * l.1))
}

fn dd_ln(x: f64) -> (f64, f64) {
    let (k, s) = dd_ln_parts(x);
    dd_add(dd_mul((k as f64, 0.0), LN2_DD), s)
}

pub(crate) fn ln_f64(x: f64) -> f64 { dd_ln(x).0 }

/// `no_std` ceiling toward `+Infinity` (preserves `-0`, infinities, and NaN).
pub(crate) fn f64_ceil(x: f64) -> f64 {
    if !x.is_finite() { return x; }
    let t = f64_trunc(x);
    if x > t { t + 1.0 } else { t }
}

/// `no_std` `Math.round`: nearest integer, halves toward `+Infinity`, and a `-0` result for negative inputs that round to zero.
pub(crate) fn f64_round(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 { return x; }
    let t = f64_trunc(x);
    let f = x - t;
    let r = if f >= 0.5 { t + 1.0 } else if f < -0.5 { t - 1.0 } else { t };
    if r == 0.0 { f64::from_bits(x.to_bits() & (1u64 << 63)) } else { r }
}

fn dd_exp(t: (f64, f64)) -> f64 {
    if t.0 > 709.782_712_893_384_1 { return f64::INFINITY; }
    if t.0 < -745.133_219_101_941_3 { return 0.0; }
    let k = f64_trunc(t.0 * core::f64::consts::LOG2_E + if t.0 >= 0.0 { 0.5 } else { -0.5 }) as i32;
    let r = dd_add(t, dd_mul((-(k as f64), 0.0), LN2_DD));
    let (mut s, mut d) = ((1.0, 0.0), 24.0);
    while d >= 1.0 { s = dd_add((1.0, 0.0), dd_div_f(dd_mul(r, s), d)); d -= 1.0; }
    let (sk, tail) = if k < -1022 {
        (k + 54, INV_POW54)
    } else if k > 1023 {
        (k - 54, POW54)
    } else {
        (k, 1.0)
    };
    (s.0 + s.1) * f64::from_bits(((sk + 1023) as u64) << 52) * tail
}

pub(crate) fn exp_f64(x: f64) -> f64 { dd_exp((x, 0.0)) }

fn pow_pos(base: f64, exp: f64, is_int: bool) -> f64 {
    if is_int {
        let bits = base.to_bits();
        let be = ((bits >> 52) & 0x7ff) as i32;
        if be != 0 && (bits & ((1u64 << 52) - 1)) == 0 {
            return ldexp_f64(1.0, ((be - 1023) as f64) * exp);
        }
    }
    if exp.abs() > 1e20 {
        return if (base > 1.0) == (exp > 0.0) { f64::INFINITY } else { 0.0 };
    }
    if exp.abs() < 1e-20 { return 1.0; }
    dd_exp(dd_mul((exp, 0.0), dd_ln(base)))
}

pub(crate) fn pow_f64(base: f64, exp: f64) -> f64 {
    if exp == 0.0 { return 1.0; }
    if base.is_nan() || exp.is_nan() || (base.abs() == 1.0 && exp.is_infinite()) { return f64::NAN; }
    if base == 1.0 { return 1.0; }
    if exp == 1.0 { return base; }
    if exp == -1.0 { return 1.0 / base; }
    if base == 0.0 { return if exp > 0.0 { 0.0 } else { f64::INFINITY }; }
    let is_int = exp == f64_trunc(exp);
    if base < 0.0 {
        if !base.is_finite() {
            let neg = is_int && exp.abs() < 9_007_199_254_740_992.0 && (exp.abs() as u64 & 1) != 0;
            let mag = if exp > 0.0 { f64::INFINITY } else { 0.0 };
            return if neg { -mag } else { mag };
        }
        if !is_int { return f64::NAN; }
        let neg = exp.abs() < 9_007_199_254_740_992.0 && (exp.abs() as u64 & 1) != 0;
        let mag = pow_pos(-base, exp, is_int);
        return if neg { -mag } else { mag };
    }
    if base.is_infinite() { return if exp > 0.0 { f64::INFINITY } else { 0.0 }; }
    if exp.is_infinite() { return if (base > 1.0) == (exp > 0.0) { f64::INFINITY } else { 0.0 }; }
    if exp == 0.5 { return sqrt_f64(base); }
    if exp == -0.5 { return 1.0 / sqrt_f64(base); }
    pow_pos(base, exp, is_int)
}

pub(crate) fn log2_f64(x: f64) -> f64 {
    let (k, s) = dd_ln_parts(x);
    (k as f64) + s.0 * core::f64::consts::LOG2_E
}

fn exp2_frac(r: f64) -> f64 {
    if r == 0.0 { return 1.0; }
    if r == 0.5 { return core::f64::consts::SQRT_2; }
    if r == -0.5 { return 1.0 / core::f64::consts::SQRT_2; }
    dd_exp(dd_mul((r, 0.0), LN2_DD))
}

/// Computes `x * 2^exp` with exact binary scaling across subnormal and overflow boundaries.
pub(crate) fn ldexp_f64(mut x: f64, exp: f64) -> f64 {
    if exp.is_nan() { return f64::NAN; }
    if !exp.is_finite() { return x * if exp > 0.0 { f64::INFINITY } else { 0.0 }; }
    let k = f64_trunc(exp);
    let frac = exp2_frac(exp - k);
    if k >= 0.0 {
        x *= frac;
        if k > 2100.0 { return x * f64::INFINITY; }
        let mut n = k as i32;
        while n > 1022 { x *= f64::from_bits((1022 + 1023) << 52); n -= 1022; }
        return x * f64::from_bits(((n + 1023) as u64) << 52);
    }
    if k < -2100.0 { return x * 0.0; }
    let mut n = k as i32;
    while n < -1022 { x *= f64::from_bits(((-1022 + 1023) as u64) << 52); n += 1022; }
    x * f64::from_bits(((n + 1023) as u64) << 52) * frac
}

/// Correctly rounded IEEE-754 `f64` square root without `libm`.
pub(crate) fn sqrt_f64(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 { return f64::NAN; }
    if x == 0.0 || x.is_infinite() { return x; }
    let bits = x.to_bits();
    let mut exp = ((bits >> 52) & 0x7ff) as i32;
    let mut sig = (bits & ((1u64 << 52) - 1)) as u128;
    if exp == 0 {
        exp = 1;
        while (sig & (1u128 << 52)) == 0 { sig <<= 1; exp -= 1; }
    } else { sig |= 1u128 << 52; }
    exp -= 1023;
    if (exp & 1) != 0 { sig <<= 1; exp -= 1; }
    let (mut n, mut q, mut bit) = (sig << 54, 0u128, 1u128 << 108);
    while bit > n { bit >>= 2; }
    while bit != 0 {
        if n >= q + bit { n -= q + bit; q = (q >> 1) + bit; } else { q >>= 1; }
        bit >>= 2;
    }
    let round = (q & 1) != 0;
    let mut mant = q >> 1;
    if round && (n != 0 || (mant & 1) != 0) { mant += 1; }
    let mut out_exp = (exp >> 1) + 1023;
    if mant >= (1u128 << 53) { mant >>= 1; out_exp += 1; }
    f64::from_bits(((out_exp as u64) << 52) | ((mant as u64) & ((1u64 << 52) - 1)))
}
