//! Pathname expansion (L4-3): a segment-by-segment directory walk over the VFS on an explicit
//! frontier (no recursion), with the `shopt` glob options, `GLOBIGNORE` and `maxGlobOperations`.
use super::array::I_GLOB_OPS;
use super::{Fail, Fiber};
use crate::fs::{Kind, Ok_, Op};
use crate::glob::{check_globstar_segments, split_globignore, CompiledGlob, GlobError, GlobOptions};
use crate::limits::{I_ARRAY_ELEMENTS, I_CALL_DEPTH};
use crate::mem::{KBytes, KVec};
use crate::util::bytes_in;

/// `true` when `pat` holds an active (unescaped) glob metacharacter.
pub(super) fn has_glob(pat: &[u8], extglob: bool) -> bool {
    let mut i = 0;
    while i < pat.len() {
        match pat[i] {
            b'\\' => i += 1,
            b'*' | b'?' => return true,
            b'[' => {
                let from = i + 1 + usize::from(matches!(pat.get(i + 1), Some(b'!' | b'^')));
                if pat.get(from + 1..).is_some_and(|rest| rest.contains(&b']')) {
                    return true;
                }
            }
            b'+' | b'@' | b'!' if extglob && pat.get(i + 1) == Some(&b'(') => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

fn unescape(pat: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    let mut i = 0;
    while i < pat.len() {
        if pat[i] == b'\\' && i + 1 < pat.len() {
            i += 1;
        }
        out.try_push(pat[i])?;
        i += 1;
    }
    Ok(())
}

fn join(prefix: &[u8], name: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    out.try_extend_from_slice(prefix)?;
    if !prefix.is_empty() && !prefix.ends_with(b"/") {
        out.try_push(b'/')?;
    }
    Ok(out.try_extend_from_slice(name)?)
}

impl Fiber {
    fn path_opts(&self, dotglob: bool, nocase: bool) -> GlobOptions {
        let depth = self.shell.lim.vals[I_CALL_DEPTH].min(u32::MAX as u64) as u32;
        GlobOptions { extglob: self.shopt.extglob, nocase, pathname: true, dotglob, max_extglob_depth: depth }
    }

    fn glob_match(&self, g: &CompiledGlob, name: &[u8]) -> Result<bool, Fail> {
        let mut work = |u: u64| self.charge_work(u).map_err(|_| ());
        match g.is_match(name, &self.scratch, &mut work) {
            Ok(m) => Ok(m),
            Err(GlobError::Mem(e)) => Err(e.into()),
            Err(GlobError::FuelExhausted) => Err(Fail::Work),
            Err(_) => Ok(false),
        }
    }

    fn glob_tick(&mut self) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_GLOB_OPS];
        self.vm.glob_ops += 1;
        if self.vm.glob_ops > cap {
            return Err(Fail::GlobLimit(cap));
        }
        self.charge_work(1)
    }

    /// Replaces each field `vals[start..]` whose pattern `pats[i]` holds a glob by its sorted
    /// matches, applying `nullglob` / `failglob`.
    pub(super) fn glob_fields(&mut self, vals: &mut KVec<KBytes>, start: usize, pats: &[KBytes]) -> Result<(), Fail> {
        let mut tail = KVec::new_in(&self.live);
        while vals.len() > start {
            tail.try_push(vals.pop().expect("field"))?;
        }
        for (pat, val) in pats.iter().zip(tail.as_mut_slice().iter_mut().rev()) {
            let val = core::mem::replace(val, KBytes::new_in(&self.live));
            if !has_glob(pat, self.shopt.extglob) {
                vals.try_push(val)?;
                continue;
            }
            let before = vals.len();
            self.glob_walk(pat, vals)?;
            if vals.len() == before {
                if self.shopt.failglob {
                    return Err(Fail::Failglob(val));
                }
                if !self.shopt.nullglob {
                    vals.try_push(val)?;
                }
            }
            if vals.len() as u64 > self.shell.lim.vals[I_ARRAY_ELEMENTS] {
                return Err(Fail::Arguments);
            }
        }
        Ok(())
    }

    /// Appends the sorted matches of `pat`. A `**` walk past `maxGlobOperations` matches nothing.
    pub(super) fn glob_walk(&mut self, pat: &[u8], out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let globstar = self.shopt.globstar;
        if globstar && check_globstar_segments(pat).is_err() {
            return Err(Fail::GlobStarsCap);
        }
        let mut segs = KVec::new_in(&self.scratch);
        for seg in pat.split(|&c| c == b'/').filter(|s| !s.is_empty()) {
            segs.try_push(seg)?;
        }
        let deep = globstar && segs.iter().any(|s| *s == b"**");
        let mut found = KVec::new_in(&self.live);
        match self.walk(pat, &segs, &mut found) {
            Err(Fail::GlobLimit(_)) if deep => return Ok(()),
            r => r?,
        }
        self.glob_ignore(&mut found)?;
        found.as_mut_slice().sort_unstable_by(|a, b| a.as_slice().cmp(b.as_slice()));
        for m in found.as_mut_slice() {
            if out.last().is_none_or(|l| l.as_slice() != m.as_slice()) {
                out.try_push(core::mem::replace(m, KBytes::new_in(&self.live)))?;
            }
        }
        Ok(())
    }

}
