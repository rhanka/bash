//! Host-suspendable binary file predicates (`-nt`, `-ot`, `-ef`) shared by `[[ ]]` and `test`/`[` (§4.6).
use super::syntax::CondBinOp;
use super::*;
use crate::cmd::{VfsAccess, VfsPoll, VfsReply};
use crate::fs::Stat;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileBinOp { Nt, Ot, Ef }

pub(crate) fn file_bin_op_of(op: CondBinOp) -> Option<FileBinOp> {
    Some(match op {
        CondBinOp::Nt => FileBinOp::Nt,
        CondBinOp::Ot => FileBinOp::Ot,
        CondBinOp::Ef => FileBinOp::Ef,
        _ => return None,
    })
}

enum FileBinStep { Init, StatLhs, StatRhs { lhs: Option<Stat> }, RealLhs, RealRhs { lhs_path: KBytes } }

/// Iterative, host-suspendable evaluator for `-nt`, `-ot`, and `-ef`.
pub(crate) struct FileBinProbe {
    op: FileBinOp,
    lhs: KBytes,
    rhs: KBytes,
    step: FileBinStep,
    access: Option<VfsAccess>,
}

fn valid_path(p: &[u8]) -> bool { !p.is_empty() && !p.contains(&0) }

#[inline(never)]
fn fallback_resolve(ctx: &CmdCtx<'_>, p: &[u8]) -> KBytes {
    ctx.vfs().resolve(ctx.cwd(), p).map_or_else(
        |_| KBytes::new_in(ctx.live_budget()),
        |r| bytes_in(&r, ctx.live_budget()).unwrap_or_else(|_| KBytes::new_in(ctx.live_budget())),
    )
}

impl FileBinProbe {
    #[inline(never)]
    pub(crate) fn new(op: FileBinOp, lhs: KBytes, rhs: KBytes) -> Self {
        Self { op, lhs, rhs, step: FileBinStep::Init, access: None }
    }

    #[inline(never)]
    pub(crate) fn poll_step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<VfsPoll<bool>, Fail> {
        loop {
            if let Some(mut acc) = self.access.take() {
                match acc.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => { self.access = Some(acc); return Ok(VfsPoll::Pending(poll)); }
                    VfsPoll::Ready(res) => match core::mem::replace(&mut self.step, FileBinStep::Init) {
                        FileBinStep::StatLhs => {
                            let lhs = match res { Ok(VfsReply::Info(s)) => Some(s), _ => None };
                            if lhs.is_none() && matches!(self.op, FileBinOp::Nt | FileBinOp::Ef) { return Ok(VfsPoll::Ready(Ok(false))); }
                            if !valid_path(&self.rhs) { return Ok(VfsPoll::Ready(Ok(self.op == FileBinOp::Nt && lhs.is_some()))); }
                            self.step = FileBinStep::StatRhs { lhs };
                            self.access = Some(VfsAccess::stat(ctx, &self.rhs, true)?);
                        }
                        FileBinStep::StatRhs { lhs } => {
                            let rhs = match res { Ok(VfsReply::Info(s)) => Some(s), _ => None };
                            match (self.op, lhs, rhs) {
                                (FileBinOp::Nt, Some(a), Some(b)) => return Ok(VfsPoll::Ready(Ok(a.mtime_ms > b.mtime_ms))),
                                (FileBinOp::Nt, Some(_), None) => return Ok(VfsPoll::Ready(Ok(true))),
                                (FileBinOp::Nt, _, _) => return Ok(VfsPoll::Ready(Ok(false))),
                                (FileBinOp::Ot, Some(a), Some(b)) => return Ok(VfsPoll::Ready(Ok(a.mtime_ms < b.mtime_ms))),
                                (FileBinOp::Ot, None, Some(_)) => return Ok(VfsPoll::Ready(Ok(true))),
                                (FileBinOp::Ot, _, _) => return Ok(VfsPoll::Ready(Ok(false))),
                                (FileBinOp::Ef, Some(a), Some(b)) if a.ino != 0 && b.ino != 0 => {
                                    return Ok(VfsPoll::Ready(Ok(a.dev == b.dev && a.ino == b.ino)));
                                }
                                (FileBinOp::Ef, Some(_), Some(_)) => {
                                    self.step = FileBinStep::RealLhs;
                                    self.access = Some(VfsAccess::real_path(ctx, &self.lhs)?);
                                }
                                (FileBinOp::Ef, _, _) => return Ok(VfsPoll::Ready(Ok(false))),
                            }
                        }
                        FileBinStep::RealLhs => {
                            let lhs_path = match res { Ok(VfsReply::Path(p)) => p, _ => fallback_resolve(ctx, &self.lhs) };
                            self.step = FileBinStep::RealRhs { lhs_path };
                            self.access = Some(VfsAccess::real_path(ctx, &self.rhs)?);
                        }
                        FileBinStep::RealRhs { lhs_path } => {
                            let rhs_path = match res { Ok(VfsReply::Path(p)) => p, _ => fallback_resolve(ctx, &self.rhs) };
                            return Ok(VfsPoll::Ready(Ok(!lhs_path.is_empty() && lhs_path == rhs_path)));
                        }
                        FileBinStep::Init => unreachable!(),
                    },
                }
                continue;
            }
            if !valid_path(&self.lhs) {
                if matches!(self.op, FileBinOp::Nt | FileBinOp::Ef) || !valid_path(&self.rhs) { return Ok(VfsPoll::Ready(Ok(false))); }
                self.step = FileBinStep::StatRhs { lhs: None };
                self.access = Some(VfsAccess::stat(ctx, &self.rhs, true)?);
            } else {
                self.step = FileBinStep::StatLhs;
                self.access = Some(VfsAccess::stat(ctx, &self.lhs, true)?);
            }
        }
    }
}

impl CmdFrame for FileBinProbe {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.poll_step(ctx, outcome)? {
            VfsPoll::Pending(poll) => Ok(poll),
            VfsPoll::Ready(res) => {
                ctx.fiber.vm.pred_reply = Some(res.unwrap_or(false));
                Ok(CmdPoll::Done(ctx.fiber.last_exit))
            }
        }
    }
}
