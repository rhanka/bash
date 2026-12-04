use super::{
    CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome,
};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Ok_, Op};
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
    if matches!(poll, CmdPoll::Yield) {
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
    fn read_file(&mut self, ctx: &CmdCtx<'_>) -> Result<KBytes, Code> {
        let vfs = ctx.vfs();
        if self.path.is_none() {
            self.path = Some(vfs.resolve(ctx.cwd(), &self.args[self.index])?);
        }
        match vfs.op(Op::ReadFile {
            path: self.path.as_deref().expect("resolved path"),
            offset: self.offset,
            len: BYTE_CHUNK as u32,
        })? {
            Ok_::Data(bytes) => Ok(bytes),
            _ => Err(Code::Io),
        }
    }
}

impl CmdFrame for Cat {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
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
            if ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            ctx.charge_work((arg.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
            match self.read_file(ctx) {
                Ok(bytes) => {
                    ctx.stdout(&bytes)?;
                    if bytes.len() == BYTE_CHUNK {
                        self.offset += BYTE_CHUNK as u64;
                        continue;
                    }
                }
                Err(Code::NoSpace) => return Err(MemError::Ceiling.into()),
                Err(_) => {
                    ctx.stderr(b"cat: ")?;
                    ctx.stderr(&self.args[self.index])?;
                    ctx.stderr(b": No such file or directory\n")?;
                    self.failed = true;
                }
            }
            self.index += 1;
            self.path = None;
            self.offset = 0;
        }
        Ok(CmdPoll::Done(i32::from(self.failed)))
    }
}
