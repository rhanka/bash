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

}
