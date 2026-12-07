use super::support::{self, utf8::Utf8Scan, wc_fmt::{digits, push_wc_line, WcCounts, WcMask}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::fiber::BYTE_CHUNK;
use crate::mem::TryClone;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "wc", kind: CommandKind::Standard, flags: &["-l", "-w", "-c", "-m"], start }];

const HELP: &str = "wc - print newline, word, and byte counts for each file\n\nUsage: wc [OPTION]... [FILE]...\n\nOptions:\n  -c, --bytes      print the byte counts\n  -m, --chars      print the character counts\n  -l, --lines      print the newline counts\n  -w, --words      print the word counts\n      --help       display this help and exit\n";
const SCAN_STEP: usize = 16_384;

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut mask, mut operands, mut after_dd) = (WcMask::default(), KVec::new_in(ctx.live_budget()), false);
    for arg in args.iter() {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") { operands.try_push(arg.try_clone()?)?; continue; }
        if w == b"--" { after_dd = true; continue; }
        if w.starts_with(b"--") {
            let name = match w.iter().position(|&b| b == b'=') { Some(eq) => w.get(..eq).unwrap_or(w), None => w };
            match name {
                b"--lines" => mask.lines = true,
                b"--words" => mask.words = true,
                b"--bytes" => mask.bytes = true,
                b"--chars" => mask.chars = true,
                _ => return support::unknown_option(ctx, "wc", w),
            }
        } else {
            for (p, &b) in w.iter().enumerate().skip(1) {
                match b {
                    b'l' => mask.lines = true,
                    b'w' => mask.words = true,
                    b'c' => mask.bytes = true,
                    b'm' => mask.chars = true,
                    _ => return support::invalid_bundle_opt(ctx, "wc", w.get(p..).unwrap_or(b"")),
                }
            }
        }
    }
    if !mask.lines && !mask.words && !mask.chars && !mask.bytes {
        mask = WcMask { lines: true, words: true, chars: false, bytes: true };
    }
    let inputs = Inputs::new(ctx, "wc", operands, Dash::Stdin)?;
    let b = ctx.live_budget().clone();
    let mut frame = WcFrame {
        inputs, mask, phase: Phase::Acquire, idx: 0, chunk_idx: 0, off: 0,
        cur_lines: 0, cur_words: 0, in_word: false, utf8: Utf8Scan::new(),
        counts: KVec::new_in(&b), totals: WcCounts::default(), out_buf: KChunks::new_in(&b), written: 0,
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

enum Phase { Acquire, Scan, Flush }

struct WcFrame {
    inputs: Inputs, mask: WcMask, phase: Phase, idx: usize, chunk_idx: usize, off: usize,
    cur_lines: u64, cur_words: u64, in_word: bool, utf8: Utf8Scan,
    counts: KVec<WcCounts>, totals: WcCounts, out_buf: KChunks, written: u64,
}

impl CmdFrame for WcFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            self.phase = Phase::Scan;
        }
        if matches!(self.phase, Phase::Scan) {
            while let Some(inp) = self.inputs.inputs().get(self.idx) {
                if let Some(chunk) = inp.data.chunks().nth(self.chunk_idx) {
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    let end = self.off.saturating_add(SCAN_STEP).min(chunk.len());
                    let slice = chunk.get(self.off..end).unwrap_or(b"");
                    ctx.charge_work((slice.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                    for &b in slice {
                        if b == b'\n' { self.cur_lines = self.cur_lines.saturating_add(1); }
                        if matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) { self.in_word = false; }
                        else if !self.in_word { self.in_word = true; self.cur_words = self.cur_words.saturating_add(1); }
                    }
                    if self.mask.chars { self.utf8.step(slice); }
                    if end < chunk.len() { self.off = end; } else { self.chunk_idx = self.chunk_idx.saturating_add(1); self.off = 0; }
                } else {
                    let byte_len = inp.data.len();
                    let char_len = if self.mask.chars { self.utf8.finish(byte_len).2 } else { byte_len };
                    let c = WcCounts { operand: inp.operand, lines: self.cur_lines, words: self.cur_words, chars: char_len, bytes: byte_len };
                    self.totals.add(&c);
                    self.counts.try_push(c)?;
                    self.idx = self.idx.saturating_add(1);
                    self.chunk_idx = 0; self.off = 0; self.cur_lines = 0; self.cur_words = 0;
                    self.in_word = false; self.utf8 = Utf8Scan::new();
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                }
            }
            let n_ops = self.inputs.operands().len();
            let w = match n_ops {
                0 => 0,
                1 => digits(self.counts.first().map_or(0, |c| c.max_selected(self.mask))),
                _ => digits(self.totals.max_selected(self.mask)).max(3),
            };
            for c in self.counts.iter() {
                let name = c.operand.and_then(|i| self.inputs.operands().get(i)).map(KBytes::as_slice);
                push_wc_line(&mut self.out_buf, c, self.mask, w, name)?;
            }
            if n_ops >= 2 { push_wc_line(&mut self.out_buf, &self.totals, self.mask, w, Some(b"total"))?; }
            let n_lines = (self.counts.len() as u64).saturating_add(u64::from(n_ops >= 2)).max(1);
            ctx.charge_work(self.out_buf.len().div_ceil(BYTE_CHUNK as u64).max(n_lines))?;
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.phase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        self.inputs.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(self.inputs.any_failed())))
    }
}
