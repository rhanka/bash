use super::{CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::format::{
    resume_format_escapes, resume_printf, FormatEscapeState, FormatLimitKind, PrintfOpts, PrintfState,
};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "printf",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let Some((_, values)) = args.split_first() else {
        ctx.stderr(b"printf: usage: printf format [arguments]\n")?;
        return Ok(CmdPoll::Done(2));
    };
    for value in values {
        ctx.charge_work((value.len() as u64).div_ceil(64).max(1))?;
    }
    let mut frame = Printf { args, escape_state: None, state: None };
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
}

impl CmdFrame for Printf {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        resume(ctx, self)
    }
}

fn resume(ctx: &mut CmdCtx<'_>, frame: &mut Printf) -> Result<CmdPoll, Fail> {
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
        let (format, values) = frame.args.split_first_mut().expect("printf has a format");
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
    ctx.stdout(&result.bytes)?;
    ctx.stderr(result.stderr.as_bytes())?;
    Ok(CmdPoll::Done(i32::from(result.had_error)))
}
