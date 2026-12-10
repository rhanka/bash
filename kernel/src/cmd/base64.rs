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
            let budget = ctx.live_budget().clone();
            let (max_str, max_out, max_arr) = (
                ctx.limits().vals[I_STRING_LENGTH],
                ctx.limits().vals[I_OUTPUT_SIZE],
                ctx.limits().vals[I_ARRAY_ELEMENTS],
            );
            let as_usize = |v: u64| v.min(usize::MAX as u64) as usize;
            let total_len: u64 = self.inputs.inputs().iter().map(|inp| inp.data.len()).sum();
            if !self.decode {
                let Some((total_out, newlines)) =
                    encoded_output_len(as_usize(total_len), self.wrap)
                else {
                    return Err(Fail::Mem(MemError::Overflow));
                };
                if newlines > as_usize(max_arr) {
                    return Err(support::limit(ctx, "base64", "wrapped line", max_arr, false, "maxArrayElements"));
                }
                if total_out - newlines > as_usize(max_str) {
                    return Err(support::limit(ctx, "base64", "encoded size", max_str, true, "maxStringLength"));
                }
                if total_out > as_usize(max_out) {
                    return Err(support::limit(ctx, "base64", "output size", max_out, true, "maxOutputSize"));
                }
            }
            let mut flat: KVec<u8> = KVec::new_in(&budget);
            let mut buf = [0u8; BYTE_CHUNK];
            for inp in self.inputs.inputs().iter() {
                let mut off: u64 = 0;
                while off < inp.data.len() {
                    let n = inp.data.read_at(off, &mut buf);
                    if n == 0 { break; }
                    flat.try_extend_from_slice(buf.get(..n).unwrap_or(b""))?;
                    off = off.saturating_add(n as u64);
                }
            }
            let limits = Base64Limits {
                max_string_length: as_usize(max_str),
                max_output_size: as_usize(max_out),
                max_array_elements: as_usize(max_arr),
            };
            let fiber = &*ctx.fiber;
            let mut exceeded = false;
            let mut work = |units: u64| fiber.charge_work(units).map_err(|_| exceeded = true);
            let rendered = if self.decode {
                decode(&flat, Base64DecodeMode::Permissive, limits, &budget, &mut work)
            } else {
                encode(&flat, self.wrap, limits, &budget, &mut work)
            };
            let bytes = match rendered {
                Ok(bytes) => bytes,
                Err(Base64Error::Mem(err)) => return Err(Fail::Mem(err)),
                Err(Base64Error::FuelExhausted) => return Err(Fail::Work),
                Err(Base64Error::InvalidInput) => {
                    return support::usage_error(ctx, "base64", b"invalid input", 1);
                }
                Err(Base64Error::EncodedSizeLimit { limit }) => {
                    return Err(support::limit(ctx, "base64", "encoded size", limit as u64, true, "maxStringLength"));
                }
                Err(Base64Error::DecodedSizeLimit { limit }) => {
                    return Err(support::limit(ctx, "base64", "decoded size", limit as u64, true, "maxStringLength"));
                }
                Err(Base64Error::WrappedLineLimit { limit }) => {
                    return Err(support::limit(ctx, "base64", "wrapped line", limit as u64, false, "maxArrayElements"));
                }
                Err(Base64Error::OutputSizeLimit { limit }) => {
                    return Err(support::limit(ctx, "base64", "output size", limit as u64, true, "maxOutputSize"));
                }
            };
            if exceeded { return Err(Fail::Work); }
            if !ctx.fiber.out_len_ok(bytes.len() as u64) { return Err(Fail::Output); }
            let mut chunks = KChunks::new_in(&budget);
            chunks.try_append(&bytes)?;
            self.out = Some(chunks);
        }
        let out = self.out.as_ref().ok_or(Fail::Output)?;
        support::flush_chunks(ctx, out, &mut self.written)
    }
}
