// Checksum commands over the L8b digests (spec L9c-hash).
use super::support::{self, hashsum_check::Check, hashsum_data::Data, Dash, Inputs};
use super::{
    finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec, Outcome,
};
use crate::hash::HashAlg;
use crate::mem::TryClone;
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[
    CommandSpec { name: "md5sum", kind: CommandKind::Standard, flags: &["-b", "-c", "-t"], start: start_md5 },
    CommandSpec { name: "sha1sum", kind: CommandKind::Standard, flags: &["-b", "-c", "-t"], start: start_sha1 },
    CommandSpec { name: "sha256sum", kind: CommandKind::Standard, flags: &["-b", "-c", "-t"], start: start_sha256 },
];

const HELP_MD5: &str = "md5sum - compute MD5 message digest\n\nUsage: md5sum [OPTION]... [FILE]...\n\nOptions:\n  -c, --check    read checksums from FILEs and check them\n      --help     display this help and exit\n";
const HELP_SHA1: &str = "sha1sum - compute SHA1 message digest\n\nUsage: sha1sum [OPTION]... [FILE]...\n\nOptions:\n  -c, --check    read checksums from FILEs and check them\n      --help     display this help and exit\n";
const HELP_SHA256: &str = "sha256sum - compute SHA256 message digest\n\nUsage: sha256sum [OPTION]... [FILE]...\n\nOptions:\n  -c, --check    read checksums from FILEs and check them\n      --help     display this help and exit\n";

fn help_of(alg: HashAlg) -> &'static str {
    match alg {
        HashAlg::Md5 => HELP_MD5,
        HashAlg::Sha1 => HELP_SHA1,
        HashAlg::Sha256 => HELP_SHA256,
    }
}

fn start_md5(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_alg(ctx, args, HashAlg::Md5)
}

fn start_sha1(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_alg(ctx, args, HashAlg::Sha1)
}

fn start_sha256(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_alg(ctx, args, HashAlg::Sha256)
}

#[inline(never)]
fn start_alg(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>, alg: HashAlg) -> Result<CmdPoll, Fail> {
    let cmd = support::hashsum_digest::cmd_of(alg);
    if support::wants_help(&args) {
        return support::help(ctx, help_of(alg));
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    // No short-option bundle and no `--` terminator: the whole word after `-` is the option name, and
    // `-b`/`-t` are accepted while changing nothing (no binary marker is ever printed).
    let (mut check, mut operands) = (false, KVec::new_in(ctx.live_budget()));
    for arg in args.iter() {
        let w = arg.as_slice();
        if w == b"-" || !w.starts_with(b"-") {
            operands.try_push(arg.try_clone()?)?;
            continue;
        }
        match w {
            b"-c" | b"--check" => check = true,
            b"-b" | b"--binary" | b"-t" | b"--text" => {}
            _ => return support::unknown_option(ctx, cmd, w),
        }
    }
    let mut inputs = Inputs::new(ctx, cmd, operands, Dash::Stdin)?;
    // Every `-` sees the whole standard input, and a check run stops at its first unreadable operand.
    inputs.set_repeat_stdin();
    if check {
        inputs.set_stop_on_failure();
    }
    let b = ctx.live_budget();
    let frame = HashFrame {
        inputs: ManuallyDrop::new(inputs),
        alg,
        check,
        acquired: false,
        data: Data::new(alg),
        sums: ManuallyDrop::new(Check::new(b, alg)),
        out: ManuallyDrop::new(KVec::new_in(b)),
    };
    finish_frame(ctx, frame)
}

// Follow sed's frame lifecycle (R10). All owned buffers use the command release hook.
struct HashFrame {
    inputs: ManuallyDrop<Inputs>,
    alg: HashAlg,
    check: bool,
    acquired: bool,
    data: Data,
    sums: ManuallyDrop<Check>,
    out: ManuallyDrop<KVec<u8>>,
}

impl CmdFrame for HashFrame {
    fn release(&mut self) {
        self.inputs.release();
        self.sums.release();
        self.out.release();
    }

    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let result = self.drive(ctx, outcome);
        if matches!(result, Ok(CmdPoll::Done(_)) | Err(_)) {
            self.release();
        }
        result
    }
}

impl HashFrame {
    #[inline(never)]
    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if !self.acquired {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? {
                return Ok(poll);
            }
            if self.check && self.inputs.any_failed() {
                self.inputs.write_failures(ctx)?;
                return Ok(CmdPoll::Done(1));
            }
            self.acquired = true;
        }
        let poll = if self.check {
            self.sums.run(ctx, &mut self.inputs, self.alg, &mut self.out, outcome)?
        } else {
            self.data.run(ctx, &self.inputs, self.alg, &mut self.out)?
        };
        let failed = self.inputs.any_failed() || self.sums.failed();
        Ok(poll.unwrap_or(CmdPoll::Done(i32::from(failed))))
    }
}
