//! String operators of parameter expansion: pattern removal and replacement, case
//! modification, and the `@` transformations including `@P` prompt escapes (L4-2).
use super::array::{ShellArray, VarAttrs};
use super::param::{split_sub, target, PVal, Target};
use super::syntax::{identifier, utf16_len, CaseDir, RemovalSide, ReplaceAnchor};
use super::{Fail, Fiber};
use crate::glob::{replace_glob, strip_prefix, strip_suffix, CompiledGlob, GlobError, GlobOptions, GlobReplaceMode};
use crate::limits::{I_CALL_DEPTH, I_STRING_LENGTH, I_WORK_UNITS};
use crate::mem::{KBytes, KVec};
use crate::util::bytes_in;

/// Unicode scalar count; each byte of an invalid sequence counts as one.
pub(super) fn char_count(s: &[u8]) -> usize {
    s.utf8_chunks().map(|c| c.valid().chars().count() + c.invalid().len()).sum()
}

/// The bytes of scalars `start..end` (same counting as `char_count`).
pub(super) fn char_slice(s: &[u8], start: usize, end: usize) -> &[u8] {
    let (mut k, mut pos, mut from, mut to) = (0, 0, s.len(), s.len());
    for chunk in s.utf8_chunks() {
        let widths = chunk.valid().chars().map(char::len_utf8).chain(chunk.invalid().iter().map(|_| 1));
        for w in widths {
            if k == start {
                from = pos;
            }
            if k == end {
                to = pos;
            }
            k += 1;
            pos += w;
        }
    }
    if end < k { &s[from.min(to)..to] } else { &s[from..] }
}

fn push_char(out: &mut KBytes, c: char) -> Result<(), Fail> {
    let mut b = [0u8; 4];
    Ok(out.try_extend_from_slice(c.encode_utf8(&mut b).as_bytes())?)
}

impl Fiber {
    fn glob_opts(&self) -> GlobOptions {
        let depth = self.shell.lim.vals[I_CALL_DEPTH].min(u32::MAX as u64) as u32;
        GlobOptions { extglob: self.shopt.extglob, nocase: false, pathname: false, dotglob: true, max_extglob_depth: depth }
    }

    fn glob_work(&self) -> impl FnMut(u64) -> Result<(), ()> + '_ {
        let cap = self.shell.lim.vals[I_WORK_UNITS];
        move |u| {
            let next = self.work.get().checked_add(u).filter(|&n| n <= cap).ok_or(())?;
            self.work.set(next);
            Ok(())
        }
    }

    fn checked(&self, out: KBytes) -> Result<KBytes, Fail> {
        if utf16_len(&out) > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        Ok(out)
    }

    /// Compiles a case-modification pattern; `None` for an invalid one (matches nothing, V10).
    pub(super) fn compile_glob(&self, pat: &[u8]) -> Result<Option<CompiledGlob>, Fail> {
        match CompiledGlob::compile(pat, self.glob_opts(), &self.scratch) {
            Ok(g) => Ok(Some(g)),
            Err(GlobError::Mem(e)) => Err(e.into()),
            Err(_) => Ok(None),
        }
    }

    /// `${v#pat}`, `${v##pat}`, `${v%pat}` and `${v%%pat}`.
    pub(super) fn strip(&mut self, v: &[u8], pat: &[u8], side: RemovalSide, greedy: bool) -> Result<KBytes, Fail> {
        let opts = self.glob_opts();
        let mut work = self.glob_work();
        let r = match side {
            RemovalSide::Prefix => strip_prefix(v, pat, greedy, opts, &self.scratch, &mut work).map(|o| o.map(|e| &v[e..])),
            RemovalSide::Suffix => strip_suffix(v, pat, greedy, opts, &self.scratch, &mut work).map(|o| o.map(|s| &v[..s])),
        };
        let kept = match r {
            Ok(o) => o.unwrap_or(v),
            Err(GlobError::Mem(e)) => return Err(e.into()),
            Err(GlobError::FuelExhausted) => return Err(Fail::Work),
            Err(_) => v,
        };
        Ok(bytes_in(kept, &self.live)?)
    }

    /// `${v/pat/rep}`, `${v//pat/rep}`, `${v/#pat/rep}` and `${v/%pat/rep}`.
    pub(super) fn replace(&mut self, v: &[u8], pat: &[u8], rep: &[u8], all: bool, anchor: Option<ReplaceAnchor>) -> Result<KBytes, Fail> {
        if pat.is_empty() {
            let pieces: [&[u8]; 2] = match anchor {
                Some(ReplaceAnchor::Start) if !all => [rep, v],
                Some(ReplaceAnchor::End) if !all => [v, rep],
                _ => [v, b""],
            };
            return self.checked(self.joined(&pieces)?);
        }
        let mode = match (all, anchor) {
            (true, _) => GlobReplaceMode::All,
            (false, Some(ReplaceAnchor::Start)) => GlobReplaceMode::AnchorHead,
            (false, Some(ReplaceAnchor::End)) => GlobReplaceMode::AnchorTail,
            (false, None) => GlobReplaceMode::First,
        };
        let opts = self.glob_opts();
        let mut work = self.glob_work();
        let out = match replace_glob(v, pat, rep, mode, opts, &self.scratch, &mut work) {
            Ok(out) => bytes_in(&out, &self.live)?,
            Err(GlobError::Mem(e)) => return Err(e.into()),
            Err(GlobError::FuelExhausted) => return Err(Fail::Work),
            Err(_) => bytes_in(v, &self.live)?,
        };
        self.checked(out)
    }

