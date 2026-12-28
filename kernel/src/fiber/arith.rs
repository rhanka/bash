//! Explicit-stack IEEE-754 `f64` / ECMA-262 `ToInt32` arithmetic evaluator
//! for `$((...))`, `$[...]`, `((...))`, `for ((;;))`, and array subscripts.
//! Zero Rust recursion on expression depth or variable indirection.
use super::array::{ShellArray, VarAttrs};
use super::expand::strip_key_quotes;
use super::param::PVal;
use super::syntax::{
    find_matching_bracket, identifier, ident_byte, ident_start, ArithAssignOp, ArithBinOp, ArithExpr, ArithId, ArithUnaryOp, Ast,
    Span,
};
use super::{Fail, Fiber};
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::mem::{KBytes, KVec};
use crate::num::{f64_to_js_text, f64_trunc, parse_arith_literal, MAX_SAFE_INT_F64};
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
        key: Option<usize>,
        value: ArithId,
    },
    AssignApply {
        ast: usize,
        op: ArithAssignOp,
        var: Span,
        has_sub: bool,
        key: Option<usize>,
    },
    ArrayRead { ast: usize, array: Span },
    IncDecSub { ast: usize, array: Span, key: Option<usize>, inc: bool, prefix: bool },
    /// Finishes `name++`/`--name` once the current value is on the value stack.
    IncDecVar { ast: usize, name: Span, inc: bool, prefix: bool },
    /// Finishes a compound assignment once the current value is on the value stack.
    AssignFinish { ast: usize, op: ArithAssignOp, var: Span, key: Option<usize>, keyed: bool, rhs: f64, sub: f64 },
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
        if let ArithExpr::TextWord { word, .. } = ast.arith_nodes[expr.0 as usize] {
            let text = self.eval_scalar(ast, super::param::Src::Word(word), false, false)?;
            return self.eval_arith_text(&text);
        }
        let val = if needs_text_pre_expand(raw_bytes) {
            let expanded = self.pre_expand_arith_text(raw_bytes)?;
            let (sub_ast, sub_id) = self.parse_arith_scratch(&expanded)?;
            self.eval_arith_core(&sub_ast, sub_id, true, false)?
        } else {
            self.eval_arith_core(ast, expr, true, false)?
        };
        let s = f64_to_js_text(val, &self.live)?;
        Ok(s.into_bytes())
    }

    /// Evaluates the expanded text of a `TextWord` arithmetic expansion.
    pub(crate) fn eval_arith_text(&mut self, text: &[u8]) -> Result<KBytes, Fail> {
        let (sub_ast, sub_id) = self.parse_arith_scratch(text)?;
        let val = self.eval_arith_core(&sub_ast, sub_id, true, true)?;
        Ok(f64_to_js_text(val, &self.live)?.into_bytes())
    }

    /// Evaluates the expanded text of a `(( ... ))` command.
    pub(crate) fn eval_arith_cmd_text(&mut self, text: &[u8]) -> Result<f64, Fail> {
        let (sub_ast, sub_id) = self.parse_arith_scratch(text)?;
        self.eval_arith_core(&sub_ast, sub_id, false, true)
    }

    /// Evaluates `(( ... ))` or `for ((;;))` expression (command context).
    pub(crate) fn eval_arith_cmd(&mut self, ast: &Ast, expr: ArithId) -> Result<f64, Fail> {
        if let ArithExpr::TextWord { word, .. } = ast.arith_nodes[expr.0 as usize] {
            let text = self.eval_scalar(ast, super::param::Src::Word(word), false, false)?;
            return self.eval_arith_cmd_text(&text);
        }
        self.eval_arith_core(ast, expr, false, false)
    }

    /// Parses and evaluates a raw arithmetic string (array subscripts, `declare -i`).
    pub(crate) fn eval_arith_str(&mut self, src: &[u8]) -> Result<f64, Fail> {
        if let Some(v) = try_parse_signed_literal(src) {
            return Ok(v);
        }
        let (sub_ast, sub_id) = self.parse_arith_scratch(src)?;
        self.eval_arith_core(&sub_ast, sub_id, false, false)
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
        match { #[cfg(not(feature = "bc2"))] { Ast::parse_arith_only(src, &self.scratch, &mut charge) } #[cfg(feature = "bc2")] { super::bc2::arith_parse::parse(src, &self.scratch, &mut charge) } } {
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
                // The subscript of an associative array is its key: it is read later, as written.
                b'[' if self.arrays.is_assoc(trailing_ident(&out)) => {
                    let end = find_matching_bracket(raw, i).map_or(raw.len(), |e| e + 1);
                    out.try_extend_from_slice(&raw[i..end])?;
                    i = end;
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
            b"RANDOM" | b"SECONDS" => {
                let n = self.dynamic_special(name).unwrap_or(0);
                return Ok(fmt_in(&self.scratch, |w| write!(w, "{n}"))?.into_bytes());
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
        let text = f64_to_js_text(norm_zero(val), &self.live)?;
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
            .or_else(|| self.env.get(name).map(|_| 0));
        if let Some(resolved) = max_i.and_then(|m| super::array::index_from_end(Some(m), i)) {
            return Ok(resolved);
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
            let ks = f64_to_js_text(norm_zero(sub), &self.scratch)?;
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
        let text = f64_to_js_text(norm_zero(val), &self.live)?;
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
            let ks = f64_to_js_text(norm_zero(sub), &self.scratch)?;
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
    /// Schedules the arithmetic text of variable `name` on the task stack (no Rust recursion),
    /// rejecting a cycle back to `name` and indirection deeper than `MAX_INDIRECTION_DEPTH`.
    fn push_arith_indir(
        &mut self,
        tasks: &mut KVec<ArithTask>,
        indirs: &mut KVec<(KBytes, Ast)>,
        name: KBytes,
        raw: &[u8],
    ) -> Result<(), Fail> {
        if indirs.iter().any(|(n, _)| n.as_slice() == name.as_slice()) {
            let ns = core::str::from_utf8(&name).unwrap_or("?");
            let msg = fmt_in(&self.live, |w| write!(w, "arithmetic variable cycle detected at {ns}"))?;
            return Err(Fail::Arith(msg.into_bytes()));
        }
        if indirs.len() >= MAX_INDIRECTION_DEPTH {
            return Err(arith_msg(self, b"maximum variable indirection depth exceeded")?);
        }
        let (sub_ast, sub_id) = self.parse_arith_scratch(raw)?;
        indirs.try_push((name, sub_ast))?;
        tasks.try_push(ArithTask::PopIndir)?;
        tasks.try_push(ArithTask::Eval { ast: indirs.len(), id: sub_id })?;
        Ok(())
    }

    /// The key of `array[raw]` when `array` is associative or the subscript is quoted. `spliced`
    /// text already had its expansions replaced: what is left is the key.
    fn arith_key(&mut self, ast: &Ast, array: Span, index: Option<ArithId>, raw: Option<Span>, spliced: bool) -> Result<Option<KBytes>, Fail> {
        let Some(raw) = raw.filter(|_| index.is_none() || self.arrays.is_assoc(ast.bytes(array))) else { return Ok(None) };
        let raw = ast.bytes(raw);
        Ok(Some(if spliced { bytes_in(strip_key_quotes(raw), &self.live)? } else { self.text_key(raw)? }))
    }

    #[inline(never)]
    fn eval_bin_op(&self, op: ArithBinOp, l: f64, r: f64) -> Result<f64, Fail> {
        Ok(match op {
            ArithBinOp::Add => norm_zero(l + r),
            ArithBinOp::Sub => norm_zero(l - r),
            ArithBinOp::Mul => norm_zero(l * r),
            ArithBinOp::Div => {
                if r == 0.0 {
                    return Err(arith_msg(self, b"division by 0")?);
                }
                norm_zero(f64_trunc(l / r))
            }
            ArithBinOp::Mod => {
                if r == 0.0 {
                    return Err(arith_msg(self, b"division by 0")?);
                }
                norm_zero(l % r)
            }
            ArithBinOp::Pow => {
                if r < 0.0 {
                    return Err(arith_msg(self, b"exponent less than 0")?);
                }
                f64_pow_js(l, r)
            }
            ArithBinOp::Shl => {
                let shift = (to_i32_js(r) as u32) & 0x1f;
                to_i32_js(l).wrapping_shl(shift) as f64
            }
            ArithBinOp::Shr => {
                let shift = (to_i32_js(r) as u32) & 0x1f;
                (to_i32_js(l) >> shift) as f64
            }
            ArithBinOp::BitAnd => (to_i32_js(l) & to_i32_js(r)) as f64,
            ArithBinOp::BitOr => (to_i32_js(l) | to_i32_js(r)) as f64,
            ArithBinOp::BitXor => (to_i32_js(l) ^ to_i32_js(r)) as f64,
            ArithBinOp::Lt => if l < r { 1.0 } else { 0.0 },
            ArithBinOp::Le => if l <= r { 1.0 } else { 0.0 },
            ArithBinOp::Gt => if l > r { 1.0 } else { 0.0 },
            ArithBinOp::Ge => if l >= r { 1.0 } else { 0.0 },
            ArithBinOp::Eq => if l == r { 1.0 } else { 0.0 },
            ArithBinOp::Ne => if l != r { 1.0 } else { 0.0 },
            ArithBinOp::LogAnd | ArithBinOp::LogOr => {
                if r != 0.0 && !r.is_nan() { 1.0 } else { 0.0 }
            }
            ArithBinOp::Comma => r,
        })
    }

    #[inline(never)]
    fn try_eval_simple_arith(&self, ast: &Ast, id: ArithId) -> Option<f64> {
        let (name, binary) = match *ast.arith_nodes.get(id.0 as usize)? {
            ArithExpr::Number(n) => {
                self.charge_work(1).ok()?;
                return Some(n as f64);
            }
            ArithExpr::Var { name, has_dollar: false } => (name, None),
            ArithExpr::Binary {
                op: op @ (ArithBinOp::Add | ArithBinOp::Sub | ArithBinOp::Mul),
                left,
                right,
            } => {
                let ArithExpr::Var { name, has_dollar: false } = *ast.arith_nodes.get(left.0 as usize)? else {
                    return None;
                };
                let ArithExpr::Number(n) = *ast.arith_nodes.get(right.0 as usize)? else {
                    return None;
                };
                (name, Some((op, n)))
            }
            _ => return None,
        };
        let name = ast.bytes(name);
        // Punctuation and positional parameters have their own AST node.
        if matches!(name, b"BASHPID" | b"RANDOM" | b"SECONDS")
            || self.arrays.has_attr(name, VarAttrs::NAMEREF | VarAttrs::INERT_NAMEREF)
            || self.arrays.arrays.get(name).is_some()
        {
            return None;
        }
        let raw = &self.env.get(name)?.value;
        // Bound speculative parsing to the length of a signed safe decimal integer.
        if raw.is_empty() || raw.len() > 17 {
            return None;
        }
        let lhs = try_parse_signed_literal(raw)?;
        if lhs.abs() >= MAX_SAFE_INT_F64 {
            return None;
        }
        let (value, work) = match binary {
            Some((op, rhs)) => (self.eval_bin_op(op, lhs, rhs as f64).ok()?, 5),
            None => (lhs, 1),
        };
        if value.abs() > MAX_SAFE_INT_F64 {
            return None;
        }
        // Binary evaluation pops five tasks. On exhaustion the stack charges them one at a time.
        self.charge_work(work).ok()?;
        Some(value)
    }

    fn eval_arith_core(
        &mut self,
        root_ast: &Ast,
        root_id: ArithId,
        is_expansion_ctx: bool,
        spliced: bool,
    ) -> Result<f64, Fail> {
        if let Some(value) = self.try_eval_simple_arith(root_ast, root_id) {
            return Ok(value);
        }
        let mut tasks: KVec<ArithTask> = KVec::new_in(&self.scratch);
        let mut vals: KVec<f64> = KVec::new_in(&self.scratch);
        // Associative keys, named by tasks.
        let mut keys: KVec<KBytes> = KVec::new_in(&self.scratch);
        let mut indirs: KVec<(KBytes, Ast)> = KVec::new_in(&self.scratch);
        tasks.try_push(ArithTask::Eval { ast: 0, id: root_id })?;

        while let Some(task) = tasks.pop() {
            self.charge_work(1)?;
            match task {
                ArithTask::PopIndir => {
                    indirs.pop();
                }
                ArithTask::Eval { ast: ai, id } => {
                    let node = ast_at(root_ast, &indirs, ai).arith_nodes[id.0 as usize];
                    match node {
                        ArithExpr::Number(n) => vals.try_push(n as f64)?,
                        ArithExpr::NumberOverflow => vals.try_push(crate::num::MAX_SAFE_INT_F64)?,
                        ArithExpr::SingleQuote { content, value } => {
                            if is_expansion_ctx {
                                let c = ast_at(root_ast, &indirs, ai).bytes(content);
                                let cs = core::str::from_utf8(c).unwrap_or("?");
                                let msg = fmt_in(&self.live, |w| {
                                    write!(w, "syntax error: operand expected (error token is \"'{cs}'\")")
                                })?;
                                return Err(Fail::Arith(msg.into_bytes()));
                            }
                            vals.try_push(value as f64)?;
                        }
                        ArithExpr::Group(inner) | ArithExpr::Nested(inner) => {
                            tasks.try_push(ArithTask::Eval { ast: ai, id: inner })?;
                        }
                        ArithExpr::Var { name, .. } => {
                            let name_copy = bytes_in(ast_at(root_ast, &indirs, ai).bytes(name), &self.scratch)?;
                            let raw_val = self.read_arith_var_bytes(&name_copy, true)?;
                            if let Some(v) = try_parse_signed_literal(&raw_val) {
                                vals.try_push(v)?;
                            } else {
                                self.push_arith_indir(&mut tasks, &mut indirs, name_copy, &raw_val)?;
                            }
                        }
                        ArithExpr::SpecialVar { name } => {
                            let name_copy = bytes_in(ast_at(root_ast, &indirs, ai).bytes(name), &self.scratch)?;
                            let raw_val = self.read_arith_var_bytes(&name_copy, true)?;
                            vals.try_push(try_parse_signed_literal(&raw_val).unwrap_or(0.0))?;
                        }
                        ArithExpr::ArrayElement { array, index, string_key } => {
                            let cur = ast_at(root_ast, &indirs, ai);
                            if let Some(key_b) = self.arith_key(cur, array, index, string_key, spliced && ai == 0)? {
                                let arr_b = bytes_in(cur.bytes(array), &self.scratch)?;
                                let raw_val = self.read_array_elem_bytes(&arr_b, 0.0, Some(&key_b))?;
                                vals.try_push(try_parse_signed_literal(&raw_val).unwrap_or(0.0))?;
                            } else if let Some(idx_id) = index {
                                tasks.try_push(ArithTask::ArrayRead { ast: ai, array })?;
                                tasks.try_push(ArithTask::Eval { ast: ai, id: idx_id })?;
                            } else {
                                let arr_s = core::str::from_utf8(ast_at(root_ast, &indirs, ai).bytes(array)).unwrap_or("?");
                                let msg = fmt_in(&self.live, |w| write!(w, "{arr_s}[]: bad array subscript"))?;
                                return Err(Fail::Arith(msg.into_bytes()));
                            }
                        }
                        ArithExpr::Unary { op, operand, prefix } => {
                            if matches!(op, ArithUnaryOp::Inc | ArithUnaryOp::Dec) {
                                let inc = op == ArithUnaryOp::Inc;
                                let mut target_id = operand;
                                while let ArithExpr::Group(inner) =
                                    ast_at(root_ast, &indirs, ai).arith_nodes[target_id.0 as usize]
                                {
                                    target_id = inner;
                                }
                                match ast_at(root_ast, &indirs, ai).arith_nodes[target_id.0 as usize] {
                                    ArithExpr::Var { name, has_dollar: false } => {
                                        let name_b = bytes_in(ast_at(root_ast, &indirs, ai).bytes(name), &self.scratch)?;
                                        let raw_val = self.read_arith_var_bytes(&name_b, false)?;
                                        tasks.try_push(ArithTask::IncDecVar { ast: ai, name, inc, prefix })?;
                                        match try_parse_signed_literal(&raw_val) {
                                            Some(v) => vals.try_push(v)?,
                                            None => self.push_arith_indir(&mut tasks, &mut indirs, name_b, &raw_val)?,
                                        }
                                    }
                                    ArithExpr::ArrayElement { array, index, string_key }
                                        if index.is_some() || self.arrays.is_assoc(ast_at(root_ast, &indirs, ai).bytes(array)) =>
                                    {
                                        let key = self.arith_key(ast_at(root_ast, &indirs, ai), array, index, string_key, spliced && ai == 0)?;
                                        let key = keep_key(&mut keys, key)?;
                                        let index = index.filter(|_| key.is_none());
                                        tasks.try_push(ArithTask::IncDecSub { ast: ai, array, key, inc, prefix })?;
                                        if let Some(id) = index {
                                            tasks.try_push(ArithTask::Eval { ast: ai, id })?;
                                        }
                                    }
                                    _ => {
                                        return Err(arith_msg(self, b"attempted assignment to non-variable")?);
                                    }
                                }
                            } else {
                                tasks.try_push(ArithTask::Unary { op })?;
                                tasks.try_push(ArithTask::Eval { ast: ai, id: operand })?;
                            }
                        }
                        ArithExpr::Binary { op, left, right } => {
                            tasks.try_push(ArithTask::BinaryRhs { ast: ai, op, right })?;
                            tasks.try_push(ArithTask::Eval { ast: ai, id: left })?;
                        }
                        ArithExpr::Ternary { cond, consequent, alternate } => {
                            tasks.try_push(ArithTask::Ternary { ast: ai, consequent, alternate })?;
                            tasks.try_push(ArithTask::Eval { ast: ai, id: cond })?;
                        }
                        ArithExpr::Assign { op, var, subscript, string_key, value } => {
                            let key = self.arith_key(ast_at(root_ast, &indirs, ai), var, subscript, string_key, spliced && ai == 0)?;
                            let key = keep_key(&mut keys, key)?;
                            if let Some(sub_id) = subscript.filter(|_| key.is_none()) {
                                tasks.try_push(ArithTask::AssignRhs {
                                    ast: ai,
                                    op,
                                    var,
                                    has_sub: true,
                                    key,
                                    value,
                                })?;
                                tasks.try_push(ArithTask::Eval { ast: ai, id: sub_id })?;
                            } else {
                                tasks.try_push(ArithTask::AssignApply {
                                    ast: ai,
                                    op,
                                    var,
                                    has_sub: false,
                                    key,
                                })?;
                                tasks.try_push(ArithTask::Eval { ast: ai, id: value })?;
                            }
                        }
                        ArithExpr::DynamicBase { base_expr, value } => {
                            let be = bytes_in(ast_at(root_ast, &indirs, ai).bytes(base_expr), &self.scratch)?;
                            let v_slice = bytes_in(ast_at(root_ast, &indirs, ai).bytes(value), &self.scratch)?;
                            let base_val = self.read_arith_var_bytes(&be, false)?;
                            let mut combined = KBytes::new_in(&self.scratch);
                            combined.try_extend_from_slice(trim_ascii(&base_val))?;
                            combined.try_push(b'#')?;
                            combined.try_extend_from_slice(&v_slice)?;
                            let n = parse_arith_literal(&combined)
                                .map_err(|_| Fail::Arith(bytes_in(b"value too great for base", &self.live).unwrap_or_else(|_| KBytes::new_in(&self.live))))?;
                            vals.try_push(n)?;
                        }
                        ArithExpr::DynamicNumber { prefix, suffix } => {
                            let p = bytes_in(ast_at(root_ast, &indirs, ai).bytes(prefix), &self.scratch)?;
                            let s = bytes_in(ast_at(root_ast, &indirs, ai).bytes(suffix), &self.scratch)?;
                            let exp_s = self.pre_expand_arith_text(&s)?;
                            let mut combined = KBytes::with_capacity_in(p.len() + exp_s.len(), &self.scratch)?;
                            combined.try_extend_from_slice(&p)?;
                            combined.try_extend_from_slice(&exp_s)?;
                            let n = parse_arith_literal(&combined)
                                .map_err(|_| Fail::Arith(bytes_in(b"value too great for base", &self.live).unwrap_or_else(|_| KBytes::new_in(&self.live))))?;
                            vals.try_push(n)?;
                        }
                        ArithExpr::Concat(span) => {
                            let mut combined = KBytes::new_in(&self.scratch);
                            let count = span.len();
                            for idx in 0..count {
                                let item_id = ast_at(root_ast, &indirs, ai).arith_lists[span.start as usize + idx];
                                match ast_at(root_ast, &indirs, ai).arith_nodes[item_id.0 as usize] {
                                    ArithExpr::Var { name, has_dollar: true }
                                    | ArithExpr::SpecialVar { name } => {
                                        let nb = bytes_in(ast_at(root_ast, &indirs, ai).bytes(name), &self.scratch)?;
                                        let v = self.read_arith_var_bytes(&nb, false)?;
                                        combined.try_extend_from_slice(&v)?;
                                    }
                                    ArithExpr::Var { name, has_dollar: false } => {
                                        combined.try_extend_from_slice(ast_at(root_ast, &indirs, ai).bytes(name))?;
                                    }
                                    ArithExpr::Number(n) => {
                                        let ns = fmt_in(&self.scratch, |w| write!(w, "{n}"))?;
                                        combined.try_extend_from_slice(ns.as_str().as_bytes())?;
                                    }
                                    _ => {}
                                }
                            }
                            let n = try_parse_signed_literal(&combined)
                                .unwrap_or_else(|| {
                                    let v = self.read_arith_var_bytes(&combined, false).ok();
                                    v.and_then(|b| try_parse_signed_literal(&b)).unwrap_or(0.0)
                                });
                            vals.try_push(n)?;
                        }
                        ArithExpr::NumberSubscript { number, error_token } => {
                            let cur_ast = ast_at(root_ast, &indirs, ai);
                            let n = core::str::from_utf8(cur_ast.bytes(number)).unwrap_or("?");
                            let tok = core::str::from_utf8(cur_ast.bytes(error_token)).unwrap_or("?");
                            let msg = fmt_in(&self.live, |w| {
                                write!(w, "{n}{tok}: syntax error: invalid arithmetic operator (error token is \"{tok}\")")
                            })?;
                            return Err(Fail::Arith(msg.into_bytes()));
                        }
                        ArithExpr::DoubleSubscript { array, .. } => {
                            let a = core::str::from_utf8(ast_at(root_ast, &indirs, ai).bytes(array)).unwrap_or("?");
                            let msg = fmt_in(&self.live, |w| write!(w, "{a}: double subscript"))?;
                            return Err(Fail::Arith(msg.into_bytes()));
                        }
                        ArithExpr::SyntaxError { message, error_token } => {
                            let cur_ast = ast_at(root_ast, &indirs, ai);
                            let msg_b = cur_ast.bytes(message);
                            let tok_b = cur_ast.bytes(error_token);
                            if msg_b == b"value too great for base" {
                                return Err(arith_msg(self, msg_b)?);
                            }
                            let ms = core::str::from_utf8(msg_b).unwrap_or("syntax error");
                            let ts = core::str::from_utf8(tok_b).unwrap_or("");
                            let out = if !ts.is_empty() && !msg_b.starts_with(b"syntax error") {
                                fmt_in(&self.live, |w| {
                                    write!(w, "syntax error: {ms} (error token is \"{ts}\")")
                                })?
                            } else if !ts.is_empty() {
                                fmt_in(&self.live, |w| write!(w, "{ms} (error token is \"{ts}\")"))?
                            } else {
                                fmt_in(&self.live, |w| write!(w, "{ms}"))?
                            };
                            return Err(Fail::Arith(out.into_bytes()));
                        }
                        ArithExpr::TextWord { .. } => {
                            return Err(Fail::Unsupported("arithmetic: expansion not supported in this context"));
                        }
                        ArithExpr::CommandSubst { .. } => {
                            return Err(Fail::Unsupported("arithmetic: command substitution is not supported"));
                        }
                        ArithExpr::BracedExp(span) => {
                            // `${name}` and `${name[i]}` read like the bare operand, and `${#name}` /
                            // `${#name[@]}` push the length; other operators fail closed.
                            let text = bytes_in(ast_at(root_ast, &indirs, ai).bytes(span), &self.scratch)?;
                            let (base, sub) = match text.iter().position(|&c| c == b'[') {
                                Some(i) if text.ends_with(b"]") => (&text[..i], Some(&text[i + 1..text.len() - 1])),
                                _ => (&text[..], None),
                            };
                            let special = |n: &[u8]| n.len() == 1 && b"@*#?$!-".contains(&n[0]) || (!n.is_empty() && n.iter().all(u8::is_ascii_digit));
                            if let Some(name) = base.strip_prefix(b"#").filter(|n| identifier(n) || special(n) && sub.is_none()) {
                                if sub.is_some_and(|s| s != b"@" && s != b"*") {
                                    return Err(Fail::Unsupported("arithmetic: ${#name[index]} is not supported"));
                                }
                                let len = match self.param_length(if sub.is_some() { &text[1..] } else { name })? {
                                    PVal::Str(len) => try_parse_signed_literal(&len).unwrap_or(0.0),
                                    PVal::List(..) => 0.0,
                                };
                                vals.try_push(len)?;
                            } else if sub.is_none() && (identifier(base) || special(base)) {
                                let raw_val = self.read_arith_var_bytes(base, true)?;
                                match try_parse_signed_literal(&raw_val) {
                                    Some(v) => vals.try_push(v)?,
                                    None if special(base) => vals.try_push(0.0)?,
                                    None => self.push_arith_indir(&mut tasks, &mut indirs, bytes_in(base, &self.scratch)?, &raw_val)?,
                                }
                            } else if identifier(base) {
                                self.push_arith_indir(&mut tasks, &mut indirs, bytes_in(&text, &self.scratch)?, &text)?;
                            } else {
                                return Err(Fail::Unsupported("arithmetic: ${...} with an operator is not supported"));
                            }
                        }
                    }
                }
                ArithTask::Unary { op } => {
                    let v = vals.pop().unwrap_or(0.0);
                    let res = match op {
                        ArithUnaryOp::Pos => v,
                        ArithUnaryOp::Neg => norm_zero(-v),
                        ArithUnaryOp::LogNot => if v == 0.0 || v.is_nan() { 1.0 } else { 0.0 },
                        ArithUnaryOp::BitNot => (!to_i32_js(v)) as f64,
                        ArithUnaryOp::Inc | ArithUnaryOp::Dec => v,
                    };
                    vals.try_push(res)?;
                }
                ArithTask::BinaryRhs { ast: ai, op, right } => {
                    let l = *vals.last().unwrap_or(&0.0);
                    let truthy = l != 0.0 && !l.is_nan();
                    match op {
                        ArithBinOp::LogAnd => {
                            if truthy {
                                tasks.try_push(ArithTask::BinaryApply { op })?;
                                tasks.try_push(ArithTask::Eval { ast: ai, id: right })?;
                            } else if let Some(top) = vals.last_mut() {
                                *top = 0.0;
                            }
                        }
                        ArithBinOp::LogOr => {
                            if !truthy {
                                tasks.try_push(ArithTask::BinaryApply { op })?;
                                tasks.try_push(ArithTask::Eval { ast: ai, id: right })?;
                            } else if let Some(top) = vals.last_mut() {
                                *top = 1.0;
                            }
                        }
                        _ => {
                            tasks.try_push(ArithTask::BinaryApply { op })?;
                            tasks.try_push(ArithTask::Eval { ast: ai, id: right })?;
                        }
                    }
                }
                ArithTask::BinaryApply { op } => {
                    let r = vals.pop().unwrap_or(0.0);
                    let l = vals.pop().unwrap_or(0.0);
                    vals.try_push(self.eval_bin_op(op, l, r)?)?;
                }
                ArithTask::Ternary { ast: ai, consequent, alternate } => {
                    let c = vals.pop().unwrap_or(0.0);
                    let branch = if c != 0.0 && !c.is_nan() { consequent } else { alternate };
                    tasks.try_push(ArithTask::Eval { ast: ai, id: branch })?;
                }
                ArithTask::AssignRhs { ast: ai, op, var, has_sub, key, value } => {
                    tasks.try_push(ArithTask::AssignApply { ast: ai, op, var, has_sub, key })?;
                    tasks.try_push(ArithTask::Eval { ast: ai, id: value })?;
                }
                ArithTask::AssignApply { ast: ai, op, var, has_sub, key } => {
                    let key_b = kept_key(&keys, key);
                    let rhs = vals.pop().unwrap_or(0.0);
                    let sub = if has_sub { vals.pop().unwrap_or(0.0) } else { 0.0 };
                    // V13 (Owner Q3): /= 0 and %= 0 raise "division by 0" without mutating target.
                    if matches!(op, ArithAssignOp::Div | ArithAssignOp::Mod) && rhs == 0.0 {
                        return Err(arith_msg(self, b"division by 0")?);
                    }
                    let var_b = bytes_in(ast_at(root_ast, &indirs, ai).bytes(var), &self.scratch)?;
                    let keyed = has_sub || key_b.is_some();
                    if op != ArithAssignOp::Assign {
                        let cur_raw = if keyed {
                            self.read_array_elem_bytes(&var_b, sub, key_b)?
                        } else {
                            self.read_arith_var_bytes(&var_b, false)?
                        };
                        tasks.try_push(ArithTask::AssignFinish { ast: ai, op, var, key, keyed, rhs, sub })?;
                        match try_parse_signed_literal(&cur_raw) {
                            Some(v) => vals.try_push(v)?,
                            None => self.push_arith_indir(&mut tasks, &mut indirs, var_b, &cur_raw)?,
                        }
                        continue;
                    }
                    let new_val = norm_zero(rhs);
                    if keyed {
                        self.write_array_elem_num(&var_b, sub, key_b, new_val)?;
                    } else {
                        self.write_arith_scalar(&var_b, new_val)?;
                    }
                    vals.try_push(new_val)?;
                }
                ArithTask::AssignFinish { ast: ai, op, var, key, keyed, rhs, sub } => {
                    let key_b = kept_key(&keys, key);
                    let cur = vals.pop().unwrap_or(0.0);
                    let var_b = bytes_in(ast_at(root_ast, &indirs, ai).bytes(var), &self.scratch)?;
                    let new_val = {
                        match op {
                            ArithAssignOp::Add => norm_zero(cur + rhs),
                            ArithAssignOp::Sub => norm_zero(cur - rhs),
                            ArithAssignOp::Mul => norm_zero(cur * rhs),
                            ArithAssignOp::Div => norm_zero(f64_trunc(cur / rhs)),
                            ArithAssignOp::Mod => norm_zero(cur % rhs),
                            ArithAssignOp::Shl => to_i32_js(cur).wrapping_shl((to_i32_js(rhs) as u32) & 0x1f) as f64,
                            ArithAssignOp::Shr => (to_i32_js(cur) >> ((to_i32_js(rhs) as u32) & 0x1f)) as f64,
                            ArithAssignOp::BitAnd => (to_i32_js(cur) & to_i32_js(rhs)) as f64,
                            ArithAssignOp::BitOr => (to_i32_js(cur) | to_i32_js(rhs)) as f64,
                            ArithAssignOp::BitXor => (to_i32_js(cur) ^ to_i32_js(rhs)) as f64,
                            ArithAssignOp::Assign => rhs,
                        }
                    };
                    if keyed {
                        self.write_array_elem_num(&var_b, sub, key_b, new_val)?;
                    } else {
                        self.write_arith_scalar(&var_b, new_val)?;
                    }
                    vals.try_push(new_val)?;
                }
                ArithTask::IncDecVar { ast: ai, name, inc, prefix } => {
                    let cur = vals.pop().unwrap_or(0.0);
                    let name_b = bytes_in(ast_at(root_ast, &indirs, ai).bytes(name), &self.scratch)?;
                    let next = if inc { cur + 1.0 } else { cur - 1.0 };
                    self.write_arith_scalar(&name_b, next)?;
                    vals.try_push(if prefix { next } else { cur })?;
                }
                ArithTask::ArrayRead { ast: ai, array } => {
                    let sub = vals.pop().unwrap_or(0.0);
                    let arr_b = bytes_in(ast_at(root_ast, &indirs, ai).bytes(array), &self.scratch)?;
                    let raw_val = self.read_array_elem_bytes(&arr_b, sub, None)?;
                    vals.try_push(try_parse_signed_literal(&raw_val).unwrap_or(0.0))?;
                }
                ArithTask::IncDecSub { ast: ai, array, key, inc, prefix } => {
                    let key = kept_key(&keys, key);
                    let sub = if key.is_none() { vals.pop().unwrap_or(0.0) } else { 0.0 };
                    let arr_b = bytes_in(ast_at(root_ast, &indirs, ai).bytes(array), &self.scratch)?;
                    let raw_val = self.read_array_elem_bytes(&arr_b, sub, key)?;
                    let cur = try_parse_signed_literal(&raw_val).unwrap_or(0.0);
                    let next = if inc { cur + 1.0 } else { cur - 1.0 };
                    self.write_array_elem_num(&arr_b, sub, key, next)?;
                    vals.try_push(if prefix { next } else { cur })?;
                }
            }
        }
        Ok(norm_zero(vals.pop().unwrap_or(0.0)))
    }
}

/// Moves `key` to `keys` and returns its place there.
fn keep_key(keys: &mut KVec<KBytes>, key: Option<KBytes>) -> Result<Option<usize>, Fail> {
    let Some(key) = key else { return Ok(None) };
    keys.try_push(key)?;
    Ok(Some(keys.len() - 1))
}

fn kept_key(keys: &KVec<KBytes>, key: Option<usize>) -> Option<&[u8]> {
    keys.get(key?).map(|k| k.as_slice())
}

/// The identifier that ends `text` (empty: none).
fn trailing_ident(text: &[u8]) -> &[u8] {
    &text[text.iter().rposition(|&c| !ident_byte(c)).map_or(0, |p| p + 1)..]
}

fn ast_at<'a>(root: &'a Ast, indirs: &'a KVec<(KBytes, Ast)>, idx: usize) -> &'a Ast {
    if idx == 0 { root } else { &indirs[idx - 1].1 }
}

/// True when `raw` contains an unbraced `$ident`, `$0..$9`, or special `$` parameter
/// outside `'...'`, `$'...'`, `$"..."`, `${...}`, and `$(...)`.
fn needs_text_pre_expand(raw: &[u8]) -> bool {
    let mut i = 0;
    let mut in_sq = false;
    while i < raw.len() {
        let b = raw[i];
        if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' => { in_sq = true; i += 1; }
            b'\\' if i + 1 < raw.len() => i += 2,
            b'$' => match raw.get(i + 1).copied() {
                Some(b'\'') => {
                    i += 2;
                    while i < raw.len() && raw[i] != b'\'' {
                        i += if raw[i] == b'\\' && i + 1 < raw.len() { 2 } else { 1 };
                    }
                    if i < raw.len() { i += 1; }
                }
                Some(b'"') => {
                    i += 2;
                    while i < raw.len() && raw[i] != b'"' {
                        i += if raw[i] == b'\\' && i + 1 < raw.len() { 2 } else { 1 };
                    }
                    if i < raw.len() { i += 1; }
                }
                Some(b'{') => {
                    i += 2;
                    let mut d = 1u32;
                    while i < raw.len() && d > 0 {
                        match raw[i] {
                            b'\\' if i + 1 < raw.len() => i += 2,
                            b'{' => { d += 1; i += 1; }
                            b'}' => { d -= 1; i += 1; }
                            _ => i += 1,
                        }
                    }
                }
                Some(b'(') => {
                    i += 2;
                    let mut d = 1u32;
                    while i < raw.len() && d > 0 {
                        match raw[i] {
                            b'\\' if i + 1 < raw.len() => i += 2,
                            b'(' => { d += 1; i += 1; }
                            b')' => { d -= 1; i += 1; }
                            _ => i += 1,
                        }
                    }
                }
                Some(c) if ident_start(c) => return true,
                Some(b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-' | b'0'..=b'9') => return true,
                _ => i += 1,
            },
            _ => i += 1,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fiber::{Opts, Status, Step};
    use crate::fs::Vfs;
    use crate::mem::{Budget, KRc, LimitId};
    use crate::shell::{Config, Shell};

    const CEIL: u64 = 1 << 30;

    fn run_with_overrides(
        script: &str,
        overrides: &[(&str, u64)],
    ) -> (crate::fiber::ExecResult, std::string::String, std::string::String) {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
        let cfg = Config {
            profile: 0,
            overrides,
            env: &[
                (b"HOME", b"/home/user", true),
                (b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", true),
                (b"BASHOPTS", b"globskipdots", true),
            ],
            ..Config::default()
        };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
        let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
        let res = loop {
            match f.run(200_000) {
                Step::Done(r) => break r,
                Step::OutOfFuel => {}
                Step::Host { .. } => panic!("unexpected host call"),
            }
        };
        let mut out = std::vec::Vec::new();
        f.drain_output(false, 65536, |c| out.extend_from_slice(c));
        let mut err = std::vec::Vec::new();
        f.drain_output(true, 65536, |c| err.extend_from_slice(c));
        (res, std::string::String::from_utf8_lossy(&out).into_owned(), std::string::String::from_utf8_lossy(&err).into_owned())
    }

    fn run(script: &str) -> (crate::fiber::ExecResult, std::string::String, std::string::String) {
        run_with_overrides(script, &[])
    }

    #[test]
    fn to_i32_js_edges() {
        assert_eq!(to_i32_js(0.0), 0);
        assert_eq!(to_i32_js(-0.0), 0);
        assert_eq!(to_i32_js(f64::NAN), 0);
        assert_eq!(to_i32_js(f64::INFINITY), 0);
        assert_eq!(to_i32_js(-1.0), -1);
        assert_eq!(to_i32_js(2_147_483_648.0), i32::MIN);
        assert_eq!(to_i32_js(4_294_967_295.0), -1);
        assert_eq!(to_i32_js(4_294_967_301.0), 5);
        assert_eq!(to_i32_js(-2_147_483_649.0), i32::MAX);
    }

    #[test]
    fn f64_pow_js_edges() {
        assert_eq!(f64_pow_js(2.0, 70.0), 1.1805916207174113e+21);
        assert_eq!(f64_pow_js(5.0, 0.0), 1.0);
        assert_eq!(f64_pow_js(1.0, 99.0), 1.0);
        assert_eq!(f64_pow_js(0.0, 3.0), 0.0);
        assert_eq!(f64_pow_js(3.0, 4.0), 81.0);
    }

    #[test]
    fn arith_f64_div_mod_and_shifts() {
        let (r, out, err) = run("echo $((2**70)) $((1<<31)) $((-1>>1)) $((1<<33)) $((-7/2)) $((-7%2)) $((7/-2)) $((7%-2))");
        assert_eq!(r.exit, 0);
        assert_eq!(err, "");
        assert_eq!(out, "1.1805916207174113e+21 -2147483648 -1 2 -3 -1 -3 1\n");
    }

    #[test]
    fn arith_bases_2_to_64_and_max_safe_int_clamp() {
        let (r, out, err) = run("echo $((0xff)) $((077)) $((2#101101)) $((36#zz)) $((64#@_)) $((9007199254740991)) $((9007199254740992)) $((99999999999999999999)) $((0x20000000000000))");
        assert_eq!(r.exit, 0);
        assert_eq!(err, "");
        assert_eq!(out, "255 63 45 1295 4031 9007199254740991 9007199254740991 9007199254740991 9007199254740991\n");
    }

    #[test]
    fn arith_precedence_and_short_circuit_no_side_effects() {
        let (r, out, _) = run("x=1; echo $(( 0 && (x=9) )) $x $(( 1 || (x=8) )) $x $(( 1 ? 10 : (x=7) )) $x $(( (a=2, b=a+3, b*4) )) $a $b");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "0 1 1 1 10 1 20 2 5\n");
    }

    #[test]
    fn arith_pre_post_inc_dec() {
        let (r, out, _) = run("x=5; echo $((x++)) $((++x)) $((x--)) $((--x)) $x");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "5 7 7 5 5\n");
    }

    #[test]
    fn arith_compound_assign_all_ops() {
        let (r, out, _) = run("x=5; (( x += 3, x *= 2, x -= 4, x &= 15, x |= 16, x ^= 3, x <<= 1, x >>= 1 )); echo $x");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "31\n");
    }

    #[test]
    fn arith_v13_div_mod_assign_zero_preserves_target() {
        let (r, out, err) = run("x=12; (( x /= 0 )); echo c1:$?:$x; (( x %= 0 )); echo c2:$?:$x; echo $(( x /= 0 )); echo e1:$?:$x; echo $(( x %= 0 )); echo e2:$?:$x");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "c1:1:12\nc2:1:12\ne1:1:12\ne2:1:12\n");
        assert_eq!(err, "bash: arithmetic expression: division by 0\nbash: arithmetic expression: division by 0\nbash: division by 0\nbash: division by 0\n");
        assert_eq!(r.env.get(b"x").unwrap().value.as_slice(), b"12");
    }

    #[test]
    fn arith_text_pre_expand_vs_var_indirection() {
        let (r, out, _) = run("x='1 + 2'; a=b; b='3 + 4'; echo $(( $x * 3 )) $(( x * 3 )) $(( a * 2 ))");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "7 9 14\n");
    }

    #[test]
    fn arith_indirection_cycle_and_depth_cap_100() {
        let (_, out, err) = run("a=b; b=a; $((a)); echo $?");
        assert_eq!(out, "1\n");
        assert_eq!(err, "bash: arithmetic variable cycle detected at a\n");
        let mut script = std::string::String::new();
        for i in 0..101 {
            let _ = core::fmt::Write::write_fmt(&mut script, format_args!("v{i}=v{}; ", i + 1));
        }
        script.push_str("v101=1; echo $((v0))");
        let (r2, _, err2) = run(&script);
        assert_eq!(r2.exit, 1);
        assert_eq!(err2, "bash: maximum variable indirection depth exceeded\n");
    }

    #[test]
    fn arith_single_quote_in_expand_vs_cmd_and_dollar_quotes() {
        let (r, out, err) = run("echo $(('a')); echo s1:$?; (( x = '42' )); echo s2:$?:$x; (( y = 'a' )); echo s3:$?:$y; echo $(($'15' + $\"27\"))");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "s1:1\ns2:0:42\ns3:1:0\n15\n");
        assert_eq!(err, "bash: syntax error: operand expected (error token is \"'a'\")\n");
    }

    #[test]
    fn arith_errors_recoverable_and_exact_messages() {
        let (r, out, err) = run("$((08)); echo e1:$?; $((1/0)); echo e2:$?; $((2**-1)); echo e3:$?; $((1 + )); echo e4:$?; $((1[2])); echo e5:$?");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "e1:1\ne2:1\ne3:1\ne4:1\ne5:1\n");
        assert_eq!(err, "bash: value too great for base\nbash: division by 0\nbash: exponent less than 0\nbash: syntax error: operand expected (error token is \"+\")\nbash: 1[2]: syntax error: invalid arithmetic operator (error token is \"[2]\")\n");
    }

    #[test]
    fn arith_command_exit_codes() {
        let (r, out, err) = run("(( 0 )); echo z:$?; (( 5 - 2 )); echo nz:$?; (( 1 + )); echo err:$?");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "z:1\nnz:0\nerr:1\n");
        assert_eq!(err, "bash: arithmetic expression: syntax error: operand expected (error token is \"+\")\n");
    }

    #[test]
    fn c_style_for_continue_and_break() {
        let (r, out, _) = run("s=0; for ((i=1; i<=10; i++)); do if [ \"$i\" = 3 ]; then continue; fi; if [ \"$i\" = 6 ]; then break; fi; (( s += i )); done; echo sum:$s:i:$i");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "sum:12:i:6\n");
    }

    #[test]
    fn c_style_for_max_loop_iterations() {
        let (r, _, err) = run_with_overrides("for ((;;)); do :; done", &[("maxLoopIterations", 5)]);
        assert_eq!(r.exit, 126);
        assert_eq!(r.status, Status::LimitExceeded);
        assert_eq!(r.limit_name.as_deref(), Some("maxLoopIterations"));
        assert!(err.contains("too many iterations (5)"));
    }

    #[test]
    fn arith_array_subscript_read_write_and_incdec() {
        let (r, out, _) = run("a=(10 20 30); (( a[1] += 5, a[2]++ )); echo \"${a[0]}|${a[1]}|${a[2]}\"");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "10|25|31\n");
    }

    #[test]
    fn arith_deep_parens_explicit_stack() {
        let mut script = std::string::String::from("echo $(( ");
        for _ in 0..150 { script.push('('); }
        script.push_str("99");
        for _ in 0..150 { script.push(')'); }
        script.push_str(" ))");
        let (r, out, err) = run(&script);
        assert_eq!(r.exit, 0);
        assert_eq!(err, "");
        assert_eq!(out, "99\n");
    }

    #[test]
    fn arith_dynamic_base_and_concat() {
        let (r, out, _) = run("b=16; x=5; echo $(($b#ff)) $((1$x))");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "255 15\n");
    }

    #[test]
    fn arith_readonly_variable_rejected() {
        let (r, _, err) = run("readonly R=10; (( R = 20 ))");
        assert_eq!(r.exit, 1);
        assert_eq!(err, "bash: R: readonly variable\n");
    }

    #[test]
    fn arith_subshell_isolates_arrays_and_opts() {
        let (r, out, _) = run("a=(one two); ( a[0]=mut; set -f; echo \"${a[0]}|$- \" ); echo \"${a[0]}|$- \"");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "mut|hfBs \none|hBs \n");
    }
    #[test]
    fn arith_self_referential_incdec_and_compound_values_error_cleanly() {
        let (r, out, err) = run("x='x++'; echo $((x++)); echo s1:$?; x='x+=1'; ((x+=1)); echo s2:$?");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "s1:1\ns2:1\n");
        assert_eq!(
            err,
            "bash: arithmetic variable cycle detected at x\nbash: arithmetic expression: arithmetic variable cycle detected at x\n"
        );
        let (_, out, _) = run("y=3; x='y+1'; echo $((x++)) $x; x='y*2'; ((x+=1)); echo $x; a=(5); a[0]='y-1'; ((a[0]*=10)); echo ${a[0]}");
        assert_eq!(out, "4 5\n7\n20\n");
    }

    #[test]
    fn integer_attribute_reports_arithmetic_errors_instead_of_zero() {
        let (r, out, err) = run("declare -i n=4; n=1+; echo st:$? n=$n; a=(1); declare -ai a; a[0]=2+; echo st:$? ${a[0]}");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "st:1 n=4\nst:1 1\n");
        assert_eq!(err, "bash: syntax error: operand expected (error token is \"+\")\n".repeat(2));
    }

    #[test]
    fn array_element_append_respects_max_string_length() {
        for script in ["a=(abcde); a[0]+=fghij; echo no", "declare -A m=([k]=abcde); m[k]+=fghij; echo no", "a=(abcde); a+=([0]+=fghij); echo no"] {
            let (r, out, _) = run_with_overrides(script, &[("maxStringLength", 8)]);
            assert_eq!((r.exit, r.status, out.as_str()), (126, Status::LimitExceeded, ""), "{script}");
            assert_eq!(r.limit_name.as_deref(), Some("maxStringLength"));
        }
        let (r, out, _) = run_with_overrides("a=(abc); a[0]+=defgh; echo ${a[0]}", &[("maxStringLength", 8)]);
        assert_eq!((r.exit, out.as_str()), (0, "abcdefgh\n"));
    }

}
