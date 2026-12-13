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
