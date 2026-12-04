use super::{CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::{io, BYTE_CHUNK};
use crate::fs::{BatchOk, BatchOp, Code, HostKind, Kind, Ok_, Op};
use crate::limits;
use crate::mem::MemError;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "ls", kind: CommandKind::Standard, flags: &[], start }];

fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let operand = args.pop();
    let spelling = operand.as_deref().unwrap_or(b".");
    let path = match ctx.vfs().resolve(ctx.cwd(), spelling) {
        Ok(path) => path,
        Err(code) => return missing(ctx, spelling, code),
    };
    let mut ls = Ls { operand, path, listing: false };
    let poll = ls.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(ls, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(crate::kbox_unsize!(frame, dyn CmdFrame));
    }
    Ok(poll)
}

struct Ls {
    operand: Option<KBytes>,
    path: KBytes,
    listing: bool,
}

fn missing(ctx: &mut CmdCtx<'_>, operand: &[u8], code: Code) -> Result<CmdPoll, Fail> {
    if code == Code::NoSpace {
        return Err(MemError::Ceiling.into());
    }
    ctx.stderr(b"ls: ")?;
    ctx.stderr(operand)?;
    ctx.stderr(b": No such file or directory\n")?;
    Ok(CmdPoll::Done(2))
}

impl CmdFrame for Ls {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let operand = self.operand.as_deref().unwrap_or(b".");
        loop {
            if outcome.is_none() {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                ctx.charge_work((self.path.len() as u64).div_ceil(BYTE_CHUNK as u64))?;
                let op = if self.listing { BatchOp::ReadDir } else { BatchOp::Stat };
                match io::host_op(ctx, &self.path, op) {
                    Ok(Some(req)) => return Ok(CmdPoll::Host(req)),
                    Ok(None) => {}
                    Err(code) => return missing(ctx, operand, code),
                }
            }
            if self.listing {
                return list(ctx, &self.path, operand, outcome);
            }
            let dir = match outcome.take() {
                Some(reply) => io::reply(reply).and_then(|ok| match ok {
                    BatchOk::Info(info) => Ok(matches!(info.kind, HostKind::Directory)),
                    _ => Err(Code::Io),
                }),
                None => {
                    ctx.vfs().op(Op::Stat(&self.path)).map(|ok| matches!(ok, Ok_::Info(info) if info.kind == Kind::Dir))
                }
            };
            match dir {
                Ok(true) => self.listing = true,
                Ok(false) => {
                    ctx.stdout(operand)?;
                    ctx.stdout(b"\n")?;
                    return Ok(CmdPoll::Done(0));
                }
                Err(code) => return missing(ctx, operand, code),
            }
        }
    }
}

enum ListError {
    Fs(Code),
    Execution(Fail),
}

impl From<Code> for ListError {
    fn from(code: Code) -> Self {
        Self::Fs(code)
    }
}

fn traversal_limit(index: usize) -> Fail {
    MemError::Limit(limits::id_of_index(index)).into()
}

fn list(ctx: &mut CmdCtx<'_>, path: &[u8], operand: &[u8], reply: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
    let entries_index = limits::index_of("maxTraversalEntries").expect("entry limit");
    let work_index = limits::index_of("maxTraversalWork").expect("work limit");
    let max_entries = ctx.limits().vals[entries_index];
    let max_work = ctx.limits().vals[work_index];
    let local;
    let mut names = KVec::new_in(ctx.live_budget());
    match reply.map(io::reply) {
        Some(Ok(BatchOk::Entries(entries))) => {
            if entries.len() as u64 > max_entries {
                return Err(traversal_limit(entries_index));
            }
            if entries.len() as u64 > max_work {
                return Err(traversal_limit(work_index));
            }
            for i in 0..entries.len() {
                let Some((name, _)) = entries.at(i) else {
                    return missing(ctx, operand, Code::Io);
                };
                names.try_push(name)?;
            }
        }
        Some(Err(code)) => return missing(ctx, operand, code),
        Some(Ok(_)) => return missing(ctx, operand, Code::Io),
        None => {
            let mut entries = 0;
            let mut work = 0;
            local = match ctx.vfs().read_dir(path, |is_entry| {
                entries += u64::from(is_entry);
                if entries > max_entries {
                    return Err(ListError::Execution(traversal_limit(entries_index)));
                }
                work += 1;
                if work > max_work {
                    return Err(ListError::Execution(traversal_limit(work_index)));
                }
                ctx.fiber.charge_work(1).map_err(ListError::Execution)
            }) {
                Ok(Ok_::Entries(entries)) => entries,
                Ok(_) => return missing(ctx, operand, Code::Io),
                Err(ListError::Fs(code)) => return missing(ctx, operand, code),
                Err(ListError::Execution(fail)) => return Err(fail),
            };
            for (name, _) in local.iter() {
                names.try_push(name.as_slice())?;
            }
        }
    }
    let sort_passes = u64::from(names.len().max(1).ilog2()) + 1;
    let name_work: u64 = names.iter().map(|name| 1 + name.len() as u64).sum();
    ctx.charge_work(name_work * sort_passes)?;
    names.as_mut_slice().sort_unstable_by(|a, b| utf16(a).cmp(utf16(b)));
    for name in names.iter().filter(|name| !name.starts_with(b".")) {
        ctx.stdout(name)?;
        ctx.stdout(b"\n")?;
    }
    Ok(CmdPoll::Done(0))
}

fn utf16(name: &[u8]) -> core::str::EncodeUtf16<'_> {
    core::str::from_utf8(name).unwrap_or_default().encode_utf16()
}
