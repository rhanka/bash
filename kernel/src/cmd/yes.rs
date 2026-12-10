use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes,
    KVec, Outcome,
};
use crate::fiber::BYTE_CHUNK;
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "yes",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

const HELP: &str = "yes - output a string repeatedly\n\nUsage: yes [STRING]...\n\nDescription:\n  Repeatedly output a line with all specified STRING(s), or 'y'.\n\nOptions:\n      --help  display this help and exit\n\nNotes:\n  Real yes writes until its reader goes away. Pipelines here are not\n  streaming — a stage runs to completion before the next one starts — so\n  yes stops on its own after executionLimits.maxLoopIterations lines, or\n  earlier if the repeated line would exceed the output size limit.\n  `yes | head -3` therefore behaves as expected; an unbounded consumer\n  sees a finite stream.\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let budget = ctx.live_budget().clone();
    let mut words: KVec<usize> = KVec::new_in(&budget);
    let mut after_dd = false;
    for (i, arg) in args.iter().enumerate() {
        let w = arg.as_slice();
        if !after_dd {
            if w == b"--" {
                after_dd = true;
                continue;
            }
            if w.starts_with(b"--") {
                return support::unknown_option(ctx, "yes", w);
            }
            if w.len() > 1 && w.starts_with(b"-") {
                return support::invalid_bundle_opt(ctx, "yes", w.get(1..).unwrap_or(b""));
            }
        }
        words.try_push(i)?;
    }
    let mut line = KBytes::new_in(&budget);
    if words.is_empty() {
        line.try_extend_from_slice(b"y")?;
    } else {
        for (n, &ix) in words.iter().enumerate() {
            if n > 0 { line.try_push(b' ')?; }
            let word = args.get(ix).map_or(b"".as_slice(), KBytes::as_slice);
            line.try_extend_from_slice(word)?;
        }
    }
    line.try_push(b'\n')?;
    let line_len = line.len() as u64;
    let (max_out, max_str) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
    let cap = max_out.min(max_str);
    let max_loop = crate::limits::index_of("maxLoopIterations")
        .and_then(|ix| ctx.limits().vals.get(ix).copied())
        .unwrap_or(u64::MAX);
    let count = max_loop.min(cap / line_len.max(1));
    if count == 0 {
        let (cap_now, lim) = if max_out <= max_str {
            (max_out, "maxOutputSize")
        } else {
            (max_str, "maxStringLength")
        };
        return Err(support::limit(ctx, "yes", "output size", cap_now, true, lim));
    }
    let total = count * line_len;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
    let mut frame = Yes { line, remaining: count, pos: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

struct Yes { line: KBytes, remaining: u64, pos: usize }

impl CmdFrame for Yes {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let mut buf = [0u8; BYTE_CHUNK];
        while self.remaining > 0 {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            let mut n = 0usize;
            while n < BYTE_CHUNK && self.remaining > 0 {
                let src = self.line.get(self.pos..).unwrap_or(b"");
                let take = src.len().min(BYTE_CHUNK - n);
                if take == 0 { break; }
                if let Some(dst) = buf.get_mut(n..n + take) {
                    dst.copy_from_slice(src.get(..take).unwrap_or(b""));
                }
                n += take;
                self.pos += take;
                if self.pos >= self.line.len() {
                    self.pos = 0;
                    self.remaining = self.remaining.saturating_sub(1);
                }
            }
            if n == 0 { break; }
            ctx.charge_work(1)?;
            if let Some(chunk) = buf.get(..n) { ctx.stdout(chunk)?; }
        }
        Ok(CmdPoll::Done(0))
    }
}
