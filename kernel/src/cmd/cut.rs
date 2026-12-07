use super::support::{self, cut_list::parse_cut_list, cut_ops::{emit_line, CutState, Phase}, utf8::Utf8Scan, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::BYTE_CHUNK;
use crate::limits::{self, I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::TryClone;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "cut", kind: CommandKind::Standard, flags: &["-d", "-f", "-c", "-s"], start }];

const HELP: &str = "cut - remove sections from each line of files\n\nUsage: cut [OPTION]... [FILE]...\n\nOptions:\n  -c LIST              select only these characters\n  -d DELIM             use DELIM instead of TAB for field delimiter\n  -f LIST              select only these fields\n  -s, --only-delimited  do not print lines without delimiters\n      --help           display this help and exit\n";
const SCAN_STEP: usize = 16_384;

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut delim_loc, mut field_loc, mut char_loc, mut only_delimited) = (None, None, None, false);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"-d" {
            if i.saturating_add(1) < args.len() {
                i = i.saturating_add(1);
                delim_loc = if args.get(i).is_some_and(|a| !a.is_empty()) { Some((i, 0)) } else { None };
            } else { delim_loc = None; }
        } else if w.starts_with(b"-d") && w.len() > 2 { delim_loc = Some((i, 2)); }
        else if w == b"-f" {
            if i.saturating_add(1) < args.len() { i = i.saturating_add(1); field_loc = Some((i, 0)); } else { field_loc = None; }
        } else if w.starts_with(b"-f") && w.len() > 2 { field_loc = Some((i, 2)); }
        else if w == b"-c" {
            if i.saturating_add(1) < args.len() { i = i.saturating_add(1); char_loc = Some((i, 0)); } else { char_loc = None; }
        } else if w.starts_with(b"-c") && w.len() > 2 { char_loc = Some((i, 2)); }
        else if w == b"-s" || w == b"--only-delimited" { only_delimited = true; }
        else if w.starts_with(b"--") { return support::unknown_option(ctx, "cut", w); }
        else if w == b"-" { operands.try_push(arg.try_clone()?)?; }
        else if w.starts_with(b"-") {
            if w.get(1..).unwrap_or(b"").iter().all(|b| matches!(b, b's' | b'd' | b'f' | b'c')) {
                if w.get(1..).unwrap_or(b"").contains(&b's') { only_delimited = true; }
            } else { return support::unknown_option(ctx, "cut", w); }
        } else { operands.try_push(arg.try_clone()?)?; }
        i = i.saturating_add(1);
    }
    let (char_spec, field_spec) = (support::slice_loc(&args, char_loc), support::slice_loc(&args, field_loc));
    let (char_mode, list_spec) = if !char_spec.is_empty() {
        (true, if !field_spec.is_empty() { field_spec } else { char_spec })
    } else if !field_spec.is_empty() { (false, field_spec) }
    else { return support::usage_error(ctx, "cut", b"you must specify a list of bytes, characters, or fields", 1); };
    let list = match parse_cut_list(ctx, list_spec)? { Ok(l) => l, Err(poll) => return Ok(poll) };
    let delim = bytes_in(if delim_loc.is_some() { support::slice_loc(&args, delim_loc) } else { b"\t" }, ctx.live_budget())?;
    let inputs = Inputs::new(ctx, "cut", operands, Dash::Stdin)?;
    let mut frame = CutFrame { inputs, st: CutState::new(char_mode, delim, only_delimited, list, ctx.live_budget()) };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

struct CutFrame { inputs: Inputs, st: CutState }

impl CmdFrame for CutFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let st = &mut self.st;
        if matches!(st.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            st.reset_cursor(if st.char_mode { Phase::CheckUtf8 } else { Phase::Process });
        }
        if matches!(st.phase, Phase::CheckUtf8) {
            while let Some(inp) = self.inputs.inputs().get(st.idx) {
                if let Some(chunk) = inp.data.chunks().nth(st.chunk_idx) {
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    let end = st.off.saturating_add(SCAN_STEP).min(chunk.len());
                    let slice = chunk.get(st.off..end).unwrap_or(b"");
                    ctx.charge_work((slice.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                    st.utf8.step(slice);
                    if end < chunk.len() { st.off = end; } else { st.chunk_idx = st.chunk_idx.saturating_add(1); st.off = 0; }
                } else {
                    let (ok, bom, _) = st.utf8.finish(inp.data.len());
                    st.utf8_flags.try_push((ok, bom))?;
                    st.idx = st.idx.saturating_add(1); st.chunk_idx = 0; st.off = 0; st.utf8 = Utf8Scan::new();
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                }
            }
            st.reset_cursor(Phase::Process);
        }
        if matches!(st.phase, Phase::Process) {
            let max_loop = limits::index_of("maxLoopIterations").and_then(|i| ctx.limits().vals.get(i).copied()).unwrap_or(u64::MAX);
            while let Some(inp) = self.inputs.inputs().get(st.idx) {
                if st.chunk_idx == 0 && st.off == 0 && st.char_mode && st.utf8_flags.get(st.idx) == Some(&(true, true)) { st.skip_bom = 3; }
                let is_utf8 = st.char_mode && st.utf8_flags.get(st.idx).is_some_and(|&(ok, _)| ok);
                if let Some(chunk) = inp.data.chunks().nth(st.chunk_idx) {
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    let end = st.off.saturating_add(SCAN_STEP).min(chunk.len());
                    let slice = chunk.get(st.off..end).unwrap_or(b"");
                    ctx.charge_work((slice.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                    st.process_slice(ctx, slice, is_utf8, max_loop)?;
                    if end < chunk.len() { st.off = end; } else { st.chunk_idx = st.chunk_idx.saturating_add(1); st.off = 0; }
                } else {
                    if st.has_pending {
                        ctx.charge_work(1)?;
                        emit_line(ctx, &st.line, st.char_mode, is_utf8, &st.delim, st.only_delimited, &st.list, &mut st.expansion, max_loop, &mut st.out_buf)?;
                        st.line.clear(); st.has_pending = false;
                    }
                    st.idx = st.idx.saturating_add(1); st.chunk_idx = 0; st.off = 0; st.skip_bom = 0;
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                }
            }
            let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
            let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
            if st.out_buf.len() > cap { return Err(support::limit(ctx, "cut", "output size", cap, true, cname)); }
            ctx.charge_work(st.out_buf.len().div_ceil(BYTE_CHUNK as u64).max(1))?;
            if !ctx.fiber.out_len_ok(st.out_buf.len()) { return Err(Fail::Output); }
            st.phase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &st.out_buf, &mut st.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        self.inputs.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(self.inputs.any_failed())))
    }
}
