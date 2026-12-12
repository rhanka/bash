use super::support::{self, lines::{index_into, ix_at, ix_count, line_bytes, line_frame, LineFrame, LineIx, K_PASTE}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::mem::TryClone;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "paste", kind: CommandKind::Standard, flags: &["-d", "-s"], start }];

const HELP: &str = "paste - merge lines of files\n\nUsage: paste [OPTION]... [FILE]...\n\nDescription:\n  Write lines consisting of the sequentially corresponding lines from\n  each FILE, separated by TABs, to standard output.\n\n  With no FILE, or when FILE is -, read standard input.\n\nOptions:\n  -d, --delimiters=LIST   reuse characters from LIST instead of TABs\n  -s, --serial            paste one file at a time instead of in parallel\n      --help              display this help and exit\n\nExamples:\n  paste file1 file2       Merge file1 and file2 side by side\n  paste -d, file1 file2   Use comma as delimiter\n  paste -s file1          Paste all lines of file1 on one line\n  paste - - < file        Paste pairs of lines from file\n";

fn scalar_len(lead: u8) -> usize {
    match lead { 0x00..=0x7F => 1, 0xC0..=0xDF => 2, 0xE0..=0xEF => 3, 0xF0..=0xF7 => 4, _ => 1 }
}

/// The delimiter cycle of spec 5.17.1: the escapes \n, \t, \\ and \0 are one
/// delimiter each (Group D row P-L9b-8 against the reference's raw read), a
/// backslash before anything else is a literal backslash, characters are
/// Unicode scalars on a valid UTF-8 list and bytes otherwise.
fn parse_delims(ctx: &CmdCtx<'_>, list: &[u8]) -> Result<KVec<KBytes>, Fail> {
    let budget = ctx.live_budget();
    let mut out = KVec::new_in(budget);
    let utf8 = core::str::from_utf8(list).is_ok();
    let mut i = 0usize;
    while i < list.len() {
        let b = list.get(i).copied().unwrap_or(0);
        if b == b'\\' {
            match list.get(i.saturating_add(1)).copied() {
                Some(b'n') => { out.try_push(bytes_in(b"\n", budget)?)?; i = i.saturating_add(2); }
                Some(b't') => { out.try_push(bytes_in(b"\t", budget)?)?; i = i.saturating_add(2); }
                Some(b'\\') => { out.try_push(bytes_in(b"\\", budget)?)?; i = i.saturating_add(2); }
                Some(b'0') => { out.try_push(bytes_in(b"", budget)?)?; i = i.saturating_add(2); }
                _ => { out.try_push(bytes_in(b"\\", budget)?)?; i = i.saturating_add(1); }
            }
        } else {
            let l = if utf8 { scalar_len(b).min(list.len().saturating_sub(i)) } else { 1 };
            out.try_push(bytes_in(list.get(i..i.saturating_add(l)).unwrap_or(b""), budget)?)?;
            i = i.saturating_add(l);
        }
    }
    if out.is_empty() { out.try_push(bytes_in(b"", budget)?)?; }
    Ok(out)
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let mut serial = false;
    let mut delim_loc: Option<(usize, usize)> = None;
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut after_dd = false;
    let mut ai = 0usize;
    while ai < args.len() {
        let w = args.get(ai).map_or(b"".as_slice(), KBytes::as_slice);
        if after_dd || w == b"-" || !w.starts_with(b"-") {
            if let Some(a) = args.get(ai) { operands.try_push(a.try_clone()?)?; }
            ai = ai.saturating_add(1);
            continue;
        }
        if w == b"--" { after_dd = true; ai = ai.saturating_add(1); continue; }
        if w.starts_with(b"--") {
            if w == b"--serial" { serial = true; }
            else if w == b"--delimiters" {
                if ai.saturating_add(1) >= args.len() { return support::usage_error(ctx, "paste", b"option '--delimiters' requires an argument", 1); }
                ai = ai.saturating_add(1);
                delim_loc = Some((ai, 0));
            } else if w.starts_with(b"--delimiters=") { delim_loc = Some((ai, 13)); }
            else { return support::unknown_option(ctx, "paste", w); }
            ai = ai.saturating_add(1);
            continue;
        }
        let mut p = 1usize;
        while p < w.len() {
            match w.get(p).copied() {
                Some(b's') => { serial = true; p = p.saturating_add(1); }
                Some(b'd') => {
                    if w.len() > p.saturating_add(1) { delim_loc = Some((ai, p.saturating_add(1))); }
                    else if ai.saturating_add(1) < args.len() { ai = ai.saturating_add(1); delim_loc = Some((ai, 0)); }
                    else { return support::usage_error(ctx, "paste", b"option requires an argument -- 'd'", 1); }
                    break;
                }
                _ => return support::invalid_bundle_opt(ctx, "paste", w.get(p..).unwrap_or(b"")),
            }
        }
        ai = ai.saturating_add(1);
    }
    if operands.is_empty() {
        support::write_stderr_parts(ctx, &[b"usage: paste [-s] [-d delimiters] file ...\n"])?;
        return Ok(CmdPoll::Done(1));
    }
    let delims = if let Some(loc) = delim_loc { parse_delims(ctx, support::slice_loc(&args, Some(loc)))? } else { parse_delims(ctx, b"\t")? };
    // Acquisition goes through `support::Inputs` (aggregate limit and the
    // unreadable-operand diagnostic of L9b-1 section 5.2); `-` operands share
    // stdin as one queue because `Inputs` drains it into the first `-` input
    // and every later `-` input is empty. Any failure cancels all output
    // (spec 5.17.2), so the compute phase only runs with inputs aligned 1:1
    // with operands. `text` is the serial flag in this frame.
    let inputs = Inputs::new(ctx, "paste", operands, Dash::Stdin)?;
    let mut frame = line_frame(K_PASTE, inputs, ctx.live_budget());
    frame.delims = delims;
    frame.text = serial;
    let poll = <LineFrame as super::CmdFrame>::resume(&mut frame, ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn is_stdin(f: &LineFrame, s: usize) -> bool {
    f.inputs.operands().get(s).map_or(false, |o| o.as_slice() == b"-")
}

/// The first `-` operand: its input holds the whole shared stdin queue.
fn stdin_src(f: &LineFrame) -> Option<usize> {
    (0..f.inputs.operands().len()).find(|&s| is_stdin(f, s))
}

/// `(lo, hi)` of source `s` in the flat index; `range_starts` holds one
/// cumulative line count per source plus the leading 0 and the final total.
/// Byte offsets stay relative to the source's own input data.
fn src_range(f: &LineFrame, s: usize) -> (usize, usize) {
    let lo = f.range_starts.get(s).copied().unwrap_or(0) as usize;
    let hi = f.range_starts.get(s.saturating_add(1)).copied().unwrap_or(0) as usize;
    (lo, hi)
}

fn cell(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, s: usize, ix: &LineIx) -> Result<(), Fail> {
    match f.inputs.inputs().get(s) {
        Some(inp) => {
            line_bytes(&inp.data, ix, &mut f.line)?;
            ctx.charge_work(1u64.saturating_add(ix.end.saturating_sub(ix.start).div_ceil(256)))?;
            f.out_buf.try_append(&f.line)?;
        }
        None => {}
    }
    Ok(())
}

fn delim(f: &mut LineFrame, gap: usize) -> Result<(), Fail> {
    let dn = f.delims.len();
    let d: &[u8] = if dn == 0 { b"" } else { f.delims.get(gap % dn).map_or(b"".as_slice(), KBytes::as_slice) };
    f.out_buf.try_append(d)?;
    Ok(())
}

#[inline(never)]
pub(crate) fn resume(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
    if f.phase == 0 {
        if let Some(poll) = f.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
        if f.inputs.any_failed() {
            f.inputs.write_failures(ctx)?;
            return Ok(CmdPoll::Done(1));
        }
        if f.range_starts.is_empty() { f.range_starts.try_push(0)?; }
        f.phase = 1;
    }
    if f.phase == 1 {
        // Index every source into `lines` (scratch in `range_ends`), so the
        // compute phase can walk rows across sources. `idx` is the build
        // cursor here and the serial index below; `rev`/`lines_for` become
        // the stdin queue segment bounds in `lines` at the end of the build.
        while f.idx < f.inputs.operands().len() {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let s = f.idx;
            let Some(inp) = f.inputs.inputs().get(s) else { break; };
            index_into(&inp.data, &mut |u| ctx.charge_work(u), &mut f.range_ends, 0)?;
            for ix in f.range_ends.iter() { f.lines.try_push(*ix)?; }
            f.range_starts.try_push(ix_count(&f.lines) as u64)?;
            f.idx = f.idx.saturating_add(1);
        }
        match stdin_src(f) {
            Some(q) => { let (lo, hi) = src_range(f, q); f.rev = lo; f.lines_for = hi; }
            None => { f.rev = 0; f.lines_for = 0; }
        }
        f.idx = 0;
        f.phase = 2;
    }
    if f.phase == 2 && f.text {
        while f.idx < f.inputs.operands().len() {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let s = f.idx;
            if is_stdin(f, s) {
                let q = stdin_src(f).unwrap_or(0);
                let m = (0..f.inputs.operands().len()).filter(|&i| is_stdin(f, i)).count().max(1);
                let k = (0..s).filter(|&i| is_stdin(f, i)).count();
                let mut j = 0usize;
                while f.rev.saturating_add(k).saturating_add(j.saturating_mul(m)) < f.lines_for {
                    if j > 0 { delim(f, j.saturating_sub(1))?; }
                    if let Some(ix) = ix_at(&f.lines, f.rev.saturating_add(k).saturating_add(j.saturating_mul(m))) { cell(f, ctx, q, &ix)?; }
                    j = j.saturating_add(1);
                }
            } else {
                let (lo, hi) = src_range(f, s);
                for j in 0..hi.saturating_sub(lo) {
                    if j > 0 { delim(f, j.saturating_sub(1))?; }
                    if let Some(ix) = ix_at(&f.lines, lo.saturating_add(j)) { cell(f, ctx, s, &ix)?; }
                }
            }
            f.out_buf.try_append(b"\n")?;
            f.idx = f.idx.saturating_add(1);
        }
        f.phase = 3;
    }
    if f.phase == 2 && !f.text {
        loop {
            let any_file = (0..f.inputs.operands().len()).any(|s| { let (lo, hi) = src_range(f, s); !is_stdin(f, s) && f.li < hi.saturating_sub(lo) });
            let any_stdin = f.rev < f.lines_for;
            if !any_file && !any_stdin { break; }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            for s in 0..f.inputs.operands().len() {
                if s > 0 { delim(f, s.saturating_sub(1))?; }
                let cell_ix = if is_stdin(f, s) {
                    let ix = ix_at(&f.lines, f.rev).filter(|_| f.rev < f.lines_for);
                    if ix.is_some() { f.rev = f.rev.saturating_add(1); }
                    ix
                } else {
                    let (lo, hi) = src_range(f, s);
                    if f.li < hi.saturating_sub(lo) { ix_at(&f.lines, lo.saturating_add(f.li)) } else { None }
                };
                if let Some(ix) = cell_ix {
                    let data_s = if is_stdin(f, s) { stdin_src(f).unwrap_or(s) } else { s };
                    cell(f, ctx, data_s, &ix)?;
                }
            }
            f.out_buf.try_append(b"\n")?;
            f.li = f.li.saturating_add(1);
        }
        f.phase = 3;
    }
    if f.phase == 3 {
        support::check_out_cap(ctx, "paste", f.out_buf.len())?;
        f.phase = 4;
    }
    if matches!(support::flush_chunks(ctx, &f.out_buf, &mut f.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
    Ok(CmdPoll::Done(0))
}
