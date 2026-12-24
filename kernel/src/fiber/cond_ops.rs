//! Binary and variable/option evaluators for `[[ ... ]]` (`cond.rs`, §5.7.2–§5.7.3).
use super::super::array::{index_from_end, ShellArray};
use super::super::expand::{number, BYTE_CHUNK};
use super::super::param::split_sub;
use super::super::predicate::{cmp_utf16_bytes, parse_cond_int_fallback};
use super::super::syntax::CondBinOp;
use super::super::*;
use crate::limits::{I_ARRAY_ELEMENTS, I_WORK_UNITS};
use crate::regex::{CompileLimits, CompiledRegex, MatchError, RegexError, RegexFlags, RegexMode, SyntaxKind};
use core::cmp::Ordering;

impl Fiber {
    /// `-o opt`: true only for active `errexit`/`e`, `nounset`/`u`, `pipefail`, `xtrace`/`x` (§5.7.3).
    pub(crate) fn eval_cond_option(&self, opt: &[u8]) -> bool {
        match opt {
            b"errexit" | b"e" => self.opts.errexit, b"nounset" | b"u" => self.opts.nounset,
            b"pipefail" => self.opts.pipefail, b"xtrace" | b"x" => self.opts.xtrace,
            _ => false,
        }
    }

    /// `-v name` / `-v name[idx]` with array subscript and out-of-range negative subscript
    /// diagnostic (§5.7.3).
    #[inline(never)]
    pub(crate) fn eval_cond_var_set(&mut self, name: &[u8]) -> Result<bool, Fail> {
        let resolved = self.deref_name(name)?;
        if resolved.is_empty() { return Ok(false); }
        if resolved.starts_with(b"PIPESTATUS") && self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        if let Some((base, sub)) = split_sub(&resolved) {
            if let Some(list) = self.call_stack(base)? {
                if sub == b"@" || sub == b"*" { return Ok(!list.is_empty()); }
                let i = crate::num::f64_trunc(self.eval_arith_str(sub)?) as i64;
                if i < 0 {
                    let adj = i.saturating_add(list.len() as i64);
                    if adj < 0 { return self.bad_sub_diag(base); }
                    return Ok((adj as usize) < list.len());
                }
                return Ok((i as usize) < list.len());
            }
            if sub == b"@" || sub == b"*" { return Ok(self.has_var_or_nonempty_array(base)); }
            if self.arrays.is_assoc(base) {
                return Ok(self.has_key(base, sub) || { let key = self.text_key(sub)?; self.has_key(base, &key) });
            }
            let i = crate::num::f64_trunc(self.eval_arith_str(sub)?) as i64;
            let arr = self.arrays.arrays.get(base);
            let u = if i >= 0 { Some(i as u64) } else {
                index_from_end(arr.and_then(ShellArray::max_index).or_else(|| self.env.get(base).map(|_| 0)), i)
            };
            let Some(u) = u else { return self.bad_sub_diag(base); };
            return Ok(match arr { Some(arr) => arr.get_indexed(u).is_some(), None if u == 0 => self.env.get(base).is_some(), None => false });
        }
        if let Some(list) = self.call_stack(&resolved)? { return Ok(!list.is_empty()); }
        if matches!(resolved.as_slice(), b"?" | b"#" | b"@" | b"$" | b"-" | b"BASHPID" | b"RANDOM" | b"SECONDS" | b"PPID" | b"UID" | b"EUID" | b"BASH_VERSION") { return Ok(true); }
        if resolved.as_slice() == b"_" { return Ok(self.last_arg.is_some()); }
        if let Some(n) = crate::util::parse_u64(&resolved) { return Ok(n == 0 || n <= self.params.len() as u64); }
        Ok(self.has_var_or_nonempty_array(&resolved))
    }

    /// True when `key` is set in the associative array `base`. Operands are already expanded, so a
    /// key that exists as written is never read a second time.
    pub(super) fn has_key(&self, base: &[u8], key: &[u8]) -> bool {
        self.arrays.arrays.get(base).is_some_and(|a| a.get_assoc(key).is_some())
    }

    #[inline(never)]
    fn bad_sub_diag(&mut self, base: &[u8]) -> Result<bool, Fail> {
        let line = number(i64::from(self.current_line.max(1)));
        self.diag(&[b"line ", line.bytes(), b": ", base, b": bad array subscript"], 1)?;
        Ok(false)
    }

    fn has_var_or_nonempty_array(&self, name: &[u8]) -> bool {
        match self.arrays.arrays.get(name) {
            Some(ShellArray::Indexed(v)) => !v.is_empty(),
            Some(ShellArray::Assoc(v)) => !v.is_empty(),
            None => self.env.get(name).is_some(),
        }
    }

    #[inline(never)]
    fn eval_cond_arith(&mut self, s: &[u8]) -> Result<i64, Fail> {
        match self.eval_arith_str(s) {
            Ok(v) => Ok(if v.is_nan() { 0 } else { crate::num::f64_trunc(v) as i64 }),
            Err(e) if e.is_limit() => Err(e),
            Err(Fail::Arith(_) | Fail::Nounset(_) | Fail::BadSubstitution(_) | Fail::IndirectUnset(_)) => {
                Ok(parse_cond_int_fallback(s))
            }
            Err(other) => Err(other),
        }
    }

    #[inline(never)]
    pub(super) fn eval_cond_binary(&mut self, op: CondBinOp, l: &[u8], r: &[u8]) -> Result<Option<bool>, Fail> {
        match op {
            CondBinOp::StrEq => Ok(Some(self.match_glob_pattern(l, r, true)?)),
            CondBinOp::StrNe => Ok(Some(!self.match_glob_pattern(l, r, true)?)),
            CondBinOp::StrLt => Ok(Some(cmp_utf16_bytes(l, r) == Ordering::Less)),
            CondBinOp::StrGt => Ok(Some(cmp_utf16_bytes(l, r) == Ordering::Greater)),
            CondBinOp::Eq | CondBinOp::Ne | CondBinOp::Lt | CondBinOp::Le | CondBinOp::Gt | CondBinOp::Ge => {
                let (a, b) = (self.eval_cond_arith(l)?, self.eval_cond_arith(r)?);
                Ok(Some(match op {
                    CondBinOp::Eq => a == b, CondBinOp::Ne => a != b, CondBinOp::Lt => a < b,
                    CondBinOp::Le => a <= b, CondBinOp::Gt => a > b, CondBinOp::Ge => a >= b,
                    _ => false,
                }))
            }
            CondBinOp::RegexMatch => self.eval_cond_regex(l, r),
            CondBinOp::Nt | CondBinOp::Ot | CondBinOp::Ef => unreachable!(),
        }
    }

    #[inline(never)]
    fn clear_rematch(&mut self) {
        if let Some(pos) = self.env.position(b"BASH_REMATCH") { self.env.remove_at(pos); }
        self.arrays.arrays.remove(b"BASH_REMATCH".as_slice());
    }

    /// Evaluates `[[ l =~ r ]]` with ERE (`allow_backrefs: false`), `nocasematch`, work charging,
    /// and `BASH_REMATCH` population under `maxArrayElements` (row 10, §5.7.2).
    #[inline(never)]
    fn eval_cond_regex(&mut self, l: &[u8], r: &[u8]) -> Result<Option<bool>, Fail> {
        self.charge_work(1 + (r.len() / BYTE_CHUNK) as u64)?;
        let flags = RegexFlags { ignore_case: self.shopt.nocasematch, allow_backrefs: false, ..RegexFlags::default() };
        let mut re = match CompiledRegex::compile(r, RegexMode::Extended, flags, CompileLimits::default(), &self.scratch) {
            Ok(re) => re,
            Err(RegexError::Mem(m)) => return Err(Fail::Mem(m)),
            Err(RegexError::Syntax(SyntaxKind::BackrefUnsupported(_) | SyntaxKind::InvalidBackref(_))) => {
                self.diag(&[b"conditional expression: syntax error in regular expression"], 2)?;
                return Ok(None);
            }
            Err(_) => {
                self.clear_rematch();
                return Ok(Some(false));
            }
        };
        self.clear_rematch();
        let cap = self.shell.lim.vals[I_WORK_UNITS];
        let mut work = |u: u64| -> Result<(), ()> {
            let next = self.work.get().checked_add(u).filter(|&n| n <= cap).ok_or(())?;
            self.work.set(next);
            Ok(())
        };
        let caps = match re.captures_at(l, 0, &self.scratch, &mut work) {
            Ok(c) => c,
            Err(MatchError::Mem(e)) => return Err(Fail::Mem(e)),
            Err(_) => return Err(Fail::Work),
        };
        let Some(caps) = caps else { return Ok(Some(false)); };
        let count = 1usize + re.capture_count();
        if count as u64 > self.shell.lim.vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
        let mut elems = KVec::with_capacity_in(count, &self.live)?;
        for i in 0..count {
            let slice = caps.group(i).map_or(b"".as_slice(), |sp| &l[sp.start..sp.end]);
            self.charge_work(1 + (slice.len() / BYTE_CHUNK) as u64)?;
            elems.try_push((i as u64, bytes_in(slice, &self.live)?))?;
        }
        self.arrays.arrays.try_insert(bytes_in(b"BASH_REMATCH", &self.live)?, ShellArray::Indexed(elems))?;
        Ok(Some(true))
    }
}
