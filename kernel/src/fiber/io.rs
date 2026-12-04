//! Filesystem I/O shared by resumable standard commands.
use super::syntax::{utf16_len, Ast, Span, WordPart};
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

pub(super) struct RedirectWord {
    pub(super) operand: KBytes,
    parts: core::ops::Range<usize>,
    quoted: core::ops::Range<usize>,
    units: u64,
}

impl RedirectWord {
    pub(super) fn new(parts: Span, budget: &crate::mem::Budget) -> Self {
        Self { operand: KBytes::new_in(budget), parts: parts.range(), quoted: 0..0, units: 0 }
    }

    // Each part is charged before it is copied. A folded target fits the pilot word cap.
    pub(super) fn poll(&mut self, fiber: &super::Fiber, ast: &Ast) -> Result<Option<bool>, Fail> {
        while fiber.tick() {
            let Some(i) = self.quoted.next().or_else(|| self.parts.next()) else {
                return Ok(Some(true));
            };
            fiber.charge_work(1)?;
            match ast.parts[i] {
                WordPart::DoubleQuoted(parts) => self.quoted = parts.range(),
                WordPart::Literal(s) | WordPart::SingleQuoted(s) | WordPart::Escaped(s) => {
                    let bytes = ast.bytes(s);
                    if self.operand.len() + bytes.len() > 1024 {
                        return Err(Fail::StringLength);
                    }
                    fiber.charge_work((bytes.len() as u64).div_ceil(BYTE_CHUNK as u64))?;
                    self.units += utf16_len(bytes);
                    if self.units > fiber.shell.lim.vals[super::I_STRING_LENGTH] {
                        return Err(Fail::StringLength);
                    }
                    self.operand.try_extend_from_slice(bytes)?;
                }
                _ => return Ok(Some(false)),
            }
        }
        Ok(None)
    }
}

pub(super) fn write_redirect(
    fiber: &super::Fiber, path: &[u8], data: &[u8], truncate: bool,
) -> Result<Option<HostReq>, Code> {
    let offset = truncate.then_some(0);
    if let Some((id, relative)) = fiber.shell.root.resolve_host_mount(path) {
        let mut ops = KVec::new_in(&fiber.live);
        ops.try_push(BatchOp::WriteFile {
            path: bytes_in(relative, &fiber.live).map_err(|_| Code::NoSpace)?,
            data: bytes_in(data, &fiber.live).map_err(|_| Code::NoSpace)?,
            offset, truncate, mode: None, mtime_ms: None,
        }).map_err(|_| Code::NoSpace)?;
        return fiber.host_fs_batch(id, ops).map(Some);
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
