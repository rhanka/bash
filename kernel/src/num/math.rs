//! Shared `libm`-free `f64` transcendental helpers reused by `awk` and `jq_core`.
use super::{f64_floor, f64_trunc};

const DD_SPLIT: f64 = 134_217_729.0;
const LN2_DD: (f64, f64) = (0.693_147_180_559_945_3, 2.319_046_813_846_299_6e-17);
const LN10_DD: (f64, f64) = (2.302_585_092_994_046, -2.170_756_223_382_249_4e-16);
const POW54: f64 = 18_014_398_509_481_984.0;
const INV_POW54: f64 = 5.551_115_123_125_783e-17;
const INV_POW53: f64 = 1.110_223_024_625_156_5e-16;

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

fn dd_ln_parts(a: (f64, f64)) -> (i32, (f64, f64)) {
    let (mut mh, mut ml, mut k) = (a.0, a.1, 0i32);
    if (a.0.to_bits() >> 52) & 0x7ff == 0 { mh *= POW54; ml *= POW54; k -= 54; }
    let bits = mh.to_bits();
    let e = (((bits >> 52) & 0x7ff) as i32) - 1023;
    k += e;
    let mut mh = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    let mut ml = ldexp_f64(ml, -(e as f64));
    if mh > core::f64::consts::SQRT_2 { mh *= 0.5; ml *= 0.5; k += 1; }
    let m = (mh, ml);
    let u = dd_div(dd_add(m, (-1.0, 0.0)), dd_add(m, (1.0, 0.0)));
    let u2 = dd_mul(u, u);
    let (mut s, mut d) = (dd_div_f((1.0, 0.0), 43.0), 41.0);
    while d >= 1.0 { s = dd_add(dd_div_f((1.0, 0.0), d), dd_mul(u2, s)); d -= 2.0; }
    let l = dd_mul(u, s);
    (k, (2.0 * l.0, 2.0 * l.1))
}

fn dd_ln_dd(a: (f64, f64)) -> (f64, f64) {
    let (k, s) = dd_ln_parts(a);
    dd_add(dd_mul((k as f64, 0.0), LN2_DD), s)
}

fn dd_ln(x: f64) -> (f64, f64) { dd_ln_dd((x, 0.0)) }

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

fn dd_exp_dd(t: (f64, f64)) -> (f64, f64) {
    if t.0 > 709.782_712_893_384_1 { return (f64::INFINITY, 0.0); }
    if t.0 < -745.133_219_101_941_3 { return (0.0, 0.0); }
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
    (ldexp_f64(s.0, sk as f64) * tail, ldexp_f64(s.1, sk as f64) * tail)
}

pub(crate) fn exp_f64(x: f64) -> f64 {
    if x.is_nan() { return f64::NAN; }
    dd_exp((x, 0.0))
}

fn expm1_dd(t: (f64, f64)) -> (f64, f64) {
    if t.0.is_nan() { return (f64::NAN, 0.0); }
    if t.0 == f64::INFINITY { return (f64::INFINITY, 0.0); }
    if t.0 == f64::NEG_INFINITY { return (-1.0, 0.0); }
    let e = dd_exp_dd(t);
    if e.0.is_infinite() { return e; }
    dd_add(e, (-1.0, 0.0))
}

/// `no_std` `expm1` via the double-double exponential (accurate for tiny arguments).
pub(crate) fn expm1_f64(x: f64) -> f64 {
    if x == 0.0 { return x; }
    let d = expm1_dd((x, 0.0));
    d.0 + d.1
}

/// `no_std` `log1p`: `atanh` series for `|x| <= 0.5`, otherwise `ln(1 + x)`.
pub(crate) fn log1p_f64(x: f64) -> f64 {
    if x.is_nan() || x < -1.0 { return f64::NAN; }
    if x == -1.0 { return f64::NEG_INFINITY; }
    if x.is_infinite() { return f64::INFINITY; }
    if x == 0.0 { return x; }
    if x.abs() < INV_POW54 { return x; }
    if x.abs() <= 0.5 {
        let t = dd_div((x, 0.0), dd_add((2.0, 0.0), (x, 0.0)));
        let u = dd_mul(t, t);
        let (mut s, mut d) = (dd_div_f((1.0, 0.0), 35.0), 33.0);
        while d >= 1.0 { s = dd_add(dd_div_f((1.0, 0.0), d), dd_mul(u, s)); d -= 2.0; }
        let r = dd_mul(t, s);
        2.0 * r.0 + 2.0 * r.1
    } else {
        let r = dd_ln_dd(two_sum(1.0, x));
        r.0 + r.1
    }
}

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
    if x.is_nan() || x < 0.0 { return f64::NAN; }
    if x == 0.0 { return f64::NEG_INFINITY; }
    if x.is_infinite() { return f64::INFINITY; }
    let (k, s) = dd_ln_parts((x, 0.0));
    (k as f64) + s.0 * core::f64::consts::LOG2_E
}

/// `no_std` `log10` via the double-double natural logarithm divided by `ln(10)`.
pub(crate) fn log10_f64(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 { return f64::NAN; }
    if x == 0.0 { return f64::NEG_INFINITY; }
    if x.is_infinite() { return f64::INFINITY; }
    let q = dd_div(dd_ln(x), LN10_DD);
    q.0 + q.1
}

/// `no_std` `logb` as `floor(log2(|x|))`, matching the oracle on near-power inputs.
pub(crate) fn logb_f64(x: f64) -> f64 {
    if x.is_nan() { return f64::NAN; }
    if x == 0.0 { return f64::NEG_INFINITY; }
    if x.is_infinite() { return f64::INFINITY; }
    f64_floor(log2_f64(x.abs()))
}

/// `no_std` `exp2` via exact binary scaling (`2^x` through `ldexp_f64`).
pub(crate) fn exp2_f64(x: f64) -> f64 {
    if x.is_nan() { return f64::NAN; }
    if x.is_infinite() { return if x > 0.0 { f64::INFINITY } else { 0.0 }; }
    ldexp_f64(1.0, x)
}

/// `no_std` cube root: `pow` seed plus two double-double Newton steps.
/// Huge inputs are scaled by `2^-3k` first so the iteration stays near 1 (no overflow beside `f64::MAX`).
pub(crate) fn cbrt_f64(x: f64) -> f64 {
    if x.is_nan() { return f64::NAN; }
    if x == 0.0 || x.is_infinite() { return x; }
    let ax0 = x.abs();
    let (ax, k) = if ax0 > 1.0e300 {
        let e = (((ax0.to_bits() >> 52) & 0x7ff) as i32) - 1023;
        let k = e.div_euclid(3);
        (ldexp_f64(ax0, -(3.0 * k as f64)), k)
    } else { (ax0, 0) };
    let mut y = (pow_f64(ax, 1.0 / 3.0), 0.0);
    for _ in 0..2 {
        let q = dd_div((ax, 0.0), dd_mul(y, y));
        y = dd_div_f(dd_add(dd_mul((2.0, 0.0), y), q), 3.0);
    }
    let r = ldexp_f64(y.0 + y.1, k as f64);
    if x < 0.0 { -r } else { r }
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

const PI_DD: (f64, f64) = (3.141_592_653_589_793, 1.224_646_799_147_353_2e-16);
const PIO2_DD: (f64, f64) = (1.570_796_326_794_896_6, 6.123_233_995_736_766e-17);

fn dd_sqrt(a: (f64, f64)) -> (f64, f64) {
    if a.0 == 0.0 { return (0.0, 0.0); }
    let mut y = (sqrt_f64(a.0), 0.0);
    for _ in 0..2 {
        let q = dd_div(a, y);
        y = dd_mul((0.5, 0.0), dd_add(y, q));
    }
    y
}

/// Double-double `atan` for a non-negative argument (half-angle reduction plus Taylor series).
fn atan_dd(x: (f64, f64)) -> (f64, f64) {
    if x.0 < 1.0e-290 { return x; }
    if x.0 > 1.0 {
        let r = atan_dd(dd_div((1.0, 0.0), x));
        return dd_add(PIO2_DD, (-r.0, -r.1));
    }
    let mut t = x;
    for _ in 0..3 {
        let s = dd_sqrt(dd_add((1.0, 0.0), dd_mul(t, t)));
        t = dd_div(t, dd_add((1.0, 0.0), s));
    }
    let u = dd_mul(t, t);
    let nu = (-u.0, -u.1);
    let (mut s, mut d) = (dd_div_f((1.0, 0.0), 17.0), 15.0);
    while d >= 1.0 { s = dd_add(dd_div_f((1.0, 0.0), d), dd_mul(nu, s)); d -= 2.0; }
    let r = dd_mul(t, s);
    (8.0 * r.0, 8.0 * r.1)
}

/// `no_std` `atan` via the double-double core above.
pub(crate) fn atan_f64(x: f64) -> f64 {
    if x.is_nan() { return f64::NAN; }
    if x.is_infinite() || x.abs() > 1.0e300 {
        return if x > 0.0 { core::f64::consts::FRAC_PI_2 } else { -core::f64::consts::FRAC_PI_2 };
    }
    if x == 0.0 { return x; }
    let r = atan_dd((x.abs(), 0.0));
    let v = r.0 + r.1;
    if x < 0.0 { -v } else { v }
}

/// `no_std` two-argument arctangent with the full quadrant and special-value table.
pub(crate) fn atan2_f64(y: f64, x: f64) -> f64 {
    if y.is_nan() || x.is_nan() { return f64::NAN; }
    if y == 0.0 {
        if x.is_sign_negative() {
            return if y.is_sign_negative() { -core::f64::consts::PI } else { core::f64::consts::PI };
        }
        return y;
    }
    if x == 0.0 {
        return if y.is_sign_negative() { -core::f64::consts::FRAC_PI_2 } else { core::f64::consts::FRAC_PI_2 };
    }
    if y.is_infinite() {
        if x.is_infinite() {
            let v = if x > 0.0 { core::f64::consts::FRAC_PI_4 } else { 3.0 * core::f64::consts::FRAC_PI_4 };
            return if y < 0.0 { -v } else { v };
        }
        return if y < 0.0 { -core::f64::consts::FRAC_PI_2 } else { core::f64::consts::FRAC_PI_2 };
    }
    if x.is_infinite() {
        if x > 0.0 { return if y.is_sign_negative() { -0.0 } else { 0.0 }; }
        return if y.is_sign_negative() { -core::f64::consts::PI } else { core::f64::consts::PI };
    }
    let (mut ax, mut ay) = (x.abs(), y.abs());
    if ax > 1.0e300 || ay > 1.0e300 {
        let s = f64::from_bits(511 << 52);
        ax *= s; ay *= s;
    }
    let a = if ay <= ax {
        atan_dd(dd_div((ay, 0.0), (ax, 0.0)))
    } else {
        let r = atan_dd(dd_div((ax, 0.0), (ay, 0.0)));
        dd_add(PIO2_DD, (-r.0, -r.1))
    };
    let m = if x > 0.0 { a } else { dd_add(PI_DD, (-a.0, -a.1)) };
    let v = m.0 + m.1;
    if y.is_sign_negative() { -v } else { v }
}

/// Double-double `asin` for `|x| <= sqrt(1/2)` as `atan(x / sqrt(1 - x^2))` in double-double.
#[inline(never)]
fn asin_small_dd(x: (f64, f64)) -> (f64, f64) {
    let s = dd_sqrt(dd_add((1.0, 0.0), dd_mul((-x.0, -x.1), x)));
    let ax = if x.0 < 0.0 { (-x.0, -x.1) } else { x };
    let r = atan_dd(dd_div(ax, s));
    if x.0 < 0.0 { (-r.0, -r.1) } else { r }
}

/// `asin_small_dd(sqrt(d / 2))` for a double-double `d` near zero (the `acos`/`asin` half-angle step).
fn asin_half_dd(d: (f64, f64)) -> (f64, f64) { asin_small_dd(dd_sqrt((0.5 * d.0, 0.5 * d.1))) }

/// `no_std` `asin`; the `|x| > sqrt(1/2)` branch uses `asin(x) = pi/2 - 2*asin(sqrt((1-|x|)/2))`.
pub(crate) fn asin_f64(x: f64) -> f64 {
    if x.is_nan() || x.abs() > 1.0 { return f64::NAN; }
    if x == 1.0 { return core::f64::consts::FRAC_PI_2; }
    if x == -1.0 { return -core::f64::consts::FRAC_PI_2; }
    if x == 0.0 { return x; }
    let ax = x.abs();
    if ax <= core::f64::consts::FRAC_1_SQRT_2 {
        let r = asin_small_dd((x, 0.0));
        return r.0 + r.1;
    }
    let d = dd_add((1.0, 0.0), (-ax, 0.0));
    let t = asin_half_dd(d);
    let v = dd_add(PIO2_DD, (-2.0 * t.0, -2.0 * t.1));
    let r = v.0 + v.1;
    if x < 0.0 { -r } else { r }
}

/// `no_std` `acos`, using the small-angle form near `+1` and near `-1`.
pub(crate) fn acos_f64(x: f64) -> f64 {
    if x.is_nan() || x.abs() > 1.0 { return f64::NAN; }
    if x == 1.0 { return 0.0; }
    if x == -1.0 { return core::f64::consts::PI; }
    if x == 0.0 { return core::f64::consts::FRAC_PI_2; }
    if x > core::f64::consts::FRAC_1_SQRT_2 {
        let d = dd_add((1.0, 0.0), (-x, 0.0));
        let t = asin_half_dd(d);
        return 2.0 * t.0 + 2.0 * t.1;
    }
    if x < -core::f64::consts::FRAC_1_SQRT_2 {
        let d = dd_add((1.0, 0.0), (x, 0.0));
        let t = asin_half_dd(d);
        let v = dd_add(PI_DD, (-2.0 * t.0, -2.0 * t.1));
        return v.0 + v.1;
    }
    let s = dd_sqrt(dd_add((1.0, 0.0), dd_mul((-x, 0.0), (x, 0.0))));
    let a = atan_dd(dd_div(s, (x.abs(), 0.0)));
    let v = if x > 0.0 { a } else { dd_add(PI_DD, (-a.0, -a.1)) };
    v.0 + v.1
}

const PIO2_LO2: f64 = -1.497_384_904_859_169_8e-33;
const INV_PIO2: f64 = 0.636_619_772_367_581_4;

fn sin_poly(r: (f64, f64)) -> (f64, f64) {
    let u = dd_mul(r, r);
    let nu = (-u.0, -u.1);
    let (mut s, mut k) = ((1.0, 0.0), 9.0);
    while k >= 1.0 { s = dd_add((1.0, 0.0), dd_div_f(dd_mul(nu, s), (2.0 * k) * (2.0 * k + 1.0))); k -= 1.0; }
    dd_mul(r, s)
}

fn cos_poly(r: (f64, f64)) -> (f64, f64) {
    let u = dd_mul(r, r);
    let nu = (-u.0, -u.1);
    let (mut s, mut k) = ((1.0, 0.0), 10.0);
    while k >= 1.0 { s = dd_add((1.0, 0.0), dd_div_f(dd_mul(nu, s), (2.0 * k - 1.0) * (2.0 * k))); k -= 1.0; }
    s
}

fn sub_k_pio2(x: (f64, f64), k: i64) -> (f64, f64) {
    if k == 0 { return x; }
    let mag = k.unsigned_abs();
    let sgn = if k < 0 { -1.0 } else { 1.0 };
    let kd = two_sum(sgn * ((mag >> 32) as f64 * 4294967296.0), sgn * ((mag & 0xffff_ffff) as f64));
    let mut r = dd_add(x, { let t = dd_mul(kd, (PIO2_DD.0, 0.0)); (-t.0, -t.1) });
    r = dd_add(r, { let t = dd_mul(kd, (PIO2_DD.1, 0.0)); (-t.0, -t.1) });
    dd_add(r, { let t = dd_mul(kd, (PIO2_LO2, 0.0)); (-t.0, -t.1) })
}

/// `floor((2/pi) * 2^1152)` as little-endian limbs: the exact Payne-Hanek table for the large path.
const INVPIO2_1152: [u64; 18] = [
    0x6bfb5fb11f8d5d08, 0x3d0739f78a5292ea, 0x7527bac7ebe5f17b, 0x4f463f669e5fea2d,
    0x6d367ecf27cb09b7, 0xef2f118b5a0a6d1f, 0x1ff897ffde05980f, 0x9c845f8bbdf9283b,
    0x3991d639835339f4, 0xe99c7026b45f7e41, 0xe88235f52ebb4484, 0xfe1deb1cb129a73e,
    0x06492eea09d1921c, 0xb7246e3a424dd2e0, 0xfe5163abdebbc561, 0xdb6295993c439041,
    0xfc2757d1f534ddc0, 0xa2f9836e4e441529,
];

/// Bits `[lo, lo+n)` of `p` as an integer, most-significant bit first.
#[inline(never)]
fn fld(p: &[u64; 19], lo: usize, n: usize) -> u64 {
    let mut v = 0u64;
    for i in (0..n).rev() { let pos = lo + i; v = (v << 1) | ((p[pos >> 6] >> (pos & 63)) & 1); }
    v
}

/// Exact Payne-Hanek reduction for `|x| > 1.4e19` (normal inputs only): with `|x| = m * 2^(e-52)`
/// (`m` the 53-bit significand), `p = m * floor((2/pi) * 2^1152)` gives `|x| * 2/pi` to 1152 bits;
/// the integer part modulo 4 is the quadrant and the top 106 fractional bits give `f`, so `r = f * pi/2`.
fn reduce_large(x: f64) -> (u32, (f64, f64)) {
    let bits = x.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32 - 1023;
    let m = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
    let mut p = [0u64; 19];
    let mut carry = 0u128;
    for i in 0..18 {
        let v = m as u128 * INVPIO2_1152[i] as u128 + carry;
        p[i] = v as u64;
        carry = v >> 64;
    }
    p[18] = carry as u64;
    let sh = (1204 - e) as usize;
    let mut q = (fld(&p, sh, 2) as u32) & 3;
    let a = fld(&p, sh - 53, 53) as f64 * INV_POW53;
    let b = fld(&p, sh - 106, 53) as f64 * INV_POW53 * INV_POW53;
    let f = if a >= 0.5 { q = (q + 1) & 3; two_sum(a - 1.0, b) } else { two_sum(a, b) };
    let r = dd_mul(f, PIO2_DD);
    if x < 0.0 { ((4 - q) & 3, (-r.0, -r.1)) } else { (q, r) }
}

/// Argument reduction modulo `pi/2` in double-double arithmetic; returns the quadrant and the reduced argument.
/// The `i64` quadrant count covers `|x| <= 1.4e19`; beyond that the exact Payne-Hanek path above is used.
fn reduce_pio2(x: f64) -> (u32, (f64, f64)) {
    if x.abs() > 1.4e19 { return reduce_large(x); }
    let k1 = f64_trunc(x * INV_PIO2) as i64;
    let mut r = sub_k_pio2((x, 0.0), k1);
    let k2 = f64_round(r.0 * INV_PIO2) as i64;
    r = sub_k_pio2(r, k2);
    (k1.wrapping_add(k2).rem_euclid(4) as u32, r)
}

/// `no_std` `sin` via double-double argument reduction and Taylor polynomials on `[-pi/4, pi/4]`.
pub(crate) fn sin_f64(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() { return f64::NAN; }
    if x == 0.0 { return x; }
    let (q, r) = reduce_pio2(x);
    let s = if q % 2 == 0 { sin_poly(r) } else { cos_poly(r) };
    let v = s.0 + s.1;
    if q >= 2 { -v } else { v }
}

/// `no_std` `cos` via the same reduction (quadrants rotated by one).
pub(crate) fn cos_f64(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() { return f64::NAN; }
    let (q, r) = reduce_pio2(x);
    let s = if q % 2 == 0 { cos_poly(r) } else { sin_poly(r) };
    let v = s.0 + s.1;
    if q == 1 || q == 2 { -v } else { v }
}

/// `no_std` `tan` as a double-double quotient of the reduced sine and cosine.
pub(crate) fn tan_f64(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() { return f64::NAN; }
    if x == 0.0 { return x; }
    let (q, r) = reduce_pio2(x);
    let sp = sin_poly(r);
    let cp = cos_poly(r);
    let (s, c) = match q {
        0 => (sp, cp),
        1 => (cp, (-sp.0, -sp.1)),
        2 => ((-sp.0, -sp.1), (-cp.0, -cp.1)),
        _ => ((-cp.0, -cp.1), sp),
    };
    let t = dd_div(s, c);
    t.0 + t.1
}

/// `no_std` `sinh`: `expm1` difference below `20`, shifted exponential above (finite through `710`).
pub(crate) fn sinh_f64(x: f64) -> f64 {
    if x.is_nan() { return f64::NAN; }
    if x == 0.0 || x.is_infinite() { return x; }
    if x.abs() < 20.0 {
        let a = expm1_dd((x, 0.0));
        let b = expm1_dd((-x, 0.0));
        let d = dd_add(a, (-b.0, -b.1));
        return 0.5 * d.0 + 0.5 * d.1;
    }
    let e = dd_exp_dd(dd_add((x.abs(), 0.0), (-LN2_DD.0, -LN2_DD.1)));
    let v = e.0 + e.1;
    if x < 0.0 { -v } else { v }
}

/// `no_std` `cosh`: `1 + expm1` sum below `20`, shifted exponential above.
pub(crate) fn cosh_f64(x: f64) -> f64 {
    if x.is_nan() { return f64::NAN; }
    if x.is_infinite() { return f64::INFINITY; }
    if x.abs() < 20.0 {
        let a = expm1_dd((x, 0.0));
        let b = expm1_dd((-x, 0.0));
        let s = dd_add(a, b);
        let d = dd_add((1.0, 0.0), (0.5 * s.0, 0.5 * s.1));
        return d.0 + d.1;
    }
    let e = dd_exp_dd(dd_add((x.abs(), 0.0), (-LN2_DD.0, -LN2_DD.1)));
    e.0 + e.1
}

/// `no_std` `tanh` as `expm1(2x) / (expm1(2x) + 2)` in double-double.
pub(crate) fn tanh_f64(x: f64) -> f64 {
    if x.is_nan() { return f64::NAN; }
    if x == 0.0 { return x; }
    if x.is_infinite() { return if x > 0.0 { 1.0 } else { -1.0 }; }
    if x.abs() >= 20.0 { return if x < 0.0 { -1.0 } else { 1.0 }; }
    let e = expm1_dd((2.0 * x, 0.0));
    let q = dd_div(e, dd_add(e, (2.0, 0.0)));
    q.0 + q.1
}

/// JS `Math.sign`: `1`, `-1`, the preserved signed zero, or NaN.
pub(crate) fn sign_f64(x: f64) -> f64 {
    if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else if x == 0.0 { x } else { f64::NAN }
}

/// Overflow-safe `hypot` (an infinite operand wins over NaN, as in JS `Math.hypot`).
pub(crate) fn hypot_f64(x: f64, y: f64) -> f64 {
    if x.is_infinite() || y.is_infinite() { return f64::INFINITY; }
    if x.is_nan() || y.is_nan() { return f64::NAN; }
    let (ax, ay) = (x.abs(), y.abs());
    let m = if ax >= ay { ax } else { ay };
    if m == 0.0 { return 0.0; }
    let r = (if ax >= ay { ay } else { ax }) / m;
    m * sqrt_f64(1.0 + r * r)
}

/// JS `Math.max` (NaN propagates; `max(-0, +0)` is `+0`).
pub(crate) fn fmax_f64(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() { return f64::NAN; }
    if x > y { return x; }
    if y > x { return y; }
    if x == 0.0 && y == 0.0 && x.is_sign_negative() && y.is_sign_negative() { return -0.0; }
    if x == 0.0 && y == 0.0 { return 0.0; }
    x
}

/// JS `Math.min` (NaN propagates; `min(-0, +0)` is `-0`).
pub(crate) fn fmin_f64(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() { return f64::NAN; }
    if x < y { return x; }
    if y < x { return y; }
    if x == 0.0 && y == 0.0 && (x.is_sign_negative() || y.is_sign_negative()) { return -0.0; }
    if x == 0.0 && y == 0.0 { return 0.0; }
    x
}

/// `fdim` as `max(x - y, 0)` (NaN propagates).
pub(crate) fn fdim_f64(x: f64, y: f64) -> f64 {
    let d = x - y;
    if d.is_nan() || d > 0.0 { d } else { 0.0 }
}

/// The oracle `remainder`/`drem` formula in plain doubles: `x - round(x / y) * y` with `Math.round`.
pub(crate) fn remainder_f64(x: f64, y: f64) -> f64 { x - f64_round(x / y) * y }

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
