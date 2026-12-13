use super::{
    finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, HostReq,
    KBytes, KVec, Outcome,
};
use crate::num::parse_f64_strict;
use crate::shell::G_REAL_SLEEP;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "sleep",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

const HELP: &str = "sleep - delay for a specified amount of time\n\nUsage: sleep NUMBER[SUFFIX]\n\nDescription:\n  Pause for NUMBER seconds. SUFFIX may be:\n    s - seconds (default)\n    m - minutes\n    h - hours\n    d - days\n\n  NUMBER may be a decimal number.\n\nOptions:\n      --help display this help and exit\n";

/// `DIGITS[.DIGITS*]` plus at most one suffix from `s m h d`, in seconds.
pub(crate) fn parse_interval(word: &[u8]) -> Option<f64> {
    let mut i = 0usize;
    while matches!(word.get(i), Some(&b) if b.is_ascii_digit()) { i += 1; }
    if i == 0 { return None; }
    if word.get(i) == Some(&b'.') {
        i += 1;
        while matches!(word.get(i), Some(&b) if b.is_ascii_digit()) { i += 1; }
    }
    let multiplier = match word.get(i) {
        None => 1.0,
        Some(&suffix) => {
            if word.get(i + 1).is_some() { return None; }
            match suffix {
                b's' => 1.0,
                b'm' => 60.0,
                b'h' => 3600.0,
                b'd' => 86400.0,
                _ => return None,
            }
        }
    };
    parse_f64_strict(word.get(..i)?).map(|value| value * multiplier)
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    if args.is_empty() {
        return support::usage_error(ctx, "sleep", b"missing operand", 1);
    }
    ctx.charge_work(1)?;
    let mut total = 0.0f64;
    for arg in args.iter() {
        let word = arg.as_slice();
        match parse_interval(word) {
            Some(seconds) => total += seconds,
            None => {
                let mut msg = KBytes::with_capacity_in(word.len() + 28, ctx.live_budget())?;
                msg.try_extend_from_slice(b"invalid time interval '")?;
                msg.try_extend_from_slice(word)?;
                msg.try_push(b'\'')?;
                return support::usage_error(ctx, "sleep", &msg, 1);
            }
        }
    }
    // The total is never negative, so truncation is the floor; the cast saturates.
    let ms = (total * 1000.0) as u64;
    let now = ctx.elapsed_ms();
    let wake = now.saturating_add(ms);
    let hit = ctx.fiber.earliest_timeout().filter(|&(_, dl)| wake >= dl);
    let (sleep_ms, expire) = match hit {
        Some((_, dl)) => (dl.saturating_sub(now), true),
        None => (ms, false),
    };
    if ctx.grants() & G_REAL_SLEEP != 0 {
        let frame = Sleep { ms: sleep_ms, waited: false, expire };
        return finish_frame(ctx, frame);
    }
    ctx.advance_virt_ms(sleep_ms);
    if let Some((owner, _)) = hit.filter(|_| expire) {
        ctx.fiber.set_timeout_owner(owner);
        return Ok(CmdPoll::Done(124));
    }
    Ok(CmdPoll::Done(0))
}

struct Sleep { ms: u64, waited: bool, expire: bool }

impl CmdFrame for Sleep {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if !self.waited {
            self.waited = true;
            return Ok(CmdPoll::Host(HostReq::Sleep(self.ms)));
        }
        ctx.advance_virt_ms(self.ms);
        if self.expire {
            if let Some((owner, _)) = ctx.fiber.earliest_timeout() {
                ctx.fiber.set_timeout_owner(owner);
                return Ok(CmdPoll::Done(124));
            }
        }
        Ok(CmdPoll::Done(0))
    }
}
