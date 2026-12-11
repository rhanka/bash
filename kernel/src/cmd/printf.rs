use super::{CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::BYTE_CHUNK;
use crate::format::{
    resume_format_escapes, resume_printf, FormatEscapeState, FormatLimitKind, PrintfOpts, PrintfOutput, PrintfState,
};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::KString;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "printf",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if args.is_empty() {
        ctx.stderr(b"printf: usage: printf format [arguments]\n")?;
        return Ok(CmdPoll::Done(2));
    }
    let mut frame = Printf {
        args, escape_state: None, state: None,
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
        now_sec: 0,
        start_sec: 0,
        max_output_bytes: string_cap.min(output_cap) as usize,
    };
    let mut work_exceeded = false;
    let mut work = |units| fiber.charge_work(units).map_err(|_| work_exceeded = true);
    let result = (|| {
        let Some((format, values)) = frame.args.split_first_mut() else { return Ok(None) };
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
    if frame.written == 0 && !ctx.fiber.out_len_ok(stdout.len() as u64) {
        return Err(Fail::Output);
    }
    while frame.written < stdout.len() {
        if ctx.should_yield() {
            return Ok(CmdPoll::Yield);
        }
        let end = (frame.written + BYTE_CHUNK).min(stdout.len());
        ctx.stdout(&stdout[frame.written..end])?;
        frame.written = end;
    }
    let mut offset = frame.written - stdout.len();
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
    Ok(CmdPoll::Done(i32::from(frame.had_error)))
}
