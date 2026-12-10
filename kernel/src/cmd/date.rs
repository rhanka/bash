use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, HostReq, KBox,
    KBytes, KChunks, KVec, Outcome,
};
use crate::format::{format_strftime, FormatLimitKind};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::shell::G_REAL_CLOCK;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "date",
    kind: CommandKind::Standard,
    flags: &["-d", "-u", "-I", "-R"],
    start,
}];

const HELP: &str = "date - display the current time in the given FORMAT\n\nUsage: date [OPTION]... [+FORMAT]\n\nOptions:\n  -d, --date=STRING   display time described by STRING, not 'now'\n  -u, --utc           print Coordinated Universal Time (UTC)\n  -I, --iso-8601      output date/time in ISO 8601 format\n  -R, --rfc-email     output RFC 5322 date format\n      --help          display this help and exit\n";
const DEFAULT_FMT: &[u8] = b"%a %b %e %H:%M:%S UTC %Y";
/// A `CmdLimit` with a `strftime:` text (the reference limit shape), built
/// from prefix, decimal value and suffix without appending a command name.
fn strftime_limit(ctx: &CmdCtx<'_>, prefix: &[u8], value: u64, suffix: &[u8], limit: &'static str) -> Fail {
    let mut text = KBytes::new_in(ctx.live_budget());
    let mut buf = [0u8; 20];
    let built = text.try_extend_from_slice(prefix).and_then(|()| {
        text.try_extend_from_slice(support::fmt_u64(value, &mut buf))
    }).and_then(|()| text.try_extend_from_slice(suffix));
    match built {
        Ok(()) => Fail::CmdLimit { text, limit },
        Err(err) => Fail::Mem(err),
    }
}

const ISO_FMT: &[u8] = b"%Y-%m-%dT%H:%M:%S+0000";
const RFC_FMT: &[u8] = b"%a, %d %b %Y %H:%M:%S +0000";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut date_loc: Option<(usize, usize)> = None;
    let mut format_loc: Option<(usize, usize)> = None;
    let (mut iso, mut rfc) = (false, false);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w.starts_with(b"--date=") {
            date_loc = Some((i, 7));
        } else if w == b"--date" {
            date_loc = Some(if i + 1 < args.len() { (i + 1, 0) } else { (i, w.len()) });
            if i + 1 < args.len() { i += 1; }
        } else if w == b"--utc" {
            // Accepted, no effect.
        } else if w == b"--iso-8601" {
            iso = true;
        } else if w == b"--rfc-email" {
            rfc = true;
        } else if w.starts_with(b"+") {
            format_loc = Some((i, 1));
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "date", w);
        } else if w.len() > 1 && w.starts_with(b"-") {
            let mut p = 1usize;
            let mut consumed_next = false;
            while let Some(&b) = w.get(p) {
                match b {
                    b'u' => p += 1,
                    b'I' => { iso = true; p += 1; }
                    b'R' => { rfc = true; p += 1; }
                    b'd' => {
                        if p + 1 < w.len() {
                            date_loc = Some((i, p + 1));
                        } else if i + 1 < args.len() {
                            date_loc = Some((i + 1, 0));
                            consumed_next = true;
                        } else {
                            date_loc = Some((i, w.len()));
                        }
                        break;
                    }
                    _ => {
                        return support::invalid_bundle_opt(ctx, "date", w.get(p..).unwrap_or(b""));
                    }
                }
            }
            if consumed_next { i += 1; }
        }
        i += 1;
    }
    let mut frame = Date {
        args, date_loc, format_loc, iso, rfc, asked: false, out: None, written: 0,
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

struct Date {
    args: KVec<KBytes>,
    date_loc: Option<(usize, usize)>,
    format_loc: Option<(usize, usize)>,
    iso: bool,
    rfc: bool,
    asked: bool,
    out: Option<KChunks>,
    written: u64,
}

impl CmdFrame for Date {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.out.is_none() {
            if !self.asked && ctx.grants() & G_REAL_CLOCK != 0 {
                self.asked = true;
                return Ok(CmdPoll::Host(HostReq::Clock));
            }
            let now_ms: i64 = match outcome {
                Some(Outcome::Clock { wall_ms, .. }) => wall_ms,
                _ => ctx.virt_ms() as i64,
            };
            let instant_ms = match self.date_loc {
                Some(loc) => {
                    let text = support::slice_loc(&self.args, Some(loc));
                    match support::date_parse::parse_date_ms(text, now_ms) {
                        Some(ms) => ms,
                        None => {
                            let mut msg = KBytes::with_capacity_in(text.len() + 16, ctx.live_budget())?;
                            msg.try_extend_from_slice(b"invalid date '")?;
                            msg.try_extend_from_slice(text)?;
                            msg.try_push(b'\'')?;
                            return support::usage_error(ctx, "date", &msg, 1);
                        }
                    }
                }
                None => now_ms,
            };
            let format = self.chosen_format(ctx)?;
            let epoch_sec = instant_ms.div_euclid(1_000);
            let max_loop = crate::limits::index_of("maxLoopIterations")
                .and_then(|ix| ctx.limits().vals.get(ix).copied())
                .unwrap_or(u64::MAX);
            let (max_out, max_str) =
                (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
            let cap = max_out.min(max_str);
            let fiber = &*ctx.fiber;
            let mut exceeded = false;
            let mut work = |units: u64| fiber.charge_work(units).map_err(|_| exceeded = true);
            // One byte is reserved for the trailing newline, as the reference does.
            let rendered = format_strftime(
                &format,
                epoch_sec,
                None,
                max_loop.min(usize::MAX as u64) as usize,
                cap.saturating_sub(1).min(usize::MAX as u64) as usize,
                ctx.live_budget(),
                &mut work,
            );
            let mut bytes = match rendered {
                Ok(bytes) => bytes,
                Err(fail) => {
                    return Err(if exceeded {
                        Fail::Work
                    } else {
                        match fail {
                            FormatLimitKind::Mem(err) => Fail::Mem(err),
                            FormatLimitKind::StrftimeIterations { max_ops } => {
                                strftime_limit(ctx, b"strftime: iteration limit exceeded (", max_ops as u64, b")", "maxLoopIterations")
                            }
                            FormatLimitKind::StrftimeOutputSize { limit_bytes } => {
                                let limit = if max_str <= max_out { "maxStringLength" } else { "maxOutputSize" };
                                strftime_limit(ctx, b"strftime: output size limit exceeded (", limit_bytes as u64, b" bytes)", limit)
                            }
                            _ if max_str < max_out => Fail::StringLength,
                            _ => Fail::Output,
                        }
                    });
                }
            };
            bytes.try_push(b'\n')?;
            if !ctx.fiber.out_len_ok(bytes.len() as u64) { return Err(Fail::Output); }
            let mut chunks = KChunks::new_in(ctx.live_budget());
            chunks.try_append(&bytes)?;
            self.out = Some(chunks);
        }
        let out = self.out.as_ref().ok_or(Fail::Output)?;
        support::flush_chunks(ctx, out, &mut self.written)
    }
}

impl Date {
    fn chosen_format(&self, ctx: &CmdCtx<'_>) -> Result<KVec<u8>, Fail> {
        let chosen: &[u8] = match self.format_loc {
            Some(loc) => {
                let bytes = support::slice_loc(&self.args, Some(loc));
                if bytes.is_empty() { DEFAULT_FMT } else { bytes }
            }
            None if self.iso => ISO_FMT,
            None if self.rfc => RFC_FMT,
            None => DEFAULT_FMT,
        };
        let mut owned = KVec::with_capacity_in(chosen.len(), ctx.live_budget())?;
        owned.try_extend_from_slice(chosen)?;
        Ok(owned)
    }
}
