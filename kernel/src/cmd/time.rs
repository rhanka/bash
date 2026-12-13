use super::{
    support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec,
    NestedStdin, Outcome,
};
use crate::fiber::BYTE_CHUNK;
use crate::limits::I_STRING_LENGTH;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "time",
    kind: CommandKind::Standard,
    flags: &["-p"],
    start,
}];

const MODE_DEFAULT: u8 = 0;
const MODE_POSIX: u8 = 1;

#[derive(Clone, Copy)]
struct TimeFrame {
    start_ms: u64,
    mode: u8,
    status: i32,
}

fn push_digits(out: &mut KBytes, mut n: u64, min_width: usize) -> Result<(), Fail> {
    let mut buf = [b'0'; 20];
    let (mut i, mut digits) = (buf.len(), 0usize);
    loop {
        i = i.saturating_sub(1);
        if let Some(slot) = buf.get_mut(i) { *slot = b'0' + (n % 10) as u8; }
        digits = digits.saturating_add(1);
        n /= 10;
        if n == 0 && digits >= min_width { break; }
    }
    out.try_extend_from_slice(buf.get(i..).unwrap_or(b"0"))?;
    Ok(())
}

fn push_centis(out: &mut KBytes, elapsed_ms: u64) -> Result<(), Fail> {
    let cs = elapsed_ms.saturating_add(5) / 10;
    push_digits(out, cs / 100, 1)?;
    out.try_push(b'.')?;
    push_digits(out, cs % 100, 2)
}

fn push_colon(out: &mut KBytes, elapsed_ms: u64) -> Result<(), Fail> {
    let cs = elapsed_ms.saturating_add(5) / 10;
    let (mins, rem) = (cs / 6000, cs % 6000);
    push_digits(out, mins, 1)?;
    out.try_push(b':')?;
    push_digits(out, rem / 100, 2)?;
    out.try_push(b'.')?;
    push_digits(out, rem % 100, 2)
}

/// Formats the keyword or `-p` timing summary from virtual elapsed milliseconds (§4.5).
#[inline(never)]
pub(crate) fn push_pipeline_report(elapsed_ms: u64, posix: bool, out: &mut KBytes) -> Result<(), Fail> {
    if posix {
        out.try_extend_from_slice(b"real ")?;
        push_centis(out, elapsed_ms)?;
        out.try_extend_from_slice(b"\nuser 0.00\nsys 0.00\n")?;
    } else {
        let (mins, rem) = (elapsed_ms / 60_000, elapsed_ms % 60_000);
        out.try_extend_from_slice(b"\nreal\t")?;
        push_digits(out, mins, 1)?;
        out.try_push(b'm')?;
        push_digits(out, rem / 1000, 1)?;
        out.try_push(b'.')?;
        push_digits(out, rem % 1000, 3)?;
        out.try_extend_from_slice(b"s\nuser\t0m0.000s\nsys\t0m0.000s\n")?;
    }
    Ok(())
}

fn push_bounded(out: &mut KBytes, src: &[u8], cap: u64) -> Result<(), Fail> {
    let next = (out.len() as u64).checked_add(src.len() as u64).ok_or(Fail::StringLength)?;
    if next > cap { return Err(Fail::StringLength); }
    out.try_extend_from_slice(src)?;
    Ok(())
}

fn render_format(fmt: &[u8], elapsed_ms: u64, cmd: &[u8], cap: u64, out: &mut KBytes) -> Result<(), Fail> {
    let mut i = 0usize;
    while let Some(&b) = fmt.get(i) {
        if b == b'%' {
            match fmt.get(i + 1) {
                Some(b'e') => { push_centis(out, elapsed_ms)?; i += 2; }
                Some(b'E') => { push_colon(out, elapsed_ms)?; i += 2; }
                Some(b'U' | b'S') => { out.try_extend_from_slice(b"0.00")?; i += 2; }
                Some(b'M') => { out.try_push(b'0')?; i += 2; }
                Some(b'P') => { out.try_extend_from_slice(b"0%")?; i += 2; }
                Some(b'C') => { push_bounded(out, cmd, cap)?; i += 2; }
                Some(&other) => { out.try_push(b'%')?; out.try_push(other)?; i += 2; }
                None => { out.try_push(b'%')?; i += 1; }
            }
        } else {
            out.try_push(b)?;
            i += 1;
        }
        if (out.len() as u64) > cap { return Err(Fail::StringLength); }
    }
    push_bounded(out, b"\n", cap)
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut posix, mut cmd_at, mut i) = (false, None, 0usize);
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"--" { i = i.saturating_add(1); if i < args.len() { cmd_at = Some(i); } break; }
        if !w.starts_with(b"-") || w == b"-" { cmd_at = Some(i); break; }
        if w == b"-p" || w == b"--portability" { posix = true; }
        i = i.saturating_add(1);
    }
    let Some(pos) = cmd_at else { return Ok(CmdPoll::Done(0)); };
    let budget = ctx.live_budget().clone();
    let mut cmd_args = KVec::with_capacity_in(args.len().saturating_sub(pos), &budget)?;
    for arg in args.as_mut_slice().get_mut(pos..).unwrap_or(&mut []) {
        cmd_args.try_push(core::mem::replace(arg, KBytes::new_in(&budget)))?;
    }
    let frame = TimeFrame { start_ms: ctx.elapsed_ms(), mode: if posix { MODE_POSIX } else { MODE_DEFAULT }, status: 0 };
    let boxed = KBox::try_new_in(frame, &budget).map_err(|(_, e)| e)?;
    ctx.suspend(super::dyn_frame(boxed));
    Ok(CmdPoll::Request { argv: cmd_args, stdin: NestedStdin::Forward })
}

impl CmdFrame for TimeFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let code = match outcome { Some(Outcome::CommandExit(c)) => c, _ => self.status };
        let elapsed = ctx.elapsed_ms().saturating_sub(self.start_ms);
        let mut report = KBytes::new_in(ctx.live_budget());
        let cap = ctx.limits().vals[I_STRING_LENGTH];
        match self.mode {
            MODE_POSIX => push_pipeline_report(elapsed, true, &mut report)?,
            _ => render_format(b"%e %M", elapsed, b"", cap, &mut report)?,
        }
        ctx.charge_work((report.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
        support::check_out_len(ctx, "time", report.len() as u64)?;
        ctx.stderr(&report)?;
        Ok(CmdPoll::Done(code))
    }
}
