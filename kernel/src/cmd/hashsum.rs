// `md5sum`, `sha1sum` and `sha256sum` (spec L9c-hash): the L8b digests, registered.
// Options are whole words recognised anywhere in the argv, `--help` wins over everything, and the two
// modes are the ones of the reference: data mode prints `<hex>  <name>` per input with the diagnostic
// of an unreadable operand on standard output, check mode verdicts a checksum list instead and ends on
// its warning. An unreadable *check* operand aborts the run on standard error before any verdict.
use super::support::{self, hashsum_check::Check, hashsum_data::Data, Dash, Inputs};
use super::{
    finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec, Outcome,
};
use crate::hash::HashAlg;
use crate::mem::TryClone;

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
    let b = ctx.live_budget().clone();
    let frame = HashFrame {
        inputs,
        alg,
        check,
        phase: Phase::Acquire,
        data: Data::new(alg),
        sums: Check::new(&b, alg),
        out: KVec::new_in(&b),
    };
    finish_frame(ctx, frame)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Acquire,
    Data,
    Check,
}

struct HashFrame {
    inputs: Inputs,
    alg: HashAlg,
    check: bool,
    phase: Phase,
    data: Data,
    sums: Check,
    out: KVec<u8>,
}

impl CmdFrame for HashFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.phase == Phase::Acquire {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? {
                return Ok(poll);
            }
            // §4.4: an unreadable check operand aborts the whole run before any stdout line.
            if self.check && self.inputs.any_failed() {
                self.inputs.write_failures(ctx)?;
                return Ok(CmdPoll::Done(1));
            }
            self.phase = if self.check { Phase::Check } else { Phase::Data };
        }
        if self.phase == Phase::Data {
            return match self.data.run(ctx, &self.inputs, self.alg, &mut self.out)? {
                Some(poll) => Ok(poll),
                None => Ok(CmdPoll::Done(i32::from(self.inputs.any_failed()))),
            };
        }
        match self.sums.run(ctx, &mut self.inputs, self.alg, &mut self.out, outcome)? {
            Some(poll) => Ok(poll),
            None => Ok(CmdPoll::Done(i32::from(self.sums.failed()))),
        }
    }
}
