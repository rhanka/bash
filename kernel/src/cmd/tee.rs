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

struct Sink {
    name: KBytes,
    dash: bool,
    alive: bool,
}

struct Tee {
    sinks: KVec<Sink>,
    append: bool,
    failed: bool,
}

const TEE_LONGS: &[(&[u8], u8)] = &[(b"--append", b'a')];

fn tee_short_bit(c: u8) -> u8 {
    if c == b'a' { 1 } else { 255 }
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if wants_help(&args) {
        return help(ctx, HELP);
    }
    let (mask, mut operands) = match scan_mixed(ctx, "tee", args, TEE_LONGS, tee_short_bit)? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    let append = mask & 1 != 0;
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
    };
    let poll = tee.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(tee, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(frame));
    }
    Ok(poll)
}

impl CmdFrame for Tee {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        Ok(CmdPoll::Done(i32::from(self.failed)))
    }
}
