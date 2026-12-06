//! Filesystem I/O shared by resumable standard commands.
use super::{Fail, HostReq, Outcome, BYTE_CHUNK};
use crate::cmd::CmdCtx;
use crate::fs::{BatchOk, BatchOp, Code, Ok_, Op};
use crate::mem::{KBytes, KVec};
use crate::util::bytes_in;

pub(crate) fn charge_path(ctx: &mut CmdCtx<'_>, bytes: usize) -> Result<(), Fail> {
    ctx.charge_work((bytes as u64).div_ceil(BYTE_CHUNK as u64).max(1))
}

pub(crate) fn charge_resolve(ctx: &mut CmdCtx<'_>, path: &[u8]) -> Result<(), Fail> {
    let cwd_bytes = if path.starts_with(b"/") { 0 } else { ctx.cwd().len() };
    charge_path(ctx, cwd_bytes + path.len())
}

pub(crate) fn host_op(
    ctx: &CmdCtx<'_>,
    path: &[u8],
    op: impl FnOnce(KBytes) -> BatchOp,
) -> Result<Option<HostReq>, Code> {
    let Some((id, relative)) = ctx.vfs().resolve_host_mount(path) else {
        return Ok(None);
    };
    let budget = ctx.live_budget();
    let mut ops = KVec::new_in(budget);
    let op = op(bytes_in(relative, budget).map_err(|_| Code::NoSpace)?);
    // A stat plus the first range identifies a snapshot read on a host adapter.
    if let BatchOp::ReadFile { path, offset: 0, .. } = &op {
        let path = bytes_in(path, budget).map_err(|_| Code::NoSpace)?;
        ops.try_push(BatchOp::Stat(path)).map_err(|_| Code::NoSpace)?;
    }
    ops.try_push(op).map_err(|_| Code::NoSpace)?;
    ctx.fiber.host_fs_batch(id, ops).map(Some)
}

pub(crate) fn reply(outcome: Outcome<'_>) -> Result<BatchOk<'_>, Code> {
    reply_at(outcome, 0)
}

fn reply_at(outcome: Outcome<'_>, index: usize) -> Result<BatchOk<'_>, Code> {
    match outcome {
        Outcome::Fs(results) if results.len() == index + 1 => {
            results.at(index).ok_or(Code::Io)?.map_err(|(code, _)| code)
        }
        Outcome::Denied => Err(Code::Permission),
        _ => Err(Code::Io),
    }
}

pub(crate) enum Read<'a> {
    Local(KBytes),
    Mounted(&'a [u8]),
    Host(HostReq),
}

pub(crate) fn read_file<'a>(
    ctx: &CmdCtx<'_>,
    path: &[u8],
    offset: u64,
    outcome: Option<Outcome<'a>>,
) -> Result<Read<'a>, Code> {
    if let Some(outcome) = outcome {
        return match reply_at(outcome, usize::from(offset == 0))? {
            BatchOk::Data(bytes) if bytes.len() <= BYTE_CHUNK => Ok(Read::Mounted(bytes)),
            _ => Err(Code::Io),
        };
    }
    let len = BYTE_CHUNK as u32;
    if let Some(req) = host_op(ctx, path, |path| BatchOp::ReadFile { path, offset, len })? {
        return Ok(Read::Host(req));
    }
    match ctx.vfs().op(Op::ReadFile { path, offset, len })? {
        Ok_::Data(bytes) => Ok(Read::Local(bytes)),
        _ => Err(Code::Io),
    }
}

#[inline(never)]
pub(super) fn host_fs_one(fiber: &super::Fiber, mount: u32, op: BatchOp) -> Result<HostReq, Code> {
    let mut ops = KVec::new_in(&fiber.live);
    ops.try_push(op).map_err(|_| Code::NoSpace)?;
    fiber.host_fs_batch(mount, ops)
}

pub(super) fn write_redirect(
    fiber: &super::Fiber, path: &[u8], data: &[u8], offset: Option<u64>, truncate: bool,
) -> Result<Option<HostReq>, Code> {
    if let Some((id, relative)) = fiber.shell.root.resolve_host_mount(path) {
        let op = BatchOp::WriteFile {
            path: bytes_in(relative, &fiber.live).map_err(|_| Code::NoSpace)?,
            data: bytes_in(data, &fiber.live).map_err(|_| Code::NoSpace)?,
            offset, truncate, mode: None, mtime_ms: None,
        };
        return host_fs_one(fiber, id, op).map(Some);
    }
    fiber.shell.root.op(Op::WriteFile {
        path, data, offset, truncate, mode: None, mtime_ms: None,
    }).map(|_| None)
}

pub(super) fn write_reply(outcome: Outcome<'_>) -> Result<(), Code> {
    match reply(outcome)? {
        BatchOk::None => Ok(()),
        _ => Err(Code::Io),
    }
}
