use super::support::{Dash, Inputs};
use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes,
    KChunks, KVec, Outcome,
};
use crate::base64::{decode, encode, encoded_output_len, Base64DecodeMode, Base64Error, Base64Limits};
use crate::fiber::BYTE_CHUNK;
use crate::limits::{I_ARRAY_ELEMENTS, I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{MemError, TryClone};
use crate::num::parse_f64_prefix;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "base64",
    kind: CommandKind::Standard,
    flags: &["-d", "-w"],
    start,
}];

const HELP: &str = "base64 - base64 encode/decode data and print to standard output\n\nUsage: base64 [OPTION]... [FILE]\n\nOptions:\n  -d, --decode    decode data\n  -w, --wrap=COLS wrap encoded lines after COLS character (default 76, 0 to disable)\n      --help      display this help and exit\n";

fn parse_wrap(ctx: &mut CmdCtx<'_>, value: &[u8]) -> Result<Result<usize, CmdPoll>, Fail> {
    match parse_f64_prefix(value).filter(|v| v.is_finite() && *v >= 0.0) {
        Some(v) => Ok(Ok(v as usize)),
        None => Ok(Err(support::usage_error(ctx, "base64", b"invalid wrap size", 1)?)),
    }
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let (mut decode_flag, mut wrap) = (false, 76usize);
    let mut operands: KVec<KBytes> = KVec::new_in(&budget);
    let mut after_dd = false;
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if !after_dd && w == b"--" {
            after_dd = true;
        } else if !after_dd && w == b"--decode" {
            decode_flag = true;
        } else if !after_dd && w.starts_with(b"--wrap=") {
            match parse_wrap(ctx, w.get(7..).unwrap_or(b""))? {
                Ok(v) => wrap = v,
                Err(poll) => return Ok(poll),
            }
        } else if !after_dd && w == b"--wrap" {
            let Some(next) = args.get(i + 1) else {
                return support::usage_error(ctx, "base64", b"option '--wrap' requires an argument", 1);
            };
            i += 1;
            match parse_wrap(ctx, next.as_slice())? {
                Ok(v) => wrap = v,
                Err(poll) => return Ok(poll),
            }
        } else if !after_dd && w.starts_with(b"--") {
            return support::unknown_option(ctx, "base64", w);
        } else if !after_dd && w.len() > 1 && w.starts_with(b"-") {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'd' => { decode_flag = true; p += 1; }
                    b'w' => {
                        if p + 1 < w.len() {
                            match parse_wrap(ctx, w.get(p + 1..).unwrap_or(b""))? {
                                Ok(v) => wrap = v,
                                Err(poll) => return Ok(poll),
                            }
                        } else if i + 1 < args.len() {
                            i += 1;
                            let value = args.get(i).map_or(b"".as_slice(), KBytes::as_slice);
                            match parse_wrap(ctx, value)? {
                                Ok(v) => wrap = v,
                                Err(poll) => return Ok(poll),
                            }
                        } else {
                            return support::usage_error(ctx, "base64", b"option requires an argument -- 'w'", 1);
                        }
                        break;
                    }
                    _ => {
                        return support::invalid_bundle_opt(ctx, "base64", w.get(p..).unwrap_or(b""));
                    }
                }
            }
        } else {
            operands.try_push(arg.try_clone()?)?;
        }
        i += 1;
    }
    let inputs = Inputs::new(ctx, "base64", operands, Dash::Stdin)?;
    let mut frame = Base64 { inputs, decode: decode_flag, wrap, out: None, written: 0, acquired: false };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

struct Base64 {
    inputs: Inputs,
    decode: bool,
    wrap: usize,
    out: Option<KChunks>,
    written: u64,
    acquired: bool,
}

impl CmdFrame for Base64 {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if !self.acquired {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            self.acquired = true;
            if self.inputs.any_failed() {
                self.inputs.write_failures(ctx)?;
                return Ok(CmdPoll::Done(1));
            }
            return support::usage_error(ctx, "base64", b"invalid input", 1);
        }
        let out = self.out.as_ref().ok_or(Fail::Output)?;
        support::flush_chunks(ctx, out, &mut self.written)
    }
}
