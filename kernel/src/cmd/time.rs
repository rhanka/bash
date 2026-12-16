use super::{
    support, AccessMode, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec,
    NestedStdin, Outcome, Req, VfsAccess, VfsPoll, Wait,
};
use crate::fiber::BYTE_CHUNK;
use crate::limits::I_STRING_LENGTH;
use crate::mem::KChunks;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "time",
    kind: CommandKind::Standard,
    flags: &["-p"],
    start,
}];

const MODE_DEFAULT: u8 = 0;
const MODE_POSIX: u8 = 1;
const MODE_VERBOSE: u8 = 2;
const MODE_FORMAT: u8 = 3;

/// The `-v` and default percent formats of §4.5.
const VERBOSE: &[u8] = b"Command being timed: %C\nElapsed (wall clock) time: %e seconds\nMaximum resident set size (kbytes): %M";
const DEFAULT: &[u8] = b"%e %M";

fn push_digits(out: &mut KBytes, n: u64, min_width: usize) -> Result<(), Fail> {
    let mut buf = [0; 20];
    let digits = support::fmt_u64(n, &mut buf);
    for _ in digits.len()..min_width {
        out.try_push(b'0')?;
    }
    out.try_extend_from_slice(digits)?;
    Ok(())
}

/// Appends `elapsed_ms` rounded to the centisecond as `<s>.<cc>` (`%e`) or `<m>:<ss>.<cc>` (`%E`).
fn push_centis(out: &mut KBytes, elapsed_ms: u64, colon: bool) -> Result<(), Fail> {
    let cs = elapsed_ms.saturating_add(5) / 10;
    let (hi, rem) = if colon { (cs / 6000, cs % 6000) } else { (cs / 100, cs % 100) };
    push_digits(out, hi, 1)?;
    if colon {
        out.try_push(b':')?;
        push_digits(out, rem / 100, 2)?;
    }
    out.try_push(b'.')?;
    push_digits(out, rem % 100, 2)
}

/// Formats the keyword or `-p` timing summary from virtual elapsed milliseconds (§4.5).
#[inline(never)]
pub(crate) fn push_pipeline_report(elapsed_ms: u64, posix: bool, out: &mut KBytes) -> Result<(), Fail> {
    if posix {
        out.try_extend_from_slice(b"real ")?;
        push_centis(out, elapsed_ms, false)?;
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

/// Charges the work of `bytes` formatted bytes, at least one unit (as leaf commands do).
fn charge(ctx: &mut CmdCtx<'_>, bytes: u64) -> Result<(), Fail> {
    ctx.charge_work(bytes.div_ceil(BYTE_CHUNK as u64).max(1))
}

/// True when `%C`, the joined command line, appears in the format.
fn uses_cmd(fmt: &[u8]) -> bool {
    let mut i = 0usize;
    while let Some(&b) = fmt.get(i) {
        i += 1;
        if b == b'%' && fmt.get(i) != Some(&b'%') {
            if fmt.get(i) == Some(&b'C') { return true; }
            i += 1;
        }
    }
    false
}

/// Renders the percent format `fmt` of `elapsed_ms` into `out`, one directive or literal run of at
/// most `BYTE_CHUNK` bytes per step, charging that step before formatting it and stopping at `cap`.
/// Returns `false` when the report is incomplete: the caller resumes it from `*state`, which packs
/// the format cursor in its low 32 bits and, while a `%C` expansion is mid-copy, the already-copied
/// offset of that directive in its high 32 bits (both stay far below 2^32 under the string limits).
fn render_format(
    fmt: &[u8], elapsed_ms: u64, cmd: &[u8], cap: u64, out: &mut KBytes, state: &mut u64, ctx: &mut CmdCtx<'_>,
) -> Result<bool, Fail> {
    let (mut cur, mut off) = ((*state & 0xffff_ffff) as usize, (*state >> 32) as usize);
    while let Some(&b) = fmt.get(cur) {
        if ctx.should_yield() {
            *state = ((off as u64) << 32) | cur as u64;
            return Ok(false);
        }
        if b != b'%' {
            let rest = fmt.get(cur..).unwrap_or(b"");
            let window = rest.get(..BYTE_CHUNK).unwrap_or(rest);
            charge(ctx, window.len() as u64)?;
            let run = window.get(..window.iter().position(|&c| c == b'%').unwrap_or(window.len())).unwrap_or(window);
            push_bounded(out, run, cap)?;
            cur = cur.saturating_add(run.len());
            continue;
        }
        // `%%` emits one `%` and rescans the second one; every other directive spans two bytes.
        let next = fmt.get(cur + 1).copied();
        if next == Some(b'C') {
            let rest = cmd.get(off..).unwrap_or(b"");
            let chunk = rest.get(..BYTE_CHUNK).unwrap_or(rest);
            charge(ctx, chunk.len() as u64)?;
            push_bounded(out, chunk, cap)?;
            off = off.saturating_add(chunk.len());
            if off >= cmd.len() { off = 0; cur = cur.saturating_add(2); }
            continue;
        }
        let step = if next.is_some() && next != Some(b'%') { 2 } else { 1 };
        charge(ctx, 1)?;
        match next {
            Some(b'e') => push_centis(out, elapsed_ms, false)?,
            Some(b'E') => push_centis(out, elapsed_ms, true)?,
            Some(b'U' | b'S') => out.try_extend_from_slice(b"0.00")?,
            Some(b'M') => out.try_push(b'0')?,
            Some(b'P') => out.try_extend_from_slice(b"0%")?,
            Some(b'%') => out.try_push(b'%')?,
            Some(other) => out.try_extend_from_slice(&[b'%', other])?,
            None => out.try_push(b'%')?,
        }
        cur = cur.saturating_add(step);
        if (out.len() as u64) > cap { return Err(Fail::StringLength); }
    }
    charge(ctx, 1)?;
    push_bounded(out, b"\n", cap)?;
    Ok(true)
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut posix, mut mode, mut append) = (false, MODE_DEFAULT, false);
    let (mut fmt_idx, mut out_idx, mut cmd_at, mut i) = (None, None, None, 0usize);
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"--" { i = i.saturating_add(1); if i < args.len() { cmd_at = Some(i); } break; }
        if !w.starts_with(b"-") || w == b"-" { cmd_at = Some(i); break; }
        if w == b"-p" || w == b"--portability" { posix = true; i = i.saturating_add(1); }
        else if w == b"-v" || w == b"--verbose" { mode = MODE_VERBOSE; i = i.saturating_add(1); }
        else if w == b"-a" || w == b"--append" { append = true; i = i.saturating_add(1); }
        else if w == b"-f" || w == b"--format" {
            if i.saturating_add(1) >= args.len() { return support::usage_error(ctx, "time", b"missing argument to '-f'", 1); }
            mode = MODE_FORMAT;
            fmt_idx = Some(i.saturating_add(1));
            i = i.saturating_add(2);
        } else if w == b"-o" || w == b"--output" {
            if i.saturating_add(1) >= args.len() { return support::usage_error(ctx, "time", b"missing argument to '-o'", 1); }
            out_idx = Some(i.saturating_add(1));
            i = i.saturating_add(2);
        } else { i = i.saturating_add(1); }
    }
    let Some(pos) = cmd_at else { return Ok(CmdPoll::Done(0)); };
    let final_mode = if posix { MODE_POSIX } else { mode };
    let budget = ctx.live_budget().clone();
    let mut cmd_args = KVec::with_capacity_in(args.len().saturating_sub(pos), &budget)?;
    let mut cmd_str = KBytes::new_in(&budget);
    let need_cmd_str = final_mode == MODE_VERBOSE
        || (final_mode == MODE_FORMAT && fmt_idx.and_then(|i| args.get(i)).is_some_and(|f| uses_cmd(f.as_slice())));
    let cap = ctx.limits().vals[I_STRING_LENGTH];
    for (idx, arg) in args.as_mut_slice().get_mut(pos..).unwrap_or(&mut []).iter_mut().enumerate() {
        if need_cmd_str {
            if idx > 0 { push_bounded(&mut cmd_str, b" ", cap)?; }
            push_bounded(&mut cmd_str, arg.as_slice(), cap)?;
        }
        cmd_args.try_push(core::mem::replace(arg, KBytes::new_in(&budget)))?;
    }
    let mut take_arg = |idx: Option<usize>| {
        let empty = KBytes::new_in(&budget);
        idx.and_then(|i| args.get_mut(i)).map_or(empty, |arg| {
            core::mem::replace(arg, KBytes::new_in(&budget))
        })
    };
    let output = take_arg(out_idx);
    let format = take_arg(fmt_idx.filter(|_| final_mode == MODE_FORMAT));
    let frame = VfsAccess {
        req: Req::Stat(false),
        a: output, b: format, data: cmd_str, report: KBytes::new_in(&budget), out: KChunks::new_in(&budget),
        pos: ctx.fiber.elapsed_ms, next: 0, wait: Wait::Idle,
        mode: AccessMode::Time { format_mode: final_mode, append, code: 0 },
    };
    let boxed = KBox::try_new_in(frame, &budget).map_err(|(_, e)| e)?;
    ctx.suspend(super::dyn_frame(boxed));
    Ok(CmdPoll::Request { argv: cmd_args, stdin: NestedStdin::Forward })
}

pub(super) fn finish_report(
    access: &mut VfsAccess,
    ctx: &mut CmdCtx<'_>,
    outcome: Option<Outcome<'_>>,
    mode: u8,
    append: bool,
    prev: i32,
) -> Result<CmdPoll, Fail> {
    let code = match outcome { Some(Outcome::CommandExit(c)) => c, _ => prev };
    let elapsed = ctx.fiber.elapsed_ms.wrapping_sub(access.pos);
    let cap = ctx.limits().vals[I_STRING_LENGTH];
    let mut state = access.next;
    let done = if mode == MODE_POSIX {
        charge(ctx, 1)?;
        push_pipeline_report(elapsed, true, &mut access.report)?;
        true
    } else {
        let fmt = match mode { MODE_VERBOSE => VERBOSE, MODE_FORMAT => access.b.as_slice(), _ => DEFAULT };
        render_format(fmt, elapsed, access.data.as_slice(), cap, &mut access.report, &mut state, ctx)?
    };
    if !done {
        access.next = state;
        access.mode = AccessMode::Time { format_mode: mode, append, code };
        return Ok(CmdPoll::Yield);
    }
    if !access.a.is_empty() {
        let write = VfsAccess::write_all(ctx, &access.a, &access.report, append, true, None, None)?;
        *access = write;
        access.mode = AccessMode::TimeWrite(code);
        return poll_report_write(access, ctx, None, code);
    }
    support::check_out_len(ctx, "time", access.report.len() as u64)?;
    ctx.stderr(&access.report)?;
    Ok(CmdPoll::Done(code))
}

pub(super) fn poll_report_write(
    access: &mut VfsAccess,
    ctx: &mut CmdCtx<'_>,
    outcome: Option<Outcome<'_>>,
    status: i32,
) -> Result<CmdPoll, Fail> {
    match access.poll(ctx, outcome)? {
        VfsPoll::Pending(poll) => Ok(poll),
        VfsPoll::Ready(result) => {
            drop(result);
            Ok(CmdPoll::Done(status))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::push_pipeline_report;
    use crate::fiber::{Fiber, Opts, Status, Step};
    use crate::fs::{Op, Vfs};
    use crate::mem::{Budget, KBytes, KRc, LimitId};
    use crate::shell::{Config, Shell};
    use std::{string::String, vec::Vec};

    const CEIL: u64 = 1 << 30;
    type Res = Result<(), String>;

    fn eq<T: PartialEq + core::fmt::Debug>(got: T, want: T, tag: &str) -> Res {
        if got == want { Ok(()) } else { Err(std::format!("{tag}: got {got:?}, want {want:?}")) }
    }

    fn run_script(script: &str, overrides: &[(&str, u64)], fuel: u64) -> Result<(i32, Status, Option<String>, String, String, KRc<Vfs>), String> {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?, &meta)
            .map_err(|_| String::from("vfs"))?;
        let cfg = Config { profile: 1, overrides, env: &[(b"PATH", b"/usr/bin:/bin", true)], ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs.clone(), &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?, &meta)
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
            vfs,
        ))
    }

    #[test]
    fn pipeline_report_formatting() -> Res {
        crate::mem::testing::reset(CEIL);
        let b = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
        for (ms, posix, want) in [
            (0u64, true, "real 0.00\nuser 0.00\nsys 0.00\n"),
            (50, true, "real 0.05\nuser 0.00\nsys 0.00\n"),
            (65_500, true, "real 65.50\nuser 0.00\nsys 0.00\n"),
            (0, false, "\nreal\t0m0.000s\nuser\t0m0.000s\nsys\t0m0.000s\n"),
            (50, false, "\nreal\t0m0.050s\nuser\t0m0.000s\nsys\t0m0.000s\n"),
            (65_005, false, "\nreal\t1m5.005s\nuser\t0m0.000s\nsys\t0m0.000s\n"),
        ] {
            let mut buf = KBytes::new_in(&b);
            push_pipeline_report(ms, posix, &mut buf).map_err(|e| std::format!("{e:?}"))?;
            eq(String::from_utf8_lossy(&buf).as_ref(), want, "report")?;
        }
        Ok(())
    }

    #[test]
    fn virtual_delays_nested_time_and_timeout() -> Res {
        let (c, st, _, _, err, _) = run_script("time sleep 65.5", &[], 1)?;
        eq((c, st, err.as_str()), (0, Status::Completed, "\nreal\t1m5.500s\nuser\t0m0.000s\nsys\t0m0.000s\n"), "kw")?;
        let (c, st, _, _, err, _) = run_script("\"time\" -f '%e|%E' sleep 65.5", &[], 1)?;
        eq((c, st, err.as_str()), (0, Status::Completed, "65.50|1:05.50\n"), "fmt")?;
        let (c, st, _, _, err, _) = run_script("\"time\" -f '%e' timeout 0.05 sleep 1", &[], 1)?;
        eq((c, st, err.as_str()), (124, Status::Completed, "0.05\n"), "outer time")?;
        let (c, st, _, _, err, vfs) = run_script("timeout 0.05 \"time\" -o /no.txt sleep 1", &[], 1)?;
        eq((c, st, err.as_str()), (124, Status::Completed, ""), "inner unwound")?;
        let exists = matches!(vfs.op(Op::Exists(b"/no.txt")), Ok(crate::fs::Ok_::Flag(true)));
        eq(exists, false, "no.txt")?;
        let (c, st, _, _, err, vfs) = run_script("\"time\" -o /a.txt -f '%C:%e' \"time\" -o /b.txt -f '%C:%e' sleep 0.05", &[], 1)?;
        eq((c, st, err.as_str()), (0, Status::Completed, ""), "nested")?;
        for (p, want) in [(b"/a.txt".as_slice(), "time -o /b.txt -f %C:%e sleep 0.05:0.05\n"), (b"/b.txt", "sleep 0.05:0.05\n")] {
            let Ok(crate::fs::Ok_::Data(d)) = vfs.op(Op::ReadFile { path: p, offset: 0, len: 256 }) else {
                return Err(String::from("missing out"));
            };
            eq(String::from_utf8_lossy(&d).as_ref(), want, "nested file")?;
        }
        Ok(())
    }

    #[test]
    fn time_reports_after_elapsed_crosses_u64_boundary() -> Res {
        let (code, status, _, _, stderr, _) = run_script(
            "sleep 18446744073709551615s; \"time\" -f %e sh -c 'time -p sleep 0.05'",
            &[],
            100_000,
        )?;
        eq(
            (code, status, stderr.as_str()),
            (0, Status::Completed, "real 0.05\nuser 0.00\nsys 0.00\n0.05\n"),
            "wraparound",
        )
    }

    #[test]
    fn time_limits_and_silent_write_failure() -> Res {
        let (_, st, lim, _, _, _) = run_script("\"time\" -f '%C' echo 1234567890", &[("maxStringLength", 12)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxStringLength")), "str cap")?;
        let (_, st, lim, _, _, _) = run_script("\"time\" -p true", &[("maxOutputSize", 10)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxOutputSize")), "out cap")?;
        let (c, st, _, _, err, _) = run_script("\"time\" -o /bin -f '%C' sh -c 'exit 7'", &[], 100)?;
        eq((c, st, err.as_str()), (7, Status::Completed, ""), "dir write fail")?;
        // A format without `%C` never joins the command line, so a long command stays under the cap.
        let (c, st, _, _, err, _) = run_script("\"time\" -f '%M' true 1234567890", &[("maxStringLength", 12)], 100)?;
        eq((c, st, err.as_str()), (0, Status::Completed, "0\n"), "no cmd join")?;
        let (c, st, _, _, err, _) = run_script("\"time\" -f '%%M' true 1234567890", &[("maxStringLength", 12)], 100)?;
        eq((c, st, err.as_str()), (0, Status::Completed, "%0\n"), "escaped M")?;
        // `%%` rescans its second `%`, so `%%C` does expand the command line.
        let (c, st, _, _, err, _) = run_script("\"time\" -f '%%C' true", &[("maxStringLength", 12)], 100)?;
        eq((c, st, err.as_str()), (0, Status::Completed, "%true\n"), "escaped C")?;
        Ok(())
    }

    /// A 300-directive format, with fuel 1 so that the report resumes across many polls.
    fn long_format(step: &str) -> String {
        let mut fmt = String::new();
        for _ in 0..300 {
            fmt.push_str(step);
        }
        fmt
    }

    #[test]
    fn long_formats_resume_across_polls_and_keep_their_bytes() -> Res {
        let fmt = long_format("%e%M|");
        let want = std::format!("{}0.500|\n", "0.500|".repeat(299));
        let (c, st, _, _, err, _) = run_script(&std::format!("\"time\" -f '{fmt}' sleep 0.5"), &[], 1)?;
        eq((c, st, err.as_str()), (0, Status::Completed, want.as_str()), "resumed")?;
        let (c, st, _, _, err, vfs) = run_script(&std::format!("\"time\" -o /long.txt -f '{fmt}' sleep 0.5"), &[], 1)?;
        eq((c, st, err.as_str()), (0, Status::Completed, ""), "resumed write")?;
        let Ok(crate::fs::Ok_::Data(d)) = vfs.op(Op::ReadFile { path: b"/long.txt", offset: 0, len: 8192 }) else {
            return Err(String::from("missing out"));
        };
        eq(String::from_utf8_lossy(&d).as_ref(), want.as_str(), "written")?;
        Ok(())
    }

    #[test]
    fn long_formats_are_metered_before_the_string_limit() -> Res {
        let fmt = "%M".repeat(4096);
        let (_, st, lim, _, _, _) = run_script(&std::format!("\"time\" -f '{fmt}' sleep 0"), &[("maxWorkUnits", 1_000)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxWorkUnits")), "metered")?;
        // 500 `%E` directives format 3.5 KiB, then `%C` pushes a 600-byte command line past a 4 KiB cap.
        let cmd = "x".repeat(600);
        let script = std::format!("\"time\" -f '{}%C' true {cmd}", "%E".repeat(500));
        let (_, st, lim, _, _, _) = run_script(&script, &[("maxStringLength", 4096), ("maxWorkUnits", 120)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxWorkUnits")), "charged first")?;
        let (_, st, lim, _, _, _) = run_script(&script, &[("maxStringLength", 4096)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxStringLength")), "str cap")?;
        Ok(())
    }

    #[test]
    fn yields_keep_the_timed_status_and_the_complete_report() -> Res {
        // A 600-byte literal renders in several BYTE_CHUNK steps, each forcing a poll with fuel 1.
        let literal = "a".repeat(600);
        let script = std::format!("\"time\" -f '{literal}' sh -c 'exit 7'");
        let want = std::format!("{literal}\n");
        let (c, st, _, _, err, _) = run_script(&script, &[], 1)?;
        eq((c, st, err.as_str()), (7, Status::Completed, want.as_str()), "literal yields")?;
        // Each `%C` copies its command line in chunks, yielding between them.
        let arg = "x".repeat(600);
        let joined = std::format!("sh -c exit 7 {arg}");
        let script = std::format!("\"time\" -f '%C%C' sh -c 'exit 7' {arg}");
        let want = std::format!("{joined}{joined}\n");
        let (c, st, _, _, err, _) = run_script(&script, &[], 1)?;
        eq((c, st, err.as_str()), (7, Status::Completed, want.as_str()), "cmd yields")?;
        Ok(())
    }

    #[test]
    fn cmd_expansion_is_charged_before_the_failing_chunk_is_copied() -> Res {
        // 550 `%E` directives render 3,850 bytes; the first 256-byte `%C` chunk would take the
        // report past the 4,096 cap. Budget 571 runs out on that chunk's charge, before its copy.
        let cmd = "x".repeat(600);
        let script = std::format!("\"time\" -f '{}%C' true {cmd}", "%E".repeat(550));
        let (_, st, lim, _, _, _) = run_script(&script, &[("maxStringLength", 4096), ("maxWorkUnits", 571)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxWorkUnits")), "charged first")?;
        let (_, st, lim, _, _, _) = run_script(&script, &[("maxStringLength", 4096), ("maxWorkUnits", 572)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxStringLength")), "str cap")?;
        Ok(())
    }
}
