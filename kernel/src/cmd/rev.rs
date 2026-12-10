use super::support::{self, lines::{is_text, ix_at, ix_count, line_bytes, LineFrame, K_REV}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::TryClone;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "rev", kind: CommandKind::Standard, flags: &[], start }];

const HELP: &str = "rev - reverse lines characterwise\n\nUsage: rev [file ...]\n\nDescription:\n  Copies the specified files to standard output, reversing the order of characters in every line. If no files are specified, standard input is read.\n\nExamples:\n  echo 'hello' | rev     # Output: olleh\n  rev file.txt           # Reverse each line in file\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut after_dd = false;
    for arg in args.iter() {
        let w = arg.as_slice();
        if !after_dd && w == b"--" { after_dd = true; continue; }
        if !after_dd && w.starts_with(b"--") { return support::unknown_option(ctx, "rev", w); }
        if !after_dd && w.len() > 1 && w.first() == Some(&b'-') {
            support::write_stderr_parts(ctx, &[b"rev: invalid option -- '", w.get(1..).unwrap_or(b""), b"'\n"])?;
            return Ok(CmdPoll::Done(1));
        }
        operands.try_push(arg.try_clone()?)?;
    }
    let inputs = Inputs::new(ctx, "rev", operands, Dash::Stdin)?;
    let mut frame = LineFrame::new(K_REV, inputs, ctx.live_budget());
    let poll = <LineFrame as super::CmdFrame>::resume(&mut frame, ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = match KBox::try_new_in(frame, ctx.live_budget()) { Ok(b) => b, Err((mut back, e)) => { back.drop_fields(); return Err(Fail::Mem(e)); } };
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn has_bom(data: &KChunks) -> bool {
    let mut b = [0u8; 3];
    data.read_at(0, &mut b) == 3 && b == [0xEF, 0xBB, 0xBF]
}

#[inline(never)]
pub(crate) fn resume(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
    if f.phase == 0 {
        if let Some(poll) = f.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
        f.phase = 1;
    }
    if f.phase == 1 {
        while f.ensure_lines(ctx, f.idx)? {
            if f.li == 0 && f.lines_for == f.idx {
                if let Some(inp) = f.inputs.inputs().get(f.idx) { f.text = is_text(&inp.data, &mut |u| ctx.charge_work(u))?; }
            }
            while f.li < ix_count(&f.lines) {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let Some(mut ix) = ix_at(&f.lines, f.li) else { break; };
                let Some(inp) = f.inputs.inputs().get(f.idx) else { break; };
                if f.li == 0 && f.text && has_bom(&inp.data) { ix.start = ix.start.saturating_add(3).min(ix.end); }
                line_bytes(&inp.data, &ix, &mut f.line)?;
                ctx.charge_work(1u64.saturating_add((ix.end.saturating_sub(ix.start)).div_ceil(256)))?;
                if f.text {
                    f.starts.clear();
                    for (p, &b) in f.line.iter().enumerate() {
                        if (b & 0xC0) != 0x80 { f.starts.try_push(p)?; }
                    }
                    for &s in f.starts.iter().rev() {
                        let e = f.line.iter().skip(s.saturating_add(1)).position(|&b| (b & 0xC0) != 0x80).map_or(f.line.len(), |r| s.saturating_add(1).saturating_add(r));
                        f.out_buf.try_append(f.line.get(s..e).unwrap_or(b""))?;
                    }
                } else {
                    for &b in f.line.iter().rev() { f.out_buf.try_append(&[b])?; }
                }
                if ix.had_nl { f.out_buf.try_append(b"\n")?; }
                f.li = f.li.saturating_add(1);
            }
            f.idx = f.idx.saturating_add(1);
            f.li = 0;
        }
        let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
        let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
        if f.out_buf.len() > cap { return Err(support::limit(ctx, "rev", "output size", cap, true, cname)); }
        if !ctx.fiber.out_len_ok(f.out_buf.len()) { return Err(Fail::Output); }
        f.phase = 2;
    }
    if matches!(support::flush_chunks(ctx, &f.out_buf, &mut f.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
    f.inputs.write_failures(ctx)?;
    Ok(CmdPoll::Done(i32::from(f.inputs.any_failed())))
}
