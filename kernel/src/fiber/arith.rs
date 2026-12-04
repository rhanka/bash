//! Explicit-stack IEEE-754 `f64` / ECMA-262 `ToInt32` arithmetic evaluator
//! for `$((...))`, `$[...]`, `((...))`, `for ((;;))`, and array subscripts.
//! Zero Rust recursion on expression depth or variable indirection.
#![allow(dead_code)]
use super::array::ShellArray;
use super::syntax::{ArithAssignOp, ArithBinOp, ArithId, ArithUnaryOp, Span};
use super::{Fail, Fiber};
use crate::mem::KBytes;
use crate::num::{f64_trunc, parse_arith_literal};
use crate::util::{bytes_in, fmt_in};
use core::fmt::Write;

const MAX_INDIRECTION_DEPTH: usize = 100;

/// ECMA-262 `ToInt32` conversion for bitwise operators and shifts.
pub(crate) fn to_i32_js(x: f64) -> i32 {
    if !x.is_finite() || x == 0.0 {
        return 0;
    }
    let mut r = f64_trunc(x) % 4_294_967_296.0;
    if r < 0.0 {
        r += 4_294_967_296.0;
    }
    if r >= 2_147_483_648.0 {
        (r - 4_294_967_296.0) as i32
    } else {
        r as i32
    }
}

#[inline]
fn norm_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

/// `libm`-free `f64` integer exponentiation matching JS `lhs ** rhs` for non-negative `rhs`.
pub(crate) fn f64_pow_js(lhs: f64, rhs: f64) -> f64 {
    if rhs == 0.0 {
        return 1.0;
    }
    if lhs == 1.0 {
        return 1.0;
    }
    if lhs == -1.0 && rhs.is_infinite() {
        return f64::NAN;
    }
    if rhs == f64_trunc(rhs) && rhs > 0.0 && rhs <= (u64::MAX as f64) {
        let mut exp = rhs as u64;
        let mut base = lhs;
        let mut acc = 1.0f64;
        while exp > 0 {
            if exp & 1 != 0 {
                acc *= base;
            }
            exp >>= 1;
            if exp > 0 {
                base *= base;
            }
        }
        return norm_zero(acc);
    }
    // Non-integer positive exponent fallback (unreachable in standard integer bash scripts).
    f64::NAN
}

#[derive(Clone, Copy)]
enum ArithTask {
    Eval { ast: usize, id: ArithId },
    Unary { op: ArithUnaryOp },
    BinaryRhs { ast: usize, op: ArithBinOp, right: ArithId },
    BinaryApply { op: ArithBinOp },
    Ternary { ast: usize, consequent: ArithId, alternate: ArithId },
    AssignRhs {
        ast: usize,
        op: ArithAssignOp,
        var: Span,
        has_sub: bool,
        string_key: Option<Span>,
        value: ArithId,
    },
    AssignApply {
        ast: usize,
        op: ArithAssignOp,
        var: Span,
        has_sub: bool,
        string_key: Option<Span>,
    },
    ArrayRead { ast: usize, array: Span },
    IncDecSub { ast: usize, array: Span, inc: bool, prefix: bool },
    PopIndir,
}

fn arith_msg(fiber: &Fiber, msg: &[u8]) -> Result<Fail, Fail> {
    Ok(Fail::Arith(bytes_in(msg, &fiber.live)?))
}

fn trim_ascii(mut s: &[u8]) -> &[u8] {
    while let Some(&b) = s.first() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&b) = s.last() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn try_parse_signed_literal(s: &[u8]) -> Option<f64> {
    let s = trim_ascii(s);
    if s.is_empty() {
        return Some(0.0);
    }
    let (neg, rest) = if let Some(r) = s.strip_prefix(b"-") {
        (true, trim_ascii(r))
    } else if let Some(r) = s.strip_prefix(b"+") {
        (false, trim_ascii(r))
    } else {
        (false, s)
    };
    let v = parse_arith_literal(rest).ok()?;
    Some(norm_zero(if neg { -v } else { v }))
}

impl Fiber {
    fn read_arith_var_bytes(&self, name: &[u8], check_nounset: bool) -> Result<KBytes, Fail> {
        let mut buf = KBytes::new_in(&self.scratch);
        match name {
            b"?" => {
                let s = fmt_in(&self.scratch, |w| write!(w, "{}", self.last_exit))?;
                return Ok(s.into_bytes());
            }
            b"#" => {
                let s = fmt_in(&self.scratch, |w| write!(w, "{}", self.params.len()))?;
                return Ok(s.into_bytes());
            }
            b"$" => {
                let s = fmt_in(&self.scratch, |w| write!(w, "{}", self.shell.process_info.pid))?;
                return Ok(s.into_bytes());
            }
            b"BASHPID" => {
                let s = fmt_in(&self.scratch, |w| write!(w, "{}", self.bash_pid))?;
                return Ok(s.into_bytes());
            }
            b"-" => {
                self.opts.format_dash(&mut buf)?;
                return Ok(buf);
            }
            b"@" | b"*" => {
                for (idx, p) in self.params.iter().enumerate() {
                    if idx > 0 {
                        buf.try_push(b' ')?;
                    }
                    buf.try_extend_from_slice(p)?;
                }
                return Ok(buf);
            }
            b"0" => return Ok(bytes_in(self.env.get(b"0").map_or(b"bash".as_slice(), |e| &e.value), &self.scratch)?),
            _ if name.len() == 1 && name[0].is_ascii_digit() => {
                let idx = (name[0] - b'0') as usize;
                if let Some(p) = self.params.get(idx - 1) {
                    return Ok(bytes_in(p, &self.scratch)?);
                }
                if check_nounset && self.opts.nounset {
                    return Err(Fail::Nounset(bytes_in(name, &self.live)?));
                }
                return Ok(buf);
            }
            _ => {}
        }
        if let Some(arr) = self.arrays.arrays.get(name) {
            let v = match arr {
                ShellArray::Indexed(_) => arr.get_indexed(0),
                ShellArray::Assoc(_) => arr.get_assoc(b"0"),
            };
            if let Some(val) = v {
                return Ok(bytes_in(val, &self.scratch)?);
            }
            if check_nounset && self.opts.nounset {
                return Err(Fail::Nounset(bytes_in(name, &self.live)?));
            }
            return Ok(buf);
        }
        if let Some(entry) = self.env.get(name) {
            return Ok(bytes_in(&entry.value, &self.scratch)?);
        }
        if check_nounset && self.opts.nounset {
            return Err(Fail::Nounset(bytes_in(name, &self.live)?));
        }
        Ok(buf)
    }
}
