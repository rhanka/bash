//! Simple builtins (L6b-2): `shift` plus the `cd` helpers shared with `vm.rs`. Behaviour follows the recorded oracle cases.
use super::*;
use crate::fs::{Ok_, Op};

impl Fiber {
    pub(super) fn dir_exists(&self, resolved: &[u8]) -> bool {
        self.shell.root.stat_normalized(resolved).is_ok_and(|st| st.kind == Kind::Dir)
    }

    pub(super) fn real_path(&self, path: &[u8]) -> Result<KBytes, Fail> {
        match self.shell.root.op(Op::RealPath(path)) {
            Ok(Ok_::Path(p)) => Ok(bytes_in(&p, &self.live)?),
            _ => Ok(bytes_in(path, &self.live)?),
        }
    }

    /// Materialises the stack as `[cwd]` and re-syncs its top after a plain `cd`.
    pub(super) fn dirs_sync_top(&mut self) -> Result<(), Fail> {
        if self.dirs.is_empty() {
            let cwd = bytes_in(&self.cwd, &self.live)?;
            self.dirs.try_push(cwd)?;
        } else if self.dirs[0].as_slice() != self.cwd.as_slice() {
            let cwd = bytes_in(&self.cwd, &self.live)?;
            self.dirs.as_mut_slice()[0] = cwd;
        }
        Ok(())
    }

    /// Moves to `resolved` (an absolute, normalised directory), updating `PWD`/`OLDPWD`.
    pub(super) fn apply_cwd(&mut self, resolved: &[u8], print: bool) -> Result<(), Fail> {
        let old = core::mem::replace(&mut self.cwd, bytes_in(resolved, &self.live)?);
        self.env.set(b"OLDPWD", &old, true)?;
        self.env.set(b"PWD", &self.cwd, true)?;
        self.dirs_sync_top()?;
        if print {
            let out = bytes_in(&self.cwd, &self.scratch)?;
            self.write_out(Chan::Stdout, &out)?;
            self.write_out(Chan::Stdout, b"\n")?;
        }
        self.last_exit = 0;
        Ok(())
    }

    pub(super) fn exec_shift(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let mut n: u64 = 1;
        if let Some(a0) = args.first() {
            let raw = a0.as_slice();
            let mut s = raw;
            while matches!(s.first(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                s = &s[1..];
            }
            while matches!(s.last(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                s = &s[..s.len() - 1];
            }
            let (neg, digs) = match s.first() {
                Some(b'-') => (true, &s[1..]),
                Some(b'+') => (false, &s[1..]),
                _ => (false, s),
            };
            let ndigits = digs.iter().take_while(|b| b.is_ascii_digit()).count();
            if ndigits == 0 {
                return self.diag(&[b"shift: ", raw, b": numeric argument required"], 1);
            }
            let mut v: u64 = 0;
            for &d in &digs[..ndigits] {
                v = v.saturating_mul(10).saturating_add(u64::from(d - b'0'));
            }
            if neg && v > 0 {
                return self.diag(&[b"shift: ", raw, b": numeric argument required"], 1);
            }
            n = v;
        }
        if n > self.params.len() as u64 {
            return self.diag(&[b"shift: shift count out of range"], 1);
        }
        let old = self.params.len();
        if n > 0 {
            let mut next = KVec::with_capacity_in(old - n as usize, &self.live)?;
            for p in self.params[n as usize..].iter() {
                next.try_push(bytes_in(p, &self.live)?)?;
            }
            self.params = next;
        }
        // The reference leaves `$*` stale across `shift` (only `set --` rewrites it).
        self.sync_positional_env(old, false)?;
        self.last_exit = 0;
        Ok(())
    }

}
