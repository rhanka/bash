use super::{
    support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome,
};
use crate::fiber::BYTE_CHUNK;
use crate::format::{
    resume_format_escapes, resume_printf, FormatEscapeState, FormatLimitKind, PrintfOpts, PrintfOutput, PrintfState,
};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::KString;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "printf",
    kind: CommandKind::Standard,
    flags: &["-v"],
    start,
}];

const HELP: &str = "printf - format and print data\n\nUsage: printf [-v var] FORMAT [ARGUMENT...]\n\nOptions:\n      -v var     assign the output to shell variable VAR rather than display it\n      --help     display this help and exit\n\nNotes:\n  FORMAT controls the output like in C printf.\n  Escape sequences: \\n (newline), \\t (tab), \\\\ (backslash)\n  Format specifiers: %s (string), %d (integer), %f (float), %x (hex), %o (octal), %% (literal %)\n  Width and precision: %10s (width 10), %.2f (2 decimal places), %010d (zero-padded)\n  Flags: %- (left-justify), %+ (show sign), %0 (zero-pad)\n";

/// `[A-Za-z_][A-Za-z0-9_]*`, byte-wise (spec §5.11).
fn valid_ident(name: &[u8]) -> bool {
    match name.split_first() {
        Some((&first, rest)) => {
            (first.is_ascii_alphabetic() || first == b'_')
                && rest.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_')
        }
        None => false,
    }
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    // `-v` is an option only as the first word; `--` may stand instead of, or after, the pair.
    let mut to_var = false;
    let mut fmt_idx = 0usize;
    if args.first().is_some_and(|arg| arg.as_slice() == b"-v") {
        let Some(name) = args.get(1) else {
            return support::usage_error(ctx, "printf", b"-v: option requires an argument", 1);
        };
        if !valid_ident(name.as_slice()) {
            support::write_stderr_parts(ctx, &[b"printf: `", name.as_slice(), b"': not a valid identifier\n"])?;
            return Ok(CmdPoll::Done(2));
        }
        to_var = true;
        fmt_idx = 2;
        if args.get(fmt_idx).is_some_and(|arg| arg.as_slice() == b"--") { fmt_idx += 1; }
    } else if args.first().is_some_and(|arg| arg.as_slice() == b"--") {
        fmt_idx = 1;
    }
    if args.get(fmt_idx).is_none() {
        // A wholly bare `printf` keeps the pilot's status 2; a consumed `-v` or `--` is 1 (E21).
        let status = if args.is_empty() { 2 } else { 1 };
        ctx.stderr(b"printf: usage: printf format [arguments]\n")?;
        return Ok(CmdPoll::Done(status));
    }
    let mut frame = Printf {
        args, fmt_idx, to_var, escape_state: None, state: None,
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
    /// Index of the FORMAT word: 0, or past a leading `-v NAME` and an optional `--`.
    fmt_idx: usize,
    /// `-v`: the output is assigned to `args[1]` instead of written to stdout.
    to_var: bool,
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
    // Keep the output fields in the frame (no Option slot).
    let PrintfOutput { bytes, had_error, stderr, stopped: _ } = result;
    frame.bytes = bytes;
    frame.diagnostic = stderr;
    frame.had_error = had_error;
    frame.ready = true;
    flush(ctx, frame)
}

fn flush(ctx: &mut CmdCtx<'_>, frame: &mut Printf) -> Result<CmdPoll, Fail> {
    // A `-v` frame keeps its words: `args[1]` is the name the assignment below writes.
    if !frame.to_var {
        while !frame.args.is_empty() {
            if ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            frame.args.pop();
        }
        frame.args.shrink_to_fit();
    }
    if !frame.ready { return Err(Fail::Output); }
    let stdout = frame.bytes.as_slice();
    let stderr = frame.diagnostic.as_bytes();
    if !frame.to_var && frame.written == 0 && !ctx.fiber.out_len_ok(stdout.len() as u64) {
        return Err(Fail::Output);
    }
    if !frame.to_var {
        while frame.written < stdout.len() {
            if ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            let end = (frame.written + BYTE_CHUNK).min(stdout.len());
            ctx.stdout(&stdout[frame.written..end])?;
            frame.written = end;
        }
    }
    let mut offset = frame.written - if frame.to_var { 0 } else { stdout.len() };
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
    // Assign after the formatting diagnostics.
    if let Some(name) = frame.args.get(1).filter(|_| frame.to_var) {
        if !assign(ctx, name, stdout)? {
            return Ok(CmdPoll::Done(1));
        }
    }
    Ok(CmdPoll::Done(i32::from(frame.had_error)))
}

#[inline(never)]
fn assign(ctx: &mut CmdCtx<'_>, name: &[u8], value: &[u8]) -> Result<bool, Fail> {
    match ctx.fiber.assign_from_command(name, value) {
        Ok(true) => return Ok(true),
        Ok(false) => support::write_stderr_parts(ctx, &[b"printf: ", name, b": circular name reference\n"])?,
        Err(Fail::Readonly(base)) => {
            support::write_stderr_parts(ctx, &[b"printf: ", &base, b": readonly variable\n"])?;
        }
        Err(error) => return Err(error),
    }
    Ok(false)
}
