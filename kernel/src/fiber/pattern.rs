//! Shared GNU-style glob pattern matching for `case` and `[[ == ]]`/`[[ != ]]`
//! (`[!a]` negation, `[]a]` leading `]`, `nocasematch`, `V10` extglob cap).
use super::super::*;
use crate::glob::{CompiledGlob, GlobError, GlobOptions};
use crate::limits::{I_CALL_DEPTH, I_WORK_UNITS};

fn find_colon_close(slice: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i + 1 < slice.len() {
        if slice[i] == b':' && slice[i + 1] == b']' { return Some(i); }
        if slice[i] == b']' || slice[i] == b'[' { return None; }
        i += 1;
    }
    None
}

/// Finds the closing `]` of a GNU bracket expression at `open` (`!` or `^` negation,
/// leading `]` literal; §5.6 item 4, row 3).
fn find_bracket_close_gnu(pat: &[u8], open: usize) -> Option<usize> {
    let mut i = open + 1;
    if matches!(pat.get(i), Some(b'!' | b'^')) { i += 1; }
    let mut first = true;
    while i < pat.len() {
        let c = pat[i];
        if c == b'\\' && i + 1 < pat.len() { first = false; i += 2; continue; }
        if c == b'[' && pat.get(i + 1) == Some(&b':') {
            if let Some(end_rel) = find_colon_close(&pat[i + 2..]) {
                first = false;
                i += 2 + end_rel + 2;
                continue;
            }
        }
        if c == b']' && !first { return Some(i); }
        first = false;
        i += 1;
    }
    None
}

/// Rewrites unescaped GNU `[!...]` to `[^...]` for `kernel::glob` and escapes unclosed `[!`
/// (e.g. `[!]`) so it stays literal (§5.6 item 4, row 3).
#[inline(never)]
pub(super) fn normalize_glob_bang(pat: &[u8], budget: &Budget) -> Result<Option<KBytes>, Fail> {
    if !pat.windows(2).any(|w| w == b"[!") { return Ok(None); }
    let mut out = KBytes::with_capacity_in(pat.len(), budget)?;
    let mut i = 0;
    while i < pat.len() {
        if pat[i] == b'\\' && i + 1 < pat.len() {
            out.try_push(pat[i])?;
            out.try_push(pat[i + 1])?;
            i += 2;
            continue;
        }
        if pat[i] == b'[' {
            if let Some(close) = find_bracket_close_gnu(pat, i) {
                out.try_push(b'[')?;
                if pat.get(i + 1) == Some(&b'!') {
                    out.try_push(b'^')?;
                    out.try_extend_from_slice(&pat[i + 2..=close])?;
                } else {
                    out.try_extend_from_slice(&pat[i + 1..=close])?;
                }
                i = close + 1;
                continue;
            }
            if pat.get(i + 1) == Some(&b'!') { out.try_push(b'\\')?; }
        }
        out.try_push(pat[i])?;
        i += 1;
    }
    Ok(Some(out))
}

impl Fiber {
    /// Matches `subject` against a pre-expanded pattern `pat` with GNU `[!a]`/`[]a]` handling,
    /// `nocasematch`, work accounting, and `V10` extglob depth non-match (§5.6, §5.7.2).
    #[inline(never)]
    pub(super) fn match_glob_pattern(
        &mut self,
        subject: &[u8],
        pat: &[u8],
        extglob: bool,
    ) -> Result<bool, Fail> {
        self.charge_work(1 + (pat.len() / BYTE_CHUNK) as u64)?;
        if !self.shopt.nocasematch && pat.len() < 63 && pat.iter().all(u8::is_ascii_alphanumeric) {
            // One NFA instruction per byte plus Match stays below the 64-step work chunk.
            self.charge_work(1)?;
            return Ok(subject == pat);
        }
        let norm = normalize_glob_bang(pat, &self.scratch)?;
        let eff = norm.as_deref().unwrap_or(pat);
        let depth = self.shell.lim.vals[I_CALL_DEPTH].min(u32::MAX as u64) as u32;
        let opts = GlobOptions { extglob, nocase: self.shopt.nocasematch, pathname: false, dotglob: true, max_extglob_depth: depth };
        let compiled = match CompiledGlob::compile(eff, opts, &self.scratch) {
            Ok(g) => g,
            Err(GlobError::Mem(e)) => return Err(Fail::Mem(e)),
            Err(_) => return Ok(false),
        };
        let cap = self.shell.lim.vals[I_WORK_UNITS];
        let mut work = |u: u64| -> Result<(), ()> {
            let next = self.work.get().checked_add(u).filter(|&n| n <= cap).ok_or(())?;
            self.work.set(next);
            Ok(())
        };
        match compiled.is_match(subject, &self.scratch, &mut work) {
            Ok(v) => Ok(v),
            Err(GlobError::Mem(e)) => Err(Fail::Mem(e)),
            Err(GlobError::FuelExhausted) => Err(Fail::Work),
            Err(_) => Ok(false),
        }
    }
}
