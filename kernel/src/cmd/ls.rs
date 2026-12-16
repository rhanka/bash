use super::{CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::io;
use crate::fs::{BatchOk, BatchOp, Code, HostKind, Kind, Ok_, Op};
use crate::limits;
use crate::mem::{KMap, MemError};
use crate::util::bytes_in;
use core::{cmp::Ordering, ops::ControlFlow};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "ls", kind: CommandKind::Standard, flags: &[], start }];

fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let operand = args.pop();
    let spelling = operand.as_deref().unwrap_or(b".");
    io::charge_resolve(ctx, spelling)?;
    let path = match ctx.vfs().resolve(ctx.cwd(), spelling) {
        Ok(path) => path,
        Err(code) => return missing(ctx, spelling, code),
    };
    let mut ls = Ls { operand, path, listing: false, entries: None };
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
    entries: Option<Listing>,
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
        if let Some(entries) = &mut self.entries {
            return entries.resume(ctx, &self.path, operand);
        }
        loop {
            if outcome.is_none() {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                io::charge_path(ctx, self.path.len())?;
                let op = if self.listing { BatchOp::ReadDir } else { BatchOp::Stat };
                match io::host_op(ctx, &self.path, op) {
                    Ok(Some(req)) => return Ok(CmdPoll::Host(req)),
                    Ok(None) => {}
                    Err(code) => return missing(ctx, operand, code),
                }
            }
            if self.listing {
                if let Some(reply) = outcome {
                    let entries = match mounted_names(ctx, reply)? {
                        Ok(entries) => entries,
                        Err(code) => return missing(ctx, operand, code),
                    };
                    let mut listing = Listing::new(ctx);
                    listing.pending = Some(entries);
                    self.entries = Some(listing);
                }
                let entries = self.entries.get_or_insert_with(|| Listing::new(ctx));
                return entries.resume(ctx, &self.path, operand);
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

#[derive(Eq, PartialEq)]
struct Name(KBytes);

impl Ord for Name {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp_names(&self.0, &other.0)
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct Listing {
    names: KMap<(Name, usize), ()>,
    pending: Option<KVec<KBytes>>,
    next_key: Option<KBytes>,
    next_name: Option<(Name, usize)>,
    work: u64,
}

impl Listing {
    fn new(ctx: &CmdCtx<'_>) -> Self {
        Self {
            names: KMap::new_in(ctx.live_budget()), pending: None, next_key: None,
            next_name: None, work: 0,
        }
    }

    fn resume(&mut self, ctx: &mut CmdCtx<'_>, path: &[u8], operand: &[u8]) -> Result<CmdPoll, Fail> {
        if self.next_name.is_some() {
            return self.print(ctx);
        }
        if let Some(pending) = &mut self.pending {
            while !pending.is_empty() {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                let index = pending.len();
                let name = pending.pop().expect("pending name");
                self.names.try_insert((Name(name), index), ())?;
            }
            self.pending = None;
            return self.print(ctx);
        }
        let entries = limits::index_of("maxTraversalEntries").expect("entry limit");
        let work = limits::index_of("maxTraversalWork").expect("work limit");
        let start = self.next_key.take();
        match ctx.vfs().scan_dir(path, start.as_deref(), false, |key, entry| {
            if ctx.should_yield() {
                self.next_key = Some(bytes_in(key, ctx.live_budget()).map_err(|e| ListError::Execution(e.into()))?);
                return Ok(ControlFlow::Break(()));
            }
            if entry.is_some() && self.names.len() as u64 >= ctx.limits().vals[entries] {
                return Err(ListError::Execution(traversal_limit(entries)));
            }
            if self.work >= ctx.limits().vals[work] {
                return Err(ListError::Execution(traversal_limit(work)));
            }
            self.work += 1;
            ctx.fiber.charge_work(1).map_err(ListError::Execution)?;
            if let Some((name, _)) = entry {
                let passes = u64::from((self.names.len() + 1).ilog2()) + 1;
                ctx.fiber.charge_work((1 + name.len() as u64) * passes).map_err(ListError::Execution)?;
                let name = bytes_in(name, ctx.live_budget()).map_err(|e| ListError::Execution(e.into()))?;
                // Build the output order within the scan's fuel checkpoints.
                self.names.try_insert((Name(name), 0), ()).map_err(|e| ListError::Execution(e.into()))?;
            }
            Ok(ControlFlow::Continue(()))
        }) {
            Ok(()) => {}
            Err(ListError::Fs(code)) => return missing(ctx, operand, code),
            Err(ListError::Execution(fail)) => return Err(fail),
        }
        if self.next_key.is_some() {
            return Ok(CmdPoll::Yield);
        }
        self.print(ctx)
    }

    fn print(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        let start = self.next_name.take();
        for ((name, index), _) in self.names.iter_from(start.as_ref()) {
            if ctx.should_yield() {
                self.next_name = Some((Name(bytes_in(&name.0, ctx.live_budget())?), *index));
                return Ok(CmdPoll::Yield);
            }
            if !name.0.starts_with(b".") {
                ctx.stdout(&name.0)?;
                ctx.stdout(b"\n")?;
            }
        }
        Ok(CmdPoll::Done(0))
    }
}

fn mounted_names(ctx: &mut CmdCtx<'_>, reply: Outcome<'_>) -> Result<Result<KVec<KBytes>, Code>, Fail> {
    let entries = match io::reply(reply) {
        Ok(BatchOk::Entries(entries)) => entries,
        Ok(_) => return Ok(Err(Code::Io)),
        Err(code) => return Ok(Err(code)),
    };
    for name in ["maxTraversalEntries", "maxTraversalWork"] {
        let index = limits::index_of(name).expect("traversal limit");
        if entries.len() as u64 > ctx.limits().vals[index] {
            return Err(traversal_limit(index));
        }
    }
    let mut names = KVec::new_in(ctx.live_budget());
    let passes = u64::from(entries.len().max(1).ilog2()) + 1;
    // The host reply is borrowed for this call. Save owned names with work
    // prepaid for the copy and the resumable ordering pass.
    for i in 0..entries.len() {
        let Some((name, _)) = entries.at(i) else {
            return Ok(Err(Code::Io));
        };
        ctx.charge_work((1 + name.len() as u64) * passes)?;
        names.try_push(bytes_in(name, ctx.live_budget())?)?;
    }
    Ok(Ok(names))
}

fn utf16(name: &[u8]) -> core::str::EncodeUtf16<'_> {
    core::str::from_utf8(name).unwrap_or_default().encode_utf16()
}

/// The §5.1 name order shared with `find`: UTF-16 code units first, then the raw bytes. A name
/// that is not UTF-8 contributes no code unit at all, so it sorts before any valid name.
pub(crate) fn cmp_names(a: &[u8], b: &[u8]) -> Ordering {
    utf16(a).cmp(utf16(b)).then_with(|| a.cmp(b))
}
