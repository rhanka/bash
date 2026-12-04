//! Filesystem I/O shared by resumable standard commands.
use super::{HostReq, Outcome, BYTE_CHUNK};
use crate::cmd::CmdCtx;
use crate::fs::{BatchOk, BatchOp, Code, Ok_, Op};
use crate::mem::{KBytes, KVec};
use crate::util::bytes_in;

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
    ops.try_push(op(bytes_in(relative, budget).map_err(|_| Code::NoSpace)?))
        .map_err(|_| Code::NoSpace)?;
    ctx.fiber.host_fs_batch(id, ops).map(Some)
}

pub(crate) fn reply(outcome: Outcome<'_>) -> Result<BatchOk<'_>, Code> {
    match outcome {
        Outcome::Fs(results) if results.len() == 1 => {
            results.at(0).ok_or(Code::Io)?.map_err(|(code, _)| code)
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
        return match reply(outcome)? {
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
