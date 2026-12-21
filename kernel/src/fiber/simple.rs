//! Simple builtins (L6b-2): `shift` plus the `cd` helpers shared with `vm.rs`. Behaviour follows the recorded oracle cases.
use super::*;
use crate::cmd::{finish_frame, CmdCtx, CmdFrame, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Ok_, Op};
use core::mem::ManuallyDrop;

struct CdFrame {
    cmd: &'static [u8],
    target: KBytes,
    /// Each entry stores a 1-byte print flag (`b'1'`/`b'0'`) followed by the normalized path,
    /// avoiding a `KVec<(KBytes, bool)>` monomorphization in drop glue.
    cands: KVec<KBytes>,
    idx: usize,
    print: bool,
    physical: bool,
    pushd: bool,
    realpath: bool,
    access: Option<VfsAccess>,
}

pub(super) fn push_cd_cand(budget: &Budget, cands: &mut KVec<KBytes>, path: &[u8], print: bool) -> Result<(), Fail> {
    let mut entry = KBytes::new_in(budget);
    entry.try_push(if print { b'1' } else { b'0' })?;
    entry.try_extend_from_slice(path)?;
    cands.try_push(entry)?;
    Ok(())
}

fn split_cand(entry: &KBytes) -> (bool, &[u8]) {
    match entry.split_first() {
        Some((&flag, path)) => (flag == b'1', path),
        None => (false, b""),
    }
}

impl CdFrame {
    fn step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(mut access) = self.access.take() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => { self.access = Some(access); return Ok(p); }
                    VfsPoll::Ready(reply) => {
                        if self.realpath {
                            let (extra, fallback) = self.cands.get(self.idx).map_or((false, b"".as_slice()), split_cand);
                            let owned;
                            let resolved = match reply {
                                Ok(VfsReply::Path(p)) if !p.is_empty() => { owned = p; owned.as_slice() }
                                _ => fallback,
                            };
                            ctx.fiber.finish_cd(resolved, self.print || extra, self.pushd)?;
                            return Ok(CmdPoll::Done(0));
                        }
                        match reply {
                            Ok(VfsReply::Info(st)) if st.kind == Kind::Dir => {
                                let Some((extra, cand)) = self.cands.get(self.idx).map(split_cand) else {
                                    return Ok(CmdPoll::Done(ctx.fiber.cd_fail(self.cmd, &self.target, false)?));
                                };
                                if self.physical {
                                    self.realpath = true;
                                    self.access = Some(VfsAccess::real_path(ctx, cand)?);
                                    continue;
                                }
                                let resolved = bytes_in(cand, ctx.live_budget())?;
                                let print = self.print || extra;
                                ctx.fiber.finish_cd(&resolved, print, self.pushd)?;
                                return Ok(CmdPoll::Done(0));
                            }
                            Ok(VfsReply::Info(_)) if self.idx.saturating_add(1) == self.cands.len() => {
                                return Ok(CmdPoll::Done(ctx.fiber.cd_fail(self.cmd, &self.target, true)?));
                            }
                            _ => self.idx = self.idx.saturating_add(1),
                        }
                    }
                }
                continue;
            }
            let Some((_, cand)) = self.cands.get(self.idx).map(split_cand) else {
                return Ok(CmdPoll::Done(ctx.fiber.cd_fail(self.cmd, &self.target, false)?));
            };
            if ctx.vfs().resolve_host_mount(cand).is_some() && !ctx.fiber.shell.granted(G_HOST_FS) {
                self.idx = self.idx.saturating_add(1);
                continue;
            }
            self.access = Some(VfsAccess::stat(ctx, cand, true)?);
        }
    }
}

// Keep CdFrame out of R10 drop glue; release runs on completion, error, cancel, and failed boxing.
impl CmdFrame for ManuallyDrop<CdFrame> {
    fn release(&mut self) {
        self.target.release();
        self.cands.release();
        self.access = None;
    }

    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let poll = self.step(ctx, outcome);
        if matches!(poll, Err(_) | Ok(CmdPoll::Done(_))) { self.release(); }
        poll
    }
}

impl Fiber {
    pub(super) fn cd_fail(&mut self, cmd: &[u8], target: &[u8], not_dir: bool) -> Result<i32, Fail> {
        let mut msg = bytes_in(target, &self.scratch)?;
        msg.try_extend_from_slice(if not_dir { b": Not a directory" } else { b": No such file or directory" })?;
        self.last_exit = 1;
        self.write_error(cmd, &msg)?;
        Ok(1)
    }

    fn finish_cd(&mut self, resolved: &[u8], print: bool, pushd: bool) -> Result<(), Fail> {
        if pushd {
            if let Some(d0) = self.dirs.first() {
                let old_top = bytes_in(d0, &self.live)?;
                self.stack_insert(0, old_top)?;
            }
            self.apply_cwd(resolved, false)?;
            return self.print_dirs(false, false, false);
        }
        self.apply_cwd(resolved, print)
    }

    pub(super) fn cd_check(
        &mut self,
        cmd: &'static [u8],
        target: &[u8],
        cands: KVec<KBytes>,
        print: bool,
        physical: bool,
        pushd: bool,
    ) -> Result<Flow, Fail> {
        let mut idx = 0usize;
        while let Some((extra, cand)) = cands.get(idx).map(split_cand) {
            if self.shell.root.resolve_host_mount(cand).is_some() {
                if !self.shell.granted(G_HOST_FS) {
                    idx = idx.saturating_add(1);
                    continue;
                }
                let frame = ManuallyDrop::new(CdFrame {
                    cmd, target: bytes_in(target, &self.live)?, cands, idx,
                    print, physical, pushd, realpath: false, access: None,
                });
                let poll = finish_frame(&mut CmdCtx { fiber: self, xpg_echo: false }, frame)?;
                return Ok(match poll {
                    CmdPoll::Done(code) => { self.last_exit = code; Flow::Next }
                    CmdPoll::Host(req) => Flow::Host(Pending::Kernel, req),
                    _ => Flow::Yield,
                });
            }
            match self.shell.root.stat_normalized(cand) {
                Ok(st) if st.kind == Kind::Dir => {
                    let resolved = if physical { self.real_path(cand)? } else { bytes_in(cand, &self.live)? };
                    self.finish_cd(&resolved, print || extra, pushd)?;
                    return Ok(Flow::Next);
                }
                Ok(_) if idx.saturating_add(1) == cands.len() => {
                    self.cd_fail(cmd, target, true)?;
                    return Ok(Flow::Next);
                }
                _ => idx = idx.saturating_add(1),
            }
        }
        self.cd_fail(cmd, target, false)?;
        Ok(Flow::Next)
    }

    pub(crate) fn real_path(&self, path: &[u8]) -> Result<KBytes, Fail> {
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
            let s = raw.trim_ascii();
            let (neg, digs) = match s.first() {
                Some(b'-') => (true, &s[1..]),
                Some(b'+') => (false, &s[1..]),
                _ => (false, s),
            };
            let ndigits = digs.iter().take_while(|b| b.is_ascii_digit()).count();
            if ndigits == 0 {
                return self.diag(&[b"shift: ", raw, b": numeric argument required"], 1);
            }
            let v = digs[..ndigits].iter().fold(0u64, |v, &d| v.saturating_mul(10).saturating_add(u64::from(d - b'0')));
            if neg && v > 0 {
                return self.diag(&[b"shift: ", raw, b": numeric argument required"], 1);
            }
            n = v;
        }
        if n > self.params.len() as u64 {
            return self.diag(&[b"shift: shift count out of range"], 1);
        }
        let old = self.params.len();
        for _ in 0..n {
            self.params.remove(0);
        }
        // The reference leaves `$*` stale across `shift` (only `set --` rewrites it).
        self.sync_positional_env(old, false)?;
        self.last_exit = 0;
        Ok(())
    }

}
