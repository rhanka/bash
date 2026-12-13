use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "timeout",
    kind: CommandKind::Standard,
    flags: &["-k", "-s", "--preserve-status", "--foreground"],
    start,
}];

const HELP: &str = concat!(
    "timeout - run a command with a time limit\n\n",
    "Usage: timeout [OPTION] DURATION COMMAND [ARG]...\n\n",
    "Description:\n",
    "  Start COMMAND, and kill it if still running after DURATION.\n\n",
    "  DURATION is a number with optional suffix:\n",
    "    s - seconds (default)\n",
    "    m - minutes\n",
    "    h - hours\n",
    "    d - days\n\n",
    "Options:\n",
    "  -k, --kill-after=DURATION  send KILL signal after DURATION if still running\n",
    "  -s, --signal=SIGNAL        specify signal to send (default: TERM)\n",
    "      --preserve-status      exit with same status as COMMAND, even on timeout\n",
    "      --foreground           run command in foreground\n",
    "      --help                 display this help and exit\n",
);

fn parse_duration_ms(word: &[u8]) -> Option<u64> {
    let secs = super::cmd_sleep::parse_interval(word)?;
    let ms = secs * 1000.0;
    (ms.is_finite() && ms >= 0.0 && ms < 18446744073709551616.0).then_some(ms as u64)
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, HELP);
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"--preserve-status" || w == b"--foreground" {
            i = i.saturating_add(1);
        } else if w == b"--signal" || w == b"--kill-after" || w == b"-s" || w == b"-k" {
            i = i.saturating_add(1);
            if i >= args.len() {
                return support::usage_error(ctx, "timeout", b"missing operand", 1);
            }
            i = i.saturating_add(1);
        } else if w.starts_with(b"--signal=")
            || w.starts_with(b"--kill-after=")
            || ((w.starts_with(b"-s") || w.starts_with(b"-k")) && w.len() > 2)
        {
            i = i.saturating_add(1);
        } else if w == b"--" || !w.starts_with(b"-") || w == b"-" {
            break;
        } else {
            return support::unknown_option(ctx, "timeout", w);
        }
    }
    if i.saturating_add(1) >= args.len() {
        return support::usage_error(ctx, "timeout", b"missing operand", 1);
    }
    let dur_word = args.get(i).map(KBytes::as_slice).unwrap_or(b"");
    let Some(dur_ms) = parse_duration_ms(dur_word) else {
        let mut msg = KBytes::with_capacity_in(dur_word.len() + 24, ctx.live_budget())?;
        msg.try_extend_from_slice(b"invalid time interval '")?;
        msg.try_extend_from_slice(dur_word)?;
        msg.try_push(b'\'')?;
        return support::usage_error(ctx, "timeout", &msg, 1);
    };
    let cmd_at = i.saturating_add(1);
    let budget = ctx.live_budget().clone();
    let mut cmd_args = KVec::with_capacity_in(args.len().saturating_sub(cmd_at), &budget)?;
    for arg in args.as_mut_slice().get_mut(cmd_at..).unwrap_or(&mut []) {
        cmd_args.try_push(core::mem::replace(arg, KBytes::new_in(&budget)))?;
    }
    let deadline = ctx.elapsed_ms().saturating_add(dur_ms);
    Ok(ctx.timeout_poll(deadline, cmd_args))
}
