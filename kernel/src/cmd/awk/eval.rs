//! AWK scalar values, coercions, operators, and iterative expression evaluator.
use super::{AssignOp, BinOp, Expr, Fail, Program, Res, Stmt, UnOp};
use crate::format::{format_awk_printf, AwkArg, FormatLimitKind};
use crate::mem::{Budget, KBytes, KVec, MemError};
use crate::num::{f64_to_js_text, f64_trunc, next_utf8_recovery, parse_f64_prefix, parse_f64_strict};
use crate::util::bytes_in;
use core::cmp::Ordering;

pub(crate) enum Val {
    Uninit,
    Num(f64),
    Str(KBytes),
}

impl Val {
    fn try_clone(&self, budget: &Budget) -> Res<Self> {
        Ok(match self {
            Self::Uninit => Self::Uninit,
            Self::Num(n) => Self::Num(*n),
            Self::Str(s) => Self::Str(bytes_in(s.as_slice(), budget).map_err(Fail::Mem)?),
        })
    }
}

fn to_num(v: &Val) -> f64 {
    match v {
        Val::Uninit => 0.0,
        Val::Num(n) => *n,
        Val::Str(s) => parse_f64_prefix(s.as_slice()).unwrap_or(0.0),
    }
}

fn to_bytes(v: &Val, budget: &Budget) -> Res<KBytes> {
    match v {
        Val::Uninit => Ok(KBytes::new_in(budget)),
        Val::Str(s) => bytes_in(s.as_slice(), budget).map_err(Fail::Mem),
        Val::Num(n) => {
            let s = f64_to_js_text(*n, budget).map_err(Fail::Mem)?;
            bytes_in(s.as_bytes(), budget).map_err(Fail::Mem)
        }
    }
}

fn is_truthy(v: &Val) -> bool {
    match v {
        Val::Uninit => false,
        Val::Num(n) => *n != 0.0,
        Val::Str(s) => !s.is_empty() && s.as_slice() != b"0",
    }
}

fn is_numeric_text(s: &[u8]) -> bool {
    let mut i = 0;
    while i < s.len() {
        let (cp, len) = next_utf8_recovery(&s[i..]);
        if !matches!(cp, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff) {
            return parse_f64_strict(s).is_some();
        }
        i += len;
    }
    false
}

fn next_u16(bytes: &[u8], off: &mut usize, pend: &mut Option<u16>) -> Option<u16> {
    if let Some(low) = pend.take() { return Some(low); }
    if *off >= bytes.len() { return None; }
    let (cp, len) = next_utf8_recovery(&bytes[*off..]);
    *off += len;
    if cp <= 0xffff { Some(cp as u16) } else {
        let adj = cp - 0x10000;
        *pend = Some(0xdc00 + ((adj & 0x3ff) as u16));
        Some(0xd800 + ((adj >> 10) as u16))
    }
}

fn cmp_utf16(a: &[u8], b: &[u8]) -> Ordering {
    let (mut ia, mut ib, mut pa, mut pb) = (0, 0, None, None);
    loop {
        match (next_u16(a, &mut ia, &mut pa), next_u16(b, &mut ib, &mut pb)) {
            (Some(ua), Some(ub)) if ua != ub => return ua.cmp(&ub),
            (Some(_), Some(_)) => continue,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn cmp_vals(op: BinOp, a: &Val, b: &Val, budget: &Budget) -> Res<bool> {
    let as_num = |v: &Val| match v {
        Val::Num(n) => Some(*n),
        Val::Str(s) if is_numeric_text(s.as_slice()) => Some(parse_f64_prefix(s.as_slice()).unwrap_or(0.0)),
        _ => None,
    };
    if let (Some(na), Some(nb)) = (as_num(a), as_num(b)) {
        return Ok(match op {
            BinOp::Lt => na < nb, BinOp::Le => na <= nb, BinOp::Eq => na == nb,
            BinOp::Ne => na != nb, BinOp::Ge => na >= nb, _ => na > nb,
        });
    }
    let (sa, sb) = (to_bytes(a, budget)?, to_bytes(b, budget)?);
    let ord = cmp_utf16(sa.as_slice(), sb.as_slice());
    Ok(match op {
        BinOp::Lt => ord == Ordering::Less, BinOp::Le => ord != Ordering::Greater,
        BinOp::Eq => ord == Ordering::Equal, BinOp::Ne => ord != Ordering::Equal,
        BinOp::Ge => ord != Ordering::Less, _ => ord == Ordering::Greater,
    })
}

const LN2_HI: f64 = 0.6931471803691238;
const LN2_LO: f64 = 1.9082149292705877e-10;

fn ln_f64(x: f64) -> f64 {
    let (mut m, mut k) = (x, 0i32);
    if (x.to_bits() >> 52) & 0x7ff == 0 { m *= 1.8014398509481984e16; k -= 54; }
    let bits = m.to_bits();
    k += (((bits >> 52) & 0x7ff) as i32) - 1023;
    let mut m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    if m > core::f64::consts::SQRT_2 { m *= 0.5; k += 1; }
    let u = (m - 1.0) / (m + 1.0);
    let u2 = u * u;
    let (mut term, mut sum) = (u, u);
    for d in [3.0, 5.0, 7.0, 9.0, 11.0, 13.0, 15.0, 17.0] { term *= u2; sum += term / d; }
    (k as f64) * LN2_HI + ((k as f64) * LN2_LO + 2.0 * sum)
}

fn exp_f64(x: f64) -> f64 {
    if x > 709.782712893384 { return f64::INFINITY; }
    if x < -745.1332191019412 { return 0.0; }
    let k = f64_trunc(x * core::f64::consts::LOG2_E + if x >= 0.0 { 0.5 } else { -0.5 }) as i32;
    let r = (x - (k as f64) * LN2_HI) - (k as f64) * LN2_LO;
    let (mut term, mut sum) = (1.0, 1.0);
    for d in 1..=12 { term *= r / (d as f64); sum += term; }
    let (sk, tail) = if k < -1022 { (k + 54, 5.551115123125783e-17) } else { (k, 1.0) };
    sum * f64::from_bits(((sk + 1023) as u64) << 52) * tail
}

fn pow_f64(base: f64, exp: f64) -> f64 {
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
    exp_f64(exp * ln_f64(base))
}

fn apply_arith(op: BinOp, a: f64, b: f64) -> f64 {
    match op {
        BinOp::Add => a + b, BinOp::Sub => a - b, BinOp::Mul => a * b,
        BinOp::Div => if b == 0.0 { 0.0 } else { a / b },
        BinOp::Mod => if b == 0.0 { 0.0 } else { a % b },
        BinOp::Pow => pow_f64(a, b),
        _ => 0.0,
    }
}

#[derive(Clone, Copy)]
enum Task {
    Eval(u32), Unary(UnOp), BinaryRhs(BinOp, u32), BinaryApply(BinOp),
    ToBool, TernaryBranch(u32, u32), AssignApply(AssignOp, u32), CommaNext(u32),
}

fn pop_v(vals: &mut KVec<Val>) -> Res<Val> {
    vals.pop().ok_or(Fail::Mem(MemError::Overflow))
}

