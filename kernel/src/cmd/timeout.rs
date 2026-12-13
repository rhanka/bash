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

#[cfg(test)]
mod tests {
    use super::parse_duration_ms;
    use crate::fiber::{Fiber, Opts, Status, Step};
    use crate::fs::Vfs;
    use crate::mem::{Budget, KRc, LimitId};
    use crate::shell::{Config, Shell};
    use std::{string::String, vec::Vec};

    const CEIL: u64 = 1 << 30;
    type Res = Result<(), String>;

    fn eq<T: PartialEq + core::fmt::Debug>(got: T, want: T, tag: &str) -> Res {
        if got == want { Ok(()) } else { Err(std::format!("{tag}: got {got:?}, want {want:?}")) }
    }

    fn run_script(script: &str, overrides: &[(&str, u64)], fuel: u64) -> Result<(i32, Status, Option<String>, String, String), String> {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?, &meta)
            .map_err(|_| String::from("vfs"))?;
        let cfg = Config { profile: 1, overrides, env: &[(b"PATH", b"/usr/bin:/bin", true)], ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?, &meta)
            .map_err(|_| String::from("shell"))?;
        let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() })
            .map_err(|e| std::format!("{e:?}"))?;
        let res = loop {
            match f.run(fuel) {
                Step::Done(r) => break r,
                Step::OutOfFuel => {}
                Step::Host { .. } => return Err(String::from("unexpected host call")),
            }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
        f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
        Ok((
            res.exit,
            res.status,
            res.limit_name.map(|s| String::from(s.as_str())),
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        ))
    }

    #[test]
    fn timeout_duration_parse_and_overrange() -> Res {
        for (raw, want) in [
            (b"0".as_slice(), Some(0)),
            (b"0.", Some(0)),
            (b"0.05", Some(50)),
            (b"1s", Some(1000)),
            (b"1m", Some(60_000)),
            (b"1h", Some(3_600_000)),
            (b"1d", Some(86_400_000)),
            (b".5", None),
            (b"+1", None),
            (b"1e3", None),
            (b"1ms", None),
            (b"1.2.3", None),
            (b"", None),
            (b"100000000000000000000d", None),
            (b"18446744073709551615s", None),
        ] {
            eq(parse_duration_ms(raw), want, "parse_duration_ms")?;
        }
        Ok(())
    }

    #[test]
    fn timeout_limits_and_single_output_charge() -> Res {
        let (_, st, lim, _, _) = run_script("timeout 1 echo a", &[("maxExecDepth", 0)], 100_000)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxExecDepth")), "depth")?;
        let (_, st, lim, _, _) = run_script("timeout 1 echo a", &[("maxCommandCount", 1)], 100_000)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxCommandCount")), "cmds")?;
        let (c, st, _, out, _) = run_script("timeout 1 echo 12345678901234567890", &[("maxOutputSize", 25)], 1)?;
        eq((c, st, out.as_str()), (0, Status::Completed, "12345678901234567890\n"), "staged once")?;
        let (_, st, lim, _, _) = run_script("timeout 1 echo 12345678901234567890; echo 123456", &[("maxOutputSize", 25)], 1)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxOutputSize")), "over cap")
    }
}
