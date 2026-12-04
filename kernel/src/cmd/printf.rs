use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};
use crate::format::{format_printf, FormatLimitKind, PrintfOpts};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "printf",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let Some((format, values)) = args.split_first() else {
        ctx.stderr(b"printf: usage: printf format [arguments]\n")?;
        return Ok(CmdPoll::Done(2));
    };
    let fiber = &*ctx.fiber;
    let budget = ctx.live_budget();
    let mut values_bytes = KVec::with_capacity_in(values.len(), budget)?;
    for value in values {
        fiber.charge_work((value.len() as u64).div_ceil(64).max(1))?;
        values_bytes.try_push(value.as_slice())?;
    }

    let string_cap = ctx.limits().vals[I_STRING_LENGTH];
    let output_cap = ctx.limits().vals[I_OUTPUT_SIZE];
    let opts = PrintfOpts {
        tz: fiber.env.get(b"TZ").map(|tz| tz.value.as_slice()),
        now_sec: 0,
        start_sec: 0,
        max_output_bytes: string_cap.min(output_cap).min(usize::MAX as u64) as usize,
    };
    let mut work_exceeded = false;
    let result = format_printf(format, &values_bytes, &opts, budget, &mut |units| {
        fiber.charge_work(units).map_err(|_| work_exceeded = true)
    });
    let result = result.map_err(|err| match err {
        _ if work_exceeded => Fail::Work,
        FormatLimitKind::Mem(err) => Fail::Mem(err),
        _ if string_cap < output_cap => Fail::StringLength,
        _ => Fail::Output,
    })?;
    ctx.stdout(&result.bytes)?;
    ctx.stderr(result.stderr.as_bytes())?;
    Ok(CmdPoll::Done(i32::from(result.had_error)))
}
