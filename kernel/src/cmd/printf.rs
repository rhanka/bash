use super::{
    support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome,
};
use crate::fiber::{PlainAssign, BYTE_CHUNK};
use crate::format::{
    resume_format_escapes, resume_printf, FormatEscapeState, FormatLimitKind, PrintfOpts, PrintfOutput, PrintfState,
};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{KString, TryClone};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "printf",
    kind: CommandKind::Standard,
    flags: &["-v"],
    start,
}];

const HELP: &str = "printf - format and print data\n\nUsage: printf [-v var] FORMAT [ARGUMENT...]\n\nOptions:\n      -v var     assign the output to shell variable VAR rather than display it\n      --help     display this help and exit\n\nNotes:\n  FORMAT controls the output like in C printf.\n  Escape sequences: \\n (newline), \\t (tab), \\\\ (backslash)\n  Format specifiers: %s (string), %d (integer), %f (float), %x (hex), %o (octal), %% (literal %)\n  Width and precision: %10s (width 10), %.2f (2 decimal places), %010d (zero-padded)\n  Flags: %- (left-justify), %+ (show sign), %0 (zero-pad)\n";

fn valid_ident(name: &[u8]) -> bool {
    let mut iter = name.iter();
    match iter.next() {
        Some(&b) if b.is_ascii_alphabetic() || b == b'_' => {}
        _ => return false,
    }
    iter.all(|&b| b.is_ascii_alphanumeric() || b == b'_')
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let mut var_name: Option<KBytes> = None;
    let mut fmt_idx = 0usize;
    if args.first().is_some_and(|arg| arg.as_slice() == b"-v") {
        let Some(name) = args.get(1) else {
            return support::usage_error(ctx, "printf", b"-v: option requires an argument", 1);
        };
        if !valid_ident(name.as_slice()) {
            let mut msg = KBytes::with_capacity_in(name.len() + 24, ctx.live_budget())?;
            msg.try_push(b'`')?;
            msg.try_extend_from_slice(name.as_slice())?;
            msg.try_extend_from_slice(b"': not a valid identifier")?;
            return support::usage_error(ctx, "printf", &msg, 2);
        }
        var_name = Some(name.try_clone()?);
        fmt_idx = 2;
        if args.get(fmt_idx).is_some_and(|arg| arg.as_slice() == b"--") {
            fmt_idx += 1;
        }
    } else if args.first().is_some_and(|arg| arg.as_slice() == b"--") {
        fmt_idx = 1;
    }
    if args.get(fmt_idx).is_none() {
        // The pilot's bare `printf` is status 2; a consumed `-v` or `--`
        // with no format left is status 1 (recorded oracle rows).
        let status = if args.is_empty() { 2 } else { 1 };
        ctx.stderr(b"printf: usage: printf format [arguments]\n")?;
        return Ok(CmdPoll::Done(status));
    }
    let mut frame = Printf {
        args, fmt_idx, var_name, escape_state: None, state: None,
        bytes: KBytes::new_in(ctx.live_budget()), diagnostic: KString::new_in(ctx.live_budget()),
        had_error: false, ready: false, written: 0,
    };
    let poll = frame.resume(ctx, None)?;
    if matches!(poll, CmdPoll::Yield) {
        let frame = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(crate::kbox_unsize!(frame, dyn CmdFrame));
    }
    Ok(poll)
}

struct Printf {
    args: KVec<KBytes>,
    fmt_idx: usize,
    var_name: Option<KBytes>,
    escape_state: Option<FormatEscapeState>,
    state: Option<PrintfState>,
    bytes: KBytes,
    diagnostic: KString,
    had_error: bool,
    ready: bool,
    written: usize,
}

impl CmdFrame for Printf {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        resume(ctx, self)
    }
}

fn resume(ctx: &mut CmdCtx<'_>, frame: &mut Printf) -> Result<CmdPoll, Fail> {
    if frame.ready {
        return flush(ctx, frame);
    }
    let fiber = &*ctx.fiber;
    let budget = ctx.live_budget();
    let string_cap = ctx.limits().vals[I_STRING_LENGTH].min(usize::MAX as u64);
    let output_cap = ctx.limits().vals[I_OUTPUT_SIZE];
    let opts = PrintfOpts {
        tz: fiber.env.get(b"TZ").map(|tz| tz.value.as_slice()),
        now_sec: (ctx.virt_ms() / 1000) as i64,
        start_sec: 0,
        max_output_bytes: string_cap.min(output_cap) as usize,
    };
    let mut work_exceeded = false;
    let mut work = |units| fiber.charge_work(units).map_err(|_| work_exceeded = true);
    let result = (|| {
        let Some(rest) = frame.args.get_mut(frame.fmt_idx..) else { return Ok(None) };
        let Some((format, values)) = rest.split_first_mut() else { return Ok(None) };
        let ready = || !ctx.should_yield();
        if frame.state.is_none() {
            let Some(decoded) = resume_format_escapes(
                format, string_cap as usize, budget, &mut work, &mut frame.escape_state, ready,
            )? else {
                return Ok(None);
            };
            *format = decoded;
        }
        resume_printf(format, values, &opts, budget, &mut work, &mut frame.state, ready)
    })();
    let Some(result) = result.map_err(|err| match err {
        _ if work_exceeded => Fail::Work,
        FormatLimitKind::Mem(err) => Fail::Mem(err),
        FormatLimitKind::EscapedStringSize { .. } => Fail::StringLength,
        _ if string_cap < output_cap => Fail::StringLength,
        _ => Fail::Output,
    })? else {
        return Ok(CmdPoll::Yield);
    };
    // Store the finished output fields directly (no Option<PrintfOutput> frame slot, r10).
    let PrintfOutput { bytes, had_error, stderr, stopped: _ } = result;
    frame.bytes = bytes;
    frame.diagnostic = stderr;
    frame.had_error = had_error;
    frame.ready = true;
    flush(ctx, frame)
}

fn flush(ctx: &mut CmdCtx<'_>, frame: &mut Printf) -> Result<CmdPoll, Fail> {
    while !frame.args.is_empty() {
        if ctx.should_yield() {
            return Ok(CmdPoll::Yield);
        }
        frame.args.pop();
    }
    frame.args.shrink_to_fit();
    if !frame.ready { return Err(Fail::Output); }
    let stdout = frame.bytes.as_slice();
    let stderr = frame.diagnostic.as_bytes();
    let to_var = frame.var_name.is_some();
    if !to_var && frame.written == 0 && !ctx.fiber.out_len_ok(stdout.len() as u64) {
        return Err(Fail::Output);
    }
    if !to_var {
        while frame.written < stdout.len() {
            if ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            let end = (frame.written + BYTE_CHUNK).min(stdout.len());
            ctx.stdout(&stdout[frame.written..end])?;
            frame.written = end;
        }
    }
    let mut offset = if to_var { frame.written } else { frame.written - stdout.len() };
    if offset == 0 && !ctx.fiber.out_len_ok(stderr.len() as u64) {
        return Err(Fail::Output);
    }
    while offset < stderr.len() {
        if ctx.should_yield() {
            return Ok(CmdPoll::Yield);
        }
        let end = (offset + BYTE_CHUNK).min(stderr.len());
        ctx.stderr(&stderr[offset..end])?;
        frame.written += end - offset;
        offset = end;
    }
    if let Some(name) = frame.var_name.as_ref() {
        match ctx.fiber.assign_from_command(name.as_slice(), stdout)? {
            PlainAssign::Done => {}
            PlainAssign::Circular => {
                let mut msg = KBytes::with_capacity_in(name.len() + 26, ctx.live_budget())?;
                msg.try_extend_from_slice(name.as_slice())?;
                msg.try_extend_from_slice(b": circular name reference")?;
                return support::usage_error(ctx, "printf", &msg, 1);
            }
            PlainAssign::Readonly(base) => {
                let mut msg = KBytes::with_capacity_in(base.len() + 20, ctx.live_budget())?;
                msg.try_extend_from_slice(base.as_slice())?;
                msg.try_extend_from_slice(b": readonly variable")?;
                return support::usage_error(ctx, "printf", &msg, 1);
            }
        }
    }
    Ok(CmdPoll::Done(i32::from(frame.had_error)))
}
