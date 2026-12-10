use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, HostReq, KBox,
    KBytes, KVec, Outcome,
};
use crate::fiber::BYTE_CHUNK;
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
    let format = chosen_format(ctx, &args, format_loc, iso, rfc)?;
    let text = support::slice_loc(&args, date_loc);
    let mut state = KVec::with_capacity_in(text.len() + 9, ctx.live_budget())?;
    let mut header = [0u8; 9];
    if date_loc.is_some() { header[0] = HAS_DATE; }
    state.try_extend_from_slice(&header)?;
    state.try_extend_from_slice(text)?;
    let mut frame = (state, format);
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

// The resumable frame reuses the `(KVec<u8>, KVec<u8>)` drop instantiation
// the kernel already has (no new owned type, r10): byte 0 of the first
// buffer is a flag set (clock asked, output rendered, a `-d` text follows),
// bytes 1..9 the flushed count, and the rest the `-d` text; the second
// buffer holds the format, then the rendered output.
const ASKED: u8 = 1;
const RENDERED: u8 = 2;
const HAS_DATE: u8 = 4;

impl CmdFrame for (KVec<u8>, KVec<u8>) {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let flags = self.0.first().copied().unwrap_or(0);
        if flags & RENDERED == 0 {
            if flags & ASKED == 0 && ctx.grants() & G_REAL_CLOCK != 0 {
                if let Some(flag) = self.0.as_mut_slice().first_mut() { *flag |= ASKED; }
                return Ok(CmdPoll::Host(HostReq::Clock));
            }
            let now_ms: i64 = match outcome {
                Some(Outcome::Clock { wall_ms, .. }) => wall_ms,
                _ => ctx.virt_ms() as i64,
            };
            let instant_ms = if flags & HAS_DATE != 0 {
                let text = self.0.get(9..).unwrap_or(b"");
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
            } else {
                now_ms
            };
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
                &self.1,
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
                                support::limit(ctx, "strftime", "iteration", max_ops as u64, false, "maxLoopIterations")
                            }
                            FormatLimitKind::StrftimeOutputSize { limit_bytes } => {
                                let limit = if max_out <= max_str { "maxOutputSize" } else { "maxStringLength" };
                                support::limit(ctx, "strftime", "output size", limit_bytes as u64, true, limit)
                            }
                            _ if max_str < max_out => Fail::StringLength,
                            _ => Fail::Output,
                        }
                    });
                }
            };
            bytes.try_push(b'\n')?;
            if !ctx.fiber.out_len_ok(bytes.len() as u64) { return Err(Fail::Output); }
            if let Some(flag) = self.0.as_mut_slice().first_mut() { *flag |= RENDERED; }
            self.0.truncate(9);
            self.1 = bytes;
        }
        let mut written = u64::from_le_bytes(self.0.get(1..9).and_then(|h| h.try_into().ok()).unwrap_or([0; 8]));
        while written < self.1.len() as u64 {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            let end = written.saturating_add(BYTE_CHUNK as u64).min(self.1.len() as u64);
            if let Some(chunk) = self.1.get(written as usize..end as usize) { ctx.stdout(chunk)?; }
            written = end;
            if let Some(slot) = self.0.as_mut_slice().get_mut(1..9) { slot.copy_from_slice(&written.to_le_bytes()); }
        }
        Ok(CmdPoll::Done(0))
    }
}

fn chosen_format(
    ctx: &CmdCtx<'_>, args: &[KBytes], format_loc: Option<(usize, usize)>, iso: bool, rfc: bool,
) -> Result<KVec<u8>, Fail> {
    let chosen: &[u8] = match format_loc {
        Some(loc) => {
            let bytes = support::slice_loc(args, Some(loc));
            if bytes.is_empty() { DEFAULT_FMT } else { bytes }
        }
        None if iso => ISO_FMT,
        None if rfc => RFC_FMT,
        None => DEFAULT_FMT,
    };
    let mut owned = KVec::with_capacity_in(chosen.len(), ctx.live_budget())?;
    owned.try_extend_from_slice(chosen)?;
    Ok(owned)
}
