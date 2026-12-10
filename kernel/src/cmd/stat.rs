// `stat` (spec L9b section 5.30) on the shared machine in `cp`.
use super::cmd_cp::{buf_to, Loop, P_ACT, P_DONE};
use super::support::{cp_frame, fs_err, mode_fmt};
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, VfsReply};
use crate::format::civil_from_timestamp;
use crate::fs::{Code, Stat};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "stat", kind: CommandKind::Standard, flags: &["-c", "-L"], start }];
const HELP: &str = "stat - display file or file system status\n\nUsage: stat [OPTION]... FILE...\n\nOptions:\n  -c FORMAT   use the specified FORMAT instead of the default\n      --help  display this help and exit\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let mut format: Option<KBytes> = None;
    let mut operands = KVec::new_in(budget);
    let mut options_done = false;
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        i = i.saturating_add(1);
        if options_done || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(bytes_in(w, budget)?)?;
            continue;
        }
        if w == b"--" { options_done = true; continue; }
        if w.starts_with(b"--") { return support::unknown_option(ctx, "stat", w); }
        if let Some(&b) = w.get(1) {
            if b != b'c' { return support::invalid_bundle_opt(ctx, "stat", w.get(1..).unwrap_or(b"")); }
            match w.get(2..) {
                Some(rest) if !rest.is_empty() => format = Some(bytes_in(rest, budget)?),
                _ => match args.get(i) {
                    Some(next) => {
                        format = Some(bytes_in(next.as_slice(), budget)?);
                        i = i.saturating_add(1);
                    }
                    None => return support::usage_error(ctx, "stat", b"option requires an argument -- 'c'", 1),
                },
            }
        }
    }
    if operands.is_empty() { return support::usage_error(ctx, "stat", b"missing operand", 1); }
    if format.as_ref().map_or(false, |f| f.is_empty()) { format = None; }
    let mut frame = cp_frame(ctx, "stat", 0, operands, false, P_ACT, format)?;
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn push_num(out: &mut KBytes, mut n: u64, base: u64, width: usize) -> Result<(), Fail> {
    let (mut dec, mut oct) = ([0u8; 20], [0u8; 64]);
    let digits: &[u8] = if base == 10 {
        support::fmt_u64(n, &mut dec)
    } else {
        let mut i = oct.len();
        loop {
            i = i.saturating_sub(1);
            if let Some(slot) = oct.get_mut(i) { *slot = b'0' + (n % base) as u8; }
            n /= base;
            if n == 0 { break; }
        }
        oct.get(i..).unwrap_or(b"0")
    };
    for _ in digits.len()..width { out.try_push(b'0')?; }
    out.try_extend_from_slice(digits)?;
    Ok(())
}

#[inline(never)]
fn push_iso(out: &mut KBytes, mtime_ms: i64) -> Result<(), Fail> {
    let (sec, ms) = (mtime_ms.div_euclid(1000), mtime_ms.rem_euclid(1000) as u64);
    let dt = civil_from_timestamp(sec, 0);
    if (0..=9999).contains(&dt.year) {
        push_num(out, dt.year as u64, 10, 4)?;
    } else if dt.year < 0 {
        out.try_push(b'-')?;
        push_num(out, dt.year.unsigned_abs(), 10, 6)?;
    } else {
        out.try_push(b'+')?;
        push_num(out, dt.year as u64, 10, 6)?;
    }
    let fields: [(u64, usize, u8); 6] = [
        (u64::from(dt.month), 2, b'-'), (u64::from(dt.day), 2, b'-'), (u64::from(dt.hour), 2, b'T'),
        (u64::from(dt.minute), 2, b':'), (u64::from(dt.second), 2, b':'), (ms, 3, b'.'),
    ];
    for (v, w, sep) in fields {
        out.try_push(sep)?;
        push_num(out, v, 10, w)?;
    }
    out.try_extend_from_slice(b"Z")?;
    Ok(())
}

/// FORMAT expansion (section 5.30): only `%` plus a table letter is a directive; any
/// other `%` prints literally and the next byte is rescanned from scratch.
fn expand_fmt(temp: &mut KBytes, fmt: &[u8], operand: &[u8], info: &Stat, uid: u64, gid: u64) -> Result<(), Fail> {
    let mut i = 0usize;
    while let Some(&b) = fmt.get(i) {
        if b != b'%' {
            temp.try_push(b)?;
            i = i.saturating_add(1);
            continue;
        }
        match fmt.get(i.saturating_add(1)) {
            None => {
                temp.try_push(b'%')?;
                i = i.saturating_add(1);
            }
            Some(directive) => {
                match directive {
                    b'n' => temp.try_extend_from_slice(operand)?,
                    b'N' => { temp.try_push(b'\'')?; temp.try_extend_from_slice(operand)?; temp.try_push(b'\'')?; }
                    b's' | b'u' | b'g' => push_num(temp, match directive { b's' => info.size, b'u' => uid, _ => gid }, 10, 0)?,
                    b'a' => push_num(temp, u64::from(info.mode), 8, 0)?,
                    b'A' => {
                        let mut mode = [0u8; 10];
                        mode_fmt::mode_string(info.kind, info.mode, &mut mode);
                        temp.try_extend_from_slice(&mode)?;
                    }
                    b'F' => temp.try_extend_from_slice(mode_fmt::kind_words(info.kind).as_bytes())?,
                    b'U' | b'G' => temp.try_extend_from_slice(if *directive == b'U' { b"user" } else { b"group" })?,
                    _ => {
                        temp.try_push(b'%')?;
                        i = i.saturating_add(1);
                        continue;
                    }
                }
                i = i.saturating_add(2);
            }
        }
    }
    Ok(())
}

