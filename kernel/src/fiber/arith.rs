//! Explicit-stack IEEE-754 `f64` / ECMA-262 `ToInt32` arithmetic evaluator
//! for `$((...))`, `$[...]`, `((...))`, `for ((;;))`, and array subscripts.
//! Zero Rust recursion on expression depth or variable indirection.
#![allow(dead_code)]
use super::array::{ShellArray, VarAttrs};
use super::syntax::{
    ident_byte, ident_start, ArithAssignOp, ArithBinOp, ArithExpr, ArithId, ArithUnaryOp, Ast,
    Span,
};
use super::{Fail, Fiber};
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::mem::{KBytes, KVec};
use crate::num::{f64_to_js_string, f64_trunc, parse_arith_literal};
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
    /// Evaluates `$((...))` / `$[...]` (with text-level `$var` pre-expansion when needed)
    /// and formats the result with `f64_to_js_string`.
    pub(crate) fn eval_arith_expand(
        &mut self,
        ast: &Ast,
        expr: ArithId,
        raw: Span,
    ) -> Result<KBytes, Fail> {
        let raw_bytes = ast.bytes(raw);
        let val = if needs_text_pre_expand(raw_bytes) {
            let expanded = self.pre_expand_arith_text(raw_bytes)?;
            let (sub_ast, sub_id) = self.parse_arith_scratch(&expanded)?;
            self.eval_arith_core(&sub_ast, sub_id, true)?
        } else {
            self.eval_arith_core(ast, expr, true)?
        };
        let s = f64_to_js_string(val, &self.live)?;
        Ok(s.into_bytes())
    }

    /// Evaluates `(( ... ))` or `for ((;;))` expression (command context).
    pub(crate) fn eval_arith_cmd(&mut self, ast: &Ast, expr: ArithId) -> Result<f64, Fail> {
        self.eval_arith_core(ast, expr, false)
    }

    /// Parses and evaluates a raw arithmetic string (array subscripts, `declare -i`).
    pub(crate) fn eval_arith_str(&mut self, src: &[u8]) -> Result<f64, Fail> {
        if let Some(v) = try_parse_signed_literal(src) {
            return Ok(v);
        }
        let (sub_ast, sub_id) = self.parse_arith_scratch(src)?;
        self.eval_arith_core(&sub_ast, sub_id, false)
    }

    fn parse_arith_scratch(&mut self, src: &[u8]) -> Result<(Ast, ArithId), Fail> {
        let work_cell = self.work.clone();
        let work_cap = self.shell.lim.vals[crate::limits::I_WORK_UNITS];
        let mut charge = |units: u64| -> Result<(), ()> {
            let next = work_cell.get().checked_add(units).ok_or(())?;
            if next > work_cap {
                return Err(());
            }
            work_cell.set(next);
            Ok(())
        };
        match Ast::parse_arith_only(src, &self.scratch, &mut charge) {
            Ok(pair) => Ok(pair),
            Err(super::syntax::Error::Memory(e)) => Err(Fail::Mem(e)),
            Err(super::syntax::Error::Work) => Err(Fail::Work),
            Err(super::syntax::Error::Parser { message, .. } | super::syntax::Error::Lexer { message, .. }) => {
                Err(Fail::Arith(bytes_in(&message, &self.live)?))
            }
        }
    }

    /// Text-level `$var` pre-expansion for `$(( $x * 3 ))`.
    fn pre_expand_arith_text(&mut self, raw: &[u8]) -> Result<KBytes, Fail> {
        let cap = self.shell.lim.vals[I_STRING_LENGTH];
        let mut out = KBytes::with_capacity_in(raw.len(), &self.scratch)?;
        let mut i = 0;
        let mut in_sq = false;
        while i < raw.len() {
            let b = raw[i];
            if in_sq {
                if b == b'\'' {
                    in_sq = false;
                }
                out.try_push(b)?;
                i += 1;
                continue;
            }
            match b {
                b'\'' => {
                    in_sq = true;
                    out.try_push(b)?;
                    i += 1;
                }
                b'\\' if i + 1 < raw.len() => {
                    out.try_push(b)?;
                    out.try_push(raw[i + 1])?;
                    i += 2;
                }
                b'"' => {
                    // Strip unescaped double-quote wrappers while keeping escaped inner chars.
                    i += 1;
                }
                b'$' => match raw.get(i + 1).copied() {
                    Some(b'\'') => {
                        let start = i;
                        i += 2;
                        while i < raw.len() && raw[i] != b'\'' {
                            i += if raw[i] == b'\\' && i + 1 < raw.len() { 2 } else { 1 };
                        }
                        if i < raw.len() {
                            i += 1;
                        }
                        out.try_extend_from_slice(&raw[start..i])?;
                    }
                    Some(b'"') => {
                        let start = i;
                        i += 2;
                        while i < raw.len() && raw[i] != b'"' {
                            i += if raw[i] == b'\\' && i + 1 < raw.len() { 2 } else { 1 };
                        }
                        if i < raw.len() {
                            i += 1;
                        }
                        out.try_extend_from_slice(&raw[start..i])?;
                    }
                    Some(b'{') => {
                        let start = i;
                        i += 2;
                        let mut depth = 1u32;
                        while i < raw.len() && depth > 0 {
                            match raw[i] {
                                b'\\' if i + 1 < raw.len() => i += 2,
                                b'{' => { depth += 1; i += 1; }
                                b'}' => { depth -= 1; i += 1; }
                                _ => i += 1,
                            }
                        }
                        out.try_extend_from_slice(&raw[start..i])?;
                    }
                    Some(b'(') => {
                        let start = i;
                        i += 2;
                        let mut depth = 1u32;
                        while i < raw.len() && depth > 0 {
                            match raw[i] {
                                b'\\' if i + 1 < raw.len() => i += 2,
                                b'(' => { depth += 1; i += 1; }
                                b')' => { depth -= 1; i += 1; }
                                _ => i += 1,
                            }
                        }
                        out.try_extend_from_slice(&raw[start..i])?;
                    }
                    Some(c) if ident_start(c) => {
                        let start = i + 1;
                        let mut end = start + 1;
                        while raw.get(end).is_some_and(|&x| ident_byte(x)) {
                            end += 1;
                        }
                        let name = &raw[start..end];
                        let val = self.read_arith_var_bytes(name, true)?;
                        out.try_extend_from_slice(&val)?;
                        i = end;
                    }
                    Some(b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-' | b'0'..=b'9') => {
                        let name = &raw[i + 1..i + 2];
                        let val = self.read_arith_var_bytes(name, true)?;
                        out.try_extend_from_slice(&val)?;
                        i += 2;
                    }
                    _ => {
                        out.try_push(b'$')?;
                        i += 1;
                    }
                },
                _ => {
                    out.try_push(b)?;
                    i += 1;
                }
            }
            if out.len() as u64 > cap {
                return Err(Fail::StringLength);
            }
        }
        Ok(out)
    }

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

    fn write_arith_scalar(&mut self, name: &[u8], val: f64) -> Result<(), Fail> {
        if self.is_readonly(name) {
            return Err(Fail::Readonly(bytes_in(name, &self.live)?));
        }
        let text = f64_to_js_string(norm_zero(val), &self.live)?;
        if let Some(arr) = self.arrays.arrays.get_mut(name) {
            let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
            match arr {
                ShellArray::Indexed(_) => {
                    arr.set_indexed(0, text.as_str().as_bytes(), false, cap, &self.live)?;
                }
                ShellArray::Assoc(_) => {
                    arr.set_assoc(b"0", text.as_str().as_bytes(), false, cap, &self.live)?;
                }
            }
            return Ok(());
        }
        let exported = self.opts.allexport
            || self.arrays.has_attr(name, VarAttrs::EXPORTED)
            || self.env.get(name).is_some_and(|e| e.exported);
        self.env.set(name, text.as_str().as_bytes(), exported)?;
        Ok(())
    }

    fn resolve_indexed_sub(&self, name: &[u8], raw_idx: f64) -> Result<u64, Fail> {
        let i = f64_trunc(raw_idx) as i64;
        if i >= 0 {
            return Ok(i as u64);
        }
        let max_i = self
            .arrays
            .arrays
            .get(name)
            .and_then(ShellArray::max_index)
            .map(|m| m as i64)
            .or_else(|| self.env.get(name).map(|_| 0));
        if let Some(m) = max_i {
            let resolved = m + 1 + i;
            if resolved >= 0 {
                return Ok(resolved as u64);
            }
        }
        let name_s = core::str::from_utf8(name).unwrap_or("?");
        let msg = fmt_in(&self.live, |w| write!(w, "{name_s}[{i}]: bad array subscript"))?;
        Err(Fail::Arith(msg.into_bytes()))
    }

    fn read_array_elem_bytes(&self, array: &[u8], sub: f64, key: Option<&[u8]>) -> Result<KBytes, Fail> {
        if let Some(k) = key {
            if let Some(arr) = self.arrays.arrays.get(array) {
                if let Some(v) = arr.get_assoc(k) {
                    return Ok(bytes_in(v, &self.scratch)?);
                }
            }
            return Ok(KBytes::new_in(&self.scratch));
        }
        if self.arrays.is_assoc(array) {
            let ks = f64_to_js_string(norm_zero(sub), &self.scratch)?;
            if let Some(v) = self.arrays.arrays.get(array).and_then(|a| a.get_assoc(ks.as_str().as_bytes())) {
                return Ok(bytes_in(v, &self.scratch)?);
            }
            return Ok(KBytes::new_in(&self.scratch));
        }
        let idx = self.resolve_indexed_sub(array, sub)?;
        if let Some(arr) = self.arrays.arrays.get(array) {
            if let Some(v) = arr.get_indexed(idx) {
                return Ok(bytes_in(v, &self.scratch)?);
            }
            return Ok(KBytes::new_in(&self.scratch));
        }
        if idx == 0 {
            if let Some(e) = self.env.get(array) {
                return Ok(bytes_in(&e.value, &self.scratch)?);
            }
        }
        Ok(KBytes::new_in(&self.scratch))
    }

    fn write_array_elem_num(
        &mut self,
        array: &[u8],
        sub: f64,
        key: Option<&[u8]>,
        val: f64,
    ) -> Result<(), Fail> {
        if self.is_readonly(array) {
            return Err(Fail::Readonly(bytes_in(array, &self.live)?));
        }
        let text = f64_to_js_string(norm_zero(val), &self.live)?;
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        if let Some(k) = key {
            if let Some(pos) = self.env.position(array) {
                self.env.remove_at(pos);
            }
            let arr = self.arrays.ensure_assoc(array, &self.live)?;
            arr.set_assoc(k, text.as_str().as_bytes(), false, cap, &self.live)?;
            return Ok(());
        }
        if self.arrays.is_assoc(array) {
            let ks = f64_to_js_string(norm_zero(sub), &self.scratch)?;
            let arr = self.arrays.ensure_assoc(array, &self.live)?;
            arr.set_assoc(ks.as_str().as_bytes(), text.as_str().as_bytes(), false, cap, &self.live)?;
            return Ok(());
        }
        let idx = self.resolve_indexed_sub(array, sub)?;
        if let Some(pos) = self.env.position(array) {
            let (_, prev) = self.env.remove_at(pos);
            let arr = self.arrays.ensure_indexed(array, &self.live)?;
            arr.set_indexed(0, &prev.value, false, cap, &self.live)?;
        }
        let arr = self.arrays.ensure_indexed(array, &self.live)?;
        arr.set_indexed(idx, text.as_str().as_bytes(), false, cap, &self.live)?;
        Ok(())
    }
}
