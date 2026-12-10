use super::support::{self, lines::{ix_at, ix_count, line_bytes, LineFrame, K_NL}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::TryClone;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "nl", kind: CommandKind::Standard, flags: &["-b", "-n", "-w", "-s", "-v", "-i"], start }];

const HELP: &str = "nl - number lines of files\n\nUsage: nl [OPTION]... [FILE]...\n\nDescription:\n  Write each FILE to standard output, with line numbers added. If no FILE is specified, standard input is read.\n\nOptions:\n  -b STYLE     Body numbering style: a (all), t (non-empty), n (none)\n  -n FORMAT    Number format: ln (left), rn (right), rz (right zeros)\n  -w WIDTH     Number width (default: 6)\n  -s SEP       Separator after number (default: TAB)\n  -v START     Starting line number (default: 1)\n  -i INCR      Line number increment (default: 1)\n\nExamples:\n  nl file.txt              # Number non-empty lines\n  nl -ba file.txt          # Number all lines\n  nl -n rz -w 3 file.txt   # Right-justified with zeros\n  nl -s ': ' file.txt      # Use ': ' as separator\n";

fn is_integer(f: f64) -> bool {
    if !f.is_finite() { return false; }
    if f == 0.0 { return true; }
    let bits = f.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32 - 1023;
    if exp < 0 { return false; }
    if exp >= 52 { return true; }
    bits & ((1u64 << (52 - exp)) - 1) == 0
}

fn int_of(v: &[u8]) -> Option<f64> {
    if v.is_empty() { return None; }
    let f = crate::num::parse_f64_strict(v)?;
    if is_integer(f) { Some(f) } else { None }
}

fn width_of(v: &[u8]) -> Option<u64> {
    let f = crate::num::parse_f64_strict(v)?;
    if is_integer(f) && f >= 1.0 { Some(f as u64) } else { None }
}

fn invalid_value(ctx: &mut CmdCtx<'_>, label: &[u8], v: &[u8]) -> Result<CmdPoll, Fail> {
    let mut msg = KBytes::with_capacity_in(label.len().saturating_add(v.len()).saturating_add(3), ctx.live_budget())?;
    msg.try_extend_from_slice(label)?;
    msg.try_push(b'\'')?;
    msg.try_extend_from_slice(v)?;
    msg.try_push(b'\'')?;
    support::usage_error(ctx, "nl", &msg, 1)
}

fn pad(out: &mut KChunks, byte: u8, mut n: u64) -> Result<(), Fail> {
    let buf = [byte; 1024];
    while n > 0 {
        let take = n.min(1024) as usize;
        out.try_append(buf.get(..take).unwrap_or(b""))?;
        n = n.saturating_sub(take as u64);
    }
    Ok(())
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut b_loc, mut n_loc, mut w_loc, mut s_loc, mut v_loc, mut i_loc): (Option<(usize, usize)>, Option<(usize, usize)>, Option<(usize, usize)>, Option<(usize, usize)>, Option<(usize, usize)>, Option<(usize, usize)>) = (None, None, None, None, None, None);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut after_dd = false;
    let mut ai = 0usize;
    while ai < args.len() {
        let w = args.get(ai).map_or(b"".as_slice(), KBytes::as_slice);
        if after_dd || w == b"-" || !w.starts_with(b"-") { if let Some(a) = args.get(ai) { operands.try_push(a.try_clone()?)?; } ai = ai.saturating_add(1); continue; }
        if w == b"--" { after_dd = true; ai = ai.saturating_add(1); continue; }
        if w.starts_with(b"--") { return support::unknown_option(ctx, "nl", w); }
        match w.get(1).copied() {
            Some(letter @ (b'b' | b'n' | b'w' | b's' | b'v' | b'i')) => {
                let loc = if w.len() > 2 { (ai, 2usize) } else if ai.saturating_add(1) < args.len() { ai = ai.saturating_add(1); (ai, 0usize) } else { (usize::MAX, 0usize) };
                match letter {
                    b'b' => b_loc = Some(loc), b'n' => n_loc = Some(loc), b'w' => w_loc = Some(loc),
                    b's' => s_loc = Some(loc), b'v' => v_loc = Some(loc), _ => i_loc = Some(loc),
                }
            }
            _ => return support::invalid_bundle_opt(ctx, "nl", w.get(1..).unwrap_or(b"")),
        }
        ai = ai.saturating_add(1);
    }
    let style_v = if b_loc.is_some() { support::slice_loc(&args, b_loc) } else { b"t" };
    let format_v = if n_loc.is_some() { support::slice_loc(&args, n_loc) } else { b"rn" };
    if !matches!(style_v, b"a" | b"t" | b"n") { return invalid_value(ctx, b"invalid body numbering style: ", style_v); }
    if !matches!(format_v, b"ln" | b"rn" | b"rz") { return invalid_value(ctx, b"invalid line numbering format: ", format_v); }
    let width = if w_loc.is_some() { match width_of(support::slice_loc(&args, w_loc)) { Some(w) => w, None => return invalid_value(ctx, b"invalid line number field width: ", support::slice_loc(&args, w_loc)) } } else { 6 };
    let start_num = if v_loc.is_some() { match int_of(support::slice_loc(&args, v_loc)) { Some(n) => n, None => return invalid_value(ctx, b"invalid starting line number: ", support::slice_loc(&args, v_loc)) } } else { 1.0 };
    let incr = if i_loc.is_some() { match int_of(support::slice_loc(&args, i_loc)) { Some(n) => n, None => return invalid_value(ctx, b"invalid line number increment: ", support::slice_loc(&args, i_loc)) } } else { 1.0 };
    let sep = bytes_in(if s_loc.is_some() { support::slice_loc(&args, s_loc) } else { b"\t" }, ctx.live_budget())?;
    let fmt = if format_v == b"ln" { b'l' } else if format_v == b"rz" { b'z' } else { b'r' };
    let inputs = Inputs::new(ctx, "nl", operands, Dash::Stdin)?;
    let mut frame = LineFrame::new(K_NL, inputs, ctx.live_budget());
    frame.style = style_v.first().copied().unwrap_or(b't');
    frame.fmt = fmt;
    frame.width = width;
    *frame.sep = sep;
    frame.num = start_num;
    frame.incr = incr;
    let poll = <LineFrame as super::CmdFrame>::resume(&mut frame, ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = match KBox::try_new_in(frame, ctx.live_budget()) { Ok(b) => b, Err((mut back, e)) => { back.drop_fields(); return Err(Fail::Mem(e)); } };
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn write_field(out: &mut KChunks, num: &mut f64, incr: f64, fmt: u8, width: u64, numbered: bool) -> Result<(), Fail> {
    if !numbered { return pad(out, b' ', width); }
    let text = crate::num::f64_to_js_text(*num, out.budget())?;
    let s = text.as_str().as_bytes();
    let padn = width.saturating_sub(s.len() as u64);
    match fmt {
        b'l' => { out.try_append(s)?; pad(out, b' ', padn)?; }
        b'z' => { pad(out, b'0', padn)?; out.try_append(s)?; }
        _ => { pad(out, b' ', padn)?; out.try_append(s)?; }
    }
    *num += incr;
    Ok(())
}

#[inline(never)]
pub(crate) fn resume(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
    if f.phase == 0 {
        if let Some(poll) = f.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
        f.phase = 1;
    }
    if f.phase == 1 {
        while f.ensure_lines(ctx, f.idx)? {
            while f.li < ix_count(&f.lines) {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let Some(ix) = ix_at(&f.lines, f.li) else { break; };
                let Some(inp) = f.inputs.inputs().get(f.idx) else { break; };
                let empty = ix.end == ix.start;
                let numbered = f.style == b'a' || (f.style == b't' && !empty);
                write_field(&mut f.out_buf, &mut f.num, f.incr, f.fmt, f.width, numbered)?;
                f.out_buf.try_append(&f.sep)?;
                line_bytes(&inp.data, &ix, &mut f.line)?;
                ctx.charge_work(1u64.saturating_add((ix.end.saturating_sub(ix.start)).div_ceil(256)))?;
                f.out_buf.try_append(&f.line)?;
                if ix.had_nl { f.out_buf.try_append(b"\n")?; }
                f.li = f.li.saturating_add(1);
            }
            f.idx = f.idx.saturating_add(1);
            f.li = 0;
        }
        let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
        let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
        if f.out_buf.len() > cap { return Err(support::limit(ctx, "nl", "output size", cap, true, cname)); }
        if !ctx.fiber.out_len_ok(f.out_buf.len()) { return Err(Fail::Output); }
        f.phase = 2;
    }
    if matches!(support::flush_chunks(ctx, &f.out_buf, &mut f.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
    f.inputs.write_failures(ctx)?;
    Ok(CmdPoll::Done(i32::from(f.inputs.any_failed())))
}
