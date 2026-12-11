use super::support::fs_err;
use super::cmd_cat::scan_mixed;
use super::support::{help, wants_help};
use super::{
    dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec,
    Outcome, VfsAccess, VfsPoll, VfsReply,
};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "tee",
    kind: CommandKind::Standard,
    flags: &["-a"],
    start,
}];

const HELP: &str = "tee - read from stdin and write to stdout and files\n\nUsage: tee [OPTION]... [FILE]...\n\nOptions:\n  -a, --append     append to the given FILEs, do not overwrite\n      --help       display this help and exit\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Setup,
    Stream,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SetupStage {
    Stat,
    Create,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Read,
    Sinks,
}

enum OpPoll {
    Pending(CmdPoll),
    Ready(Result<VfsReply, Code>),
}

struct Tee {
    names: KVec<KBytes>,
    alive: KVec<u8>,
    append: bool,
    failed: bool,
    phase: Phase,
    setup_idx: usize,
    setup_stage: SetupStage,
    in_flight: Option<VfsAccess>,
    stage: Stage,
    sink_cursor: usize,
    chunk: [u8; BYTE_CHUNK],
    chunk_len: usize,
}

const TEE_LONGS: &[(&[u8], u8)] = &[(b"--append", b'a')];

fn tee_short_bit(c: u8) -> u8 {
    if c == b'a' { 1 } else { 255 }
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if wants_help(&args) {
        return help(ctx, HELP);
    }
    let (mask, operands) = match scan_mixed(ctx, "tee", args, TEE_LONGS, tee_short_bit)? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    let append = mask & 1 != 0;
    let budget = ctx.live_budget().clone();
    let mut alive = KVec::new_in(&budget);
    let mut oi = 0usize;
    while oi < operands.len() {
        let dash = operands.get(oi).map_or(false, |op| op.as_slice() == b"-");
        alive.try_push(dash as u8)?;
        oi = oi.saturating_add(1);
    }
    let mut tee = Tee {
        names: operands,
        alive,
        append,
        failed: false,
        phase: Phase::Setup,
        setup_idx: 0,
        setup_stage: SetupStage::Stat,
        in_flight: None,
        stage: Stage::Read,
        sink_cursor: 0,
        chunk: [0u8; BYTE_CHUNK],
        chunk_len: 0,
    };
    let poll = tee.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(tee, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(frame));
    }
    Ok(poll)
}

impl Tee {
    fn poll_op(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<OpPoll, Fail> {
        let Some(mut vfs) = self.in_flight.take() else {
            return Ok(OpPoll::Ready(Err(Code::Io)));
        };
        Ok(match vfs.poll(ctx, outcome)? {
            VfsPoll::Pending(poll) => {
                self.in_flight = Some(vfs);
                OpPoll::Pending(poll)
            }
            VfsPoll::Ready(reply) => OpPoll::Ready(reply),
        })
    }

    fn diag_at(&mut self, ctx: &mut CmdCtx<'_>, idx: usize, code: Code) -> Result<(), Fail> {
        if let Some(name) = self.names.get(idx) {
            let op = name.as_slice();
            fs_err::diag(ctx, "tee", "write", op, code)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn setup_step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        while self.setup_idx < self.names.len() {
            let Some(name) = self.names.get(self.setup_idx) else { break };
            if name.as_slice() == b"-" {
                self.setup_idx = self.setup_idx.saturating_add(1);
                continue;
            }
            if self.in_flight.is_none() {
                if ctx.should_yield() {
                    return Ok(Some(CmdPoll::Yield));
                }
                ctx.charge_work(1)?;
                let op = match self.setup_stage {
                    SetupStage::Stat => VfsAccess::stat(ctx, name.as_slice(), true),
                    SetupStage::Create => VfsAccess::write_all(ctx, name.as_slice(), b"", self.append, false, None, None),
                }?;
                self.in_flight = Some(op);
            }
            match self.poll_op(ctx, outcome.take())? {
                OpPoll::Pending(poll) => return Ok(Some(poll)),
                OpPoll::Ready(reply) => {
                    match self.setup_stage {
                        SetupStage::Stat => match reply {
                            Ok(VfsReply::Info(stat)) if stat.kind == Kind::Dir => {
                                let idx = self.setup_idx;
                                self.diag_at(ctx, idx, Code::IsDirectory)?;
                                self.failed = true;
                                self.advance_setup();
                            }
                            Ok(_) => self.setup_stage = SetupStage::Create,
                            Err(Code::NoSpace) => return Err(fs_err::fail_of(Code::NoSpace)),
                            Err(_) => self.setup_stage = SetupStage::Create,
                        },
                        SetupStage::Create => match reply {
                            Ok(_) => {
                                if let Some(a) = self.alive.get_mut(self.setup_idx) {
                                    *a = 1;
                                }
                                self.advance_setup();
                            }
                            Err(Code::NoSpace) => return Err(fs_err::fail_of(Code::NoSpace)),
                            Err(code) => {
                                let idx = self.setup_idx;
                                self.diag_at(ctx, idx, code)?;
                                self.failed = true;
                                self.advance_setup();
                            }
                        },
                    }
                }
            }
        }
        self.phase = Phase::Stream;
        Ok(None)
    }

    fn advance_setup(&mut self) {
        self.setup_idx = self.setup_idx.saturating_add(1);
        self.setup_stage = SetupStage::Stat;
    }

    #[inline(never)]
    fn stream_step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            match self.stage {
                Stage::Read => {
                    if ctx.stdin().is_empty() {
                        return Ok(CmdPoll::Done(i32::from(self.failed)));
                    }
                    if ctx.should_yield() {
                        return Ok(CmdPoll::Yield);
                    }
                    ctx.charge_work(1)?;
                    let len = ctx.stdin().read_at(0, &mut self.chunk);
                    ctx.stdin().drain_front(len, |_| {});
                    self.chunk_len = len;
                    if len == 0 {
                        return Ok(CmdPoll::Done(i32::from(self.failed)));
                    }
                    ctx.stdout(self.chunk.get(..len).unwrap_or(b""))?;
                    self.sink_cursor = 0;
                    self.stage = Stage::Sinks;
                }
                Stage::Sinks => {
                    if self.sink_cursor >= self.names.len() {
                        self.chunk_len = 0;
                        self.stage = Stage::Read;
                        continue;
                    }
                    let dash = self.names.get(self.sink_cursor).map_or(false, |name| name.as_slice() == b"-");
                    if dash {
                        let n = self.chunk_len;
                        ctx.stdout(self.chunk.get(..n).unwrap_or(b""))?;
                        self.sink_cursor = self.sink_cursor.saturating_add(1);
                        continue;
                    }
                    if self.alive.get(self.sink_cursor) != Some(&1) {
                        self.sink_cursor = self.sink_cursor.saturating_add(1);
                        continue;
                    }
                    if self.in_flight.is_none() {
                        if ctx.should_yield() {
                            return Ok(CmdPoll::Yield);
                        }
                        ctx.charge_work(1)?;
                        let data = self.chunk;
                        let n = self.chunk_len;
                        let op = {
                            let s = self.names.get(self.sink_cursor);
                            match s {
                                Some(s) => VfsAccess::write_all(ctx, s.as_slice(), data.get(..n).unwrap_or(b""), true, false, None, None),
                                None => VfsAccess::write_all(ctx, b"", b"", true, false, None, None),
                            }
                        }?;
                        self.in_flight = Some(op);
                    }
                    match self.poll_op(ctx, outcome.take())? {
                        OpPoll::Pending(poll) => return Ok(poll),
                        OpPoll::Ready(reply) => {
                            match reply {
                                Ok(_) => {
                                    self.sink_cursor = self.sink_cursor.saturating_add(1);
                                }
                                Err(Code::NoSpace) => return Err(fs_err::fail_of(Code::NoSpace)),
                                Err(code) => {
                                    let idx = self.sink_cursor;
                                    self.diag_at(ctx, idx, code)?;
                                    if let Some(a) = self.alive.get_mut(self.sink_cursor) {
                                        *a = 0;
                                    }
                                    self.failed = true;
                                    self.sink_cursor = self.sink_cursor.saturating_add(1);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

impl CmdFrame for Tee {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.phase == Phase::Setup {
            match self.setup_step(ctx, outcome.take())? {
                Some(poll) => return Ok(poll),
                None => {}
            }
        }
        self.stream_step(ctx, outcome)
    }
}
