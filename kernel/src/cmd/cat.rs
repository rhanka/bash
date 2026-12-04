use super::{
    CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome,
};
use crate::fiber::{io, BYTE_CHUNK};
use crate::fs::Code;
use crate::mem::MemError;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "cat",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let mut cat = Cat {
        args,
        index: 0,
        path: None,
        offset: 0,
        failed: false,
    };
    let poll = cat.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(cat, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(crate::kbox_unsize!(frame, dyn CmdFrame));
    }
    Ok(poll)
}

struct Cat {
    args: KVec<KBytes>,
    index: usize,
    path: Option<KBytes>,
    offset: u64,
    failed: bool,
}

impl Cat {
    fn read_file<'a>(
        &mut self,
        ctx: &CmdCtx<'_>,
        outcome: Option<Outcome<'a>>,
    ) -> Result<io::Read<'a>, Code> {
        if self.path.is_none() {
            self.path = Some(ctx.vfs().resolve(ctx.cwd(), &self.args[self.index])?);
        }
        let path = self.path.as_deref().expect("resolved path");
        io::read_file(ctx, path, self.offset, outcome)
    }
}

impl CmdFrame for Cat {
    fn resume(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        if self.args.is_empty() {
            let mut buffer = [0; BYTE_CHUNK];
            while !ctx.stdin().is_empty() {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                ctx.charge_work(1)?;
                let len = ctx.stdin().read_at(0, &mut buffer);
                ctx.stdout(&buffer[..len])?;
                ctx.stdin().drain_front(len, |_| {});
            }
            return Ok(CmdPoll::Done(0));
        }

        while let Some(arg) = self.args.get(self.index) {
            if outcome.is_none() {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                if let Some(path) = &self.path {
                    io::charge_path(ctx, path.len())?;
                } else {
                    io::charge_resolve(ctx, arg)?;
                }
            }
            let read = self.read_file(ctx, outcome.take());
            let bytes = match read {
                Ok(io::Read::Local(ref bytes)) => bytes.as_slice(),
                Ok(io::Read::Mounted(bytes)) => bytes,
                Ok(io::Read::Host(req)) => return Ok(CmdPoll::Host(req)),
                Err(Code::NoSpace) => return Err(MemError::Ceiling.into()),
                Err(_) => {
                    ctx.stderr(b"cat: ")?;
                    ctx.stderr(&self.args[self.index])?;
                    ctx.stderr(b": No such file or directory\n")?;
                    self.failed = true;
                    &[]
                }
            };
            ctx.stdout(bytes)?;
            if bytes.len() == BYTE_CHUNK {
                self.offset += BYTE_CHUNK as u64;
                continue;
            }
            self.index += 1;
            self.path = None;
            self.offset = 0;
        }
        Ok(CmdPoll::Done(i32::from(self.failed)))
    }
}
