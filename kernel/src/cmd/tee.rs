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

impl CmdFrame for Tee {
    fn resume(&mut self, _ctx: &mut CmdCtx<'_>, _outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        Ok(CmdPoll::Done(0))
    }
}
