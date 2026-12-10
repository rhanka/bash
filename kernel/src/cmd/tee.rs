use super::support::fs_err;
use super::support::{help, invalid_bundle_opt, unknown_option, wants_help};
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

struct Sink {
    name: KBytes,
    dash: bool,
    alive: bool,
}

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
    Stdout,
    Sinks,
}

enum OpPoll {
    Idle,
    Pending(CmdPoll),
    Ready(Result<VfsReply, Code>),
}

struct Tee {
    sinks: KVec<Sink>,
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

fn scan(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<Result<(bool, KVec<KBytes>), CmdPoll>, Fail> {
    let budget = ctx.live_budget().clone();
    let mut append = false;
    let mut operands = KVec::new_in(&budget);
    let mut options_done = false;
    let mut i = 0usize;
    while let Some(w) = args.get(i).map(KBytes::as_slice) {
        let mut is_operand = true;
        if !options_done && w == b"--" {
            options_done = true;
            is_operand = false;
        } else if !options_done && w.len() > 1 && w.first() == Some(&b'-') {
            is_operand = false;
            if w.starts_with(b"--") {
                match w {
                    b"--append" => append = true,
                    _ => return Ok(Err(unknown_option(ctx, "tee", w)?)),
                }
            } else {
                let mut j = 1usize;
                while let Some(&c) = w.get(j) {
                    match c {
                        b'a' => append = true,
                        _ => return Ok(Err(invalid_bundle_opt(ctx, "tee", w.get(j..).unwrap_or(b""))?)),
                    }
                    j = j.saturating_add(1);
                }
            }
        }
        if is_operand {
            if let Some(slot) = args.get_mut(i) {
                operands.try_push(core::mem::replace(slot, KBytes::new_in(&budget)))?;
            }
        }
        i = i.saturating_add(1);
    }
    Ok(Ok((append, operands)))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if wants_help(&args) {
        return help(ctx, HELP);
    }
    let (append, mut operands) = match scan(ctx, args)? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    let budget = ctx.live_budget().clone();
    let mut sinks = KVec::new_in(&budget);
    let mut oi = 0usize;
    while oi < operands.len() {
        let dash = operands.get(oi).map_or(false, |op| op.as_slice() == b"-");
        let name = match operands.get_mut(oi) {
            Some(slot) => core::mem::replace(slot, KBytes::new_in(&budget)),
            None => break,
        };
        sinks.try_push(Sink { name, dash, alive: dash })?;
        oi = oi.saturating_add(1);
    }
    let mut tee = Tee {
        sinks,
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
        let Some(vfs) = self.in_flight.as_mut() else {
            return Ok(OpPoll::Idle);
        };
        Ok(match vfs.poll(ctx, outcome)? {
            VfsPoll::Pending(poll) => OpPoll::Pending(poll),
            VfsPoll::Ready(reply) => OpPoll::Ready(reply),
        })
    }

    fn diag_at(&mut self, ctx: &mut CmdCtx<'_>, idx: usize, code: Code) -> Result<(), Fail> {
        if let Some(sink) = self.sinks.get(idx) {
            let op = sink.name.as_slice();
            fs_err::diag(ctx, "tee", "write", op, code)?;
        }
        Ok(())
    }

    fn setup_step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        while self.setup_idx < self.sinks.len() {
            let Some(sink) = self.sinks.get(self.setup_idx) else { break };
            if sink.dash {
                self.setup_idx = self.setup_idx.saturating_add(1);
                continue;
            }
            if self.in_flight.is_none() {
                if ctx.should_yield() {
                    return Ok(Some(CmdPoll::Yield));
                }
                ctx.charge_work(1)?;
                let op = match self.setup_stage {
                    SetupStage::Stat => VfsAccess::stat(ctx, sink.name.as_slice(), true),
                    SetupStage::Create => VfsAccess::write_all(ctx, sink.name.as_slice(), b"", self.append, false, None, None),
                }?;
                self.in_flight = Some(op);
            }
            match self.poll_op(ctx, outcome.take())? {
                OpPoll::Idle => {}
                OpPoll::Pending(poll) => return Ok(Some(poll)),
                OpPoll::Ready(reply) => {
                    self.in_flight = None;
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
                                if let Some(s) = self.sinks.get_mut(self.setup_idx) {
                                    s.alive = true;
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
                    self.sink_cursor = 0;
                    if len == 0 {
                        return Ok(CmdPoll::Done(i32::from(self.failed)));
                    }
                    self.stage = Stage::Stdout;
                }
                Stage::Stdout => {
                    let n = self.chunk_len;
                    ctx.stdout(self.chunk.get(..n).unwrap_or(b""))?;
                    self.stage = Stage::Sinks;
                }
                Stage::Sinks => {
                    if self.sink_cursor >= self.sinks.len() {
                        self.chunk_len = 0;
                        self.stage = Stage::Read;
                        continue;
                    }
                    let Some(sink) = self.sinks.get(self.sink_cursor) else {
                        self.chunk_len = 0;
                        self.stage = Stage::Read;
                        continue;
                    };
                    if sink.dash {
                        let n = self.chunk_len;
                        ctx.stdout(self.chunk.get(..n).unwrap_or(b""))?;
                        self.sink_cursor = self.sink_cursor.saturating_add(1);
                        continue;
                    }
                    if !sink.alive {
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
                            let s = self.sinks.get(self.sink_cursor);
                            match s {
                                Some(s) => VfsAccess::write_all(ctx, s.name.as_slice(), data.get(..n).unwrap_or(b""), true, false, None, None),
                                None => VfsAccess::write_all(ctx, b"", b"", true, false, None, None),
                            }
                        }?;
                        self.in_flight = Some(op);
                    }
                    match self.poll_op(ctx, outcome.take())? {
                        OpPoll::Idle => {
                            self.sink_cursor = self.sink_cursor.saturating_add(1);
                        }
                        OpPoll::Pending(poll) => return Ok(poll),
                        OpPoll::Ready(reply) => {
                            self.in_flight = None;
                            match reply {
                                Ok(_) => {
                                    self.sink_cursor = self.sink_cursor.saturating_add(1);
                                }
                                Err(Code::NoSpace) => return Err(fs_err::fail_of(Code::NoSpace)),
                                Err(code) => {
                                    let idx = self.sink_cursor;
                                    self.diag_at(ctx, idx, code)?;
                                    if let Some(s) = self.sinks.get_mut(self.sink_cursor) {
                                        s.alive = false;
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
