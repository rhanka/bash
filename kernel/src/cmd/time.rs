use super::{
    support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec,
    NestedStdin, Outcome, VfsAccess, VfsPoll,
};
use crate::fiber::BYTE_CHUNK;
use crate::limits::I_STRING_LENGTH;
use crate::mem::Budget;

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

#[derive(Clone, Copy)]
struct TimeFrame {
    start_ms: u64,
    mode: u8,
    append: bool,
    has_out: bool,
    writing: bool,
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

fn render_report(mode: u8, elapsed_ms: u64, fmt: &[u8], cmd: &[u8], cap: u64, out: &mut KBytes) -> Result<(), Fail> {
    match mode {
        MODE_POSIX => push_pipeline_report(elapsed_ms, true, out),
        MODE_VERBOSE => render_format(
            b"Command being timed: %C\nElapsed (wall clock) time: %e seconds\nMaximum resident set size (kbytes): %M",
            elapsed_ms, cmd, cap, out,
        ),
        MODE_FORMAT => render_format(fmt, elapsed_ms, cmd, cap, out),
        _ => render_format(b"%e %M", elapsed_ms, cmd, cap, out),
    }
}

fn pack3(a: &[u8], b: &[u8], c: &[u8], budget: &Budget) -> Result<KBytes, Fail> {
    let total = 12usize.saturating_add(a.len()).saturating_add(b.len()).saturating_add(c.len());
    let mut out = KBytes::with_capacity_in(total, budget)?;
    for part in [a, b, c] { out.try_extend_from_slice(&(part.len() as u32).to_le_bytes())?; }
    out.try_extend_from_slice(a)?;
    out.try_extend_from_slice(b)?;
    out.try_extend_from_slice(c)?;
    Ok(out)
}

fn unpack3(buf: &[u8]) -> (&[u8], &[u8], &[u8]) {
    let len_at = |off: usize| -> usize {
        buf.get(off..off + 4).and_then(|s| <[u8; 4]>::try_from(s).ok()).map_or(0, |b| u32::from_le_bytes(b) as usize)
    };
    let (l0, l1, l2) = (len_at(0), len_at(4), len_at(8));
    let (p0, p1) = (12usize, 12usize.saturating_add(l0));
    let (p2, p3) = (p1.saturating_add(l1), p1.saturating_add(l1).saturating_add(l2));
    (buf.get(p0..p1).unwrap_or(b""), buf.get(p1..p2).unwrap_or(b""), buf.get(p2..p3).unwrap_or(b""))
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
    let need_cmd_str = final_mode == MODE_VERBOSE || final_mode == MODE_FORMAT;
    let cap = ctx.limits().vals[I_STRING_LENGTH];
    for (idx, arg) in args.as_mut_slice().get_mut(pos..).unwrap_or(&mut []).iter_mut().enumerate() {
        if need_cmd_str {
            if idx > 0 { push_bounded(&mut cmd_str, b" ", cap)?; }
            push_bounded(&mut cmd_str, arg.as_slice(), cap)?;
        }
        cmd_args.try_push(core::mem::replace(arg, KBytes::new_in(&budget)))?;
    }
    if out_idx.is_some() || need_cmd_str {
        let out_file = out_idx.and_then(|k| args.get(k)).map(KBytes::as_slice).unwrap_or(b"");
        let fmt = if final_mode == MODE_FORMAT { fmt_idx.and_then(|k| args.get(k)).map(KBytes::as_slice).unwrap_or(b"") } else { b"" };
        ctx.fiber.script = Some(pack3(out_file, fmt, &cmd_str, &budget)?);
        ctx.fiber.script_mode = 0;
    }
    let frame = TimeFrame {
        start_ms: ctx.elapsed_ms(), mode: final_mode, append, has_out: out_idx.is_some(), writing: false, status: 0,
    };
    let boxed = KBox::try_new_in(frame, &budget).map_err(|(_, e)| e)?;
    ctx.suspend(super::dyn_frame(boxed));
    Ok(CmdPoll::Request { argv: cmd_args, stdin: NestedStdin::Forward })
}

impl CmdFrame for TimeFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.writing {
            let Some(mut vfs) = ctx.fiber.time_vfs.take() else { return Ok(CmdPoll::Done(self.status)); };
            return match vfs.poll(ctx, outcome)? {
                VfsPoll::Pending(p) => { ctx.fiber.time_vfs = Some(vfs); Ok(p) }
                VfsPoll::Ready(res) => { drop(res); Ok(CmdPoll::Done(self.status)) }
            };
        }
        let code = match outcome { Some(Outcome::CommandExit(c)) => c, _ => 0 };
        let elapsed = ctx.elapsed_ms().saturating_sub(self.start_ms);
        let packed = ctx.fiber.script.take();
        let (out_file, fmt, cmd_str) = unpack3(packed.as_deref().unwrap_or(b""));
        let mut report = KBytes::new_in(ctx.live_budget());
        render_report(self.mode, elapsed, fmt, cmd_str, ctx.limits().vals[I_STRING_LENGTH], &mut report)?;
        ctx.charge_work((report.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
        if self.has_out && !out_file.is_empty() {
            let mut vfs = VfsAccess::write_all(ctx, out_file, &report, self.append, true, None, None)?;
            return match vfs.poll(ctx, None)? {
                VfsPoll::Pending(p) => {
                    ctx.fiber.time_vfs = Some(vfs);
                    self.writing = true;
                    self.status = code;
                    Ok(p)
                }
                VfsPoll::Ready(res) => { drop(res); Ok(CmdPoll::Done(code)) }
            };
        }
        support::check_out_len(ctx, "time", report.len() as u64)?;
        ctx.stderr(&report)?;
        Ok(CmdPoll::Done(code))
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
    fn time_limits_and_silent_write_failure() -> Res {
        let (_, st, lim, _, _, _) = run_script("\"time\" -f '%C' echo 1234567890", &[("maxStringLength", 12)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxStringLength")), "str cap")?;
        let (_, st, lim, _, _, _) = run_script("\"time\" -p true", &[("maxOutputSize", 10)], 100)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxOutputSize")), "out cap")?;
        let (c, st, _, _, err, _) = run_script("\"time\" -o /bin -f '%C' sh -c 'exit 7'", &[], 100)?;
        eq((c, st, err.as_str()), (7, Status::Completed, ""), "dir write fail")?;
        Ok(())
    }
}
