use super::support::{self, lines::{index_lines, is_text, line_bytes}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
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
    let b = ctx.live_budget().clone();
    let mut frame = RevFrame { inputs: Inputs::new(ctx, "rev", operands, Dash::Stdin)?, phase: 0, idx: 0, li: 0, text: false, out_buf: KChunks::new_in(&b), written: 0, line: KVec::new_in(&b), starts: KVec::new_in(&b) };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

struct RevFrame { inputs: Inputs, phase: u8, idx: usize, li: usize, text: bool, out_buf: KChunks, written: u64, line: KVec<u8>, starts: KVec<usize> }

fn has_bom(data: &KChunks) -> bool {
    let mut b = [0u8; 3];
    data.read_at(0, &mut b) == 3 && b == [0xEF, 0xBB, 0xBF]
}

impl CmdFrame for RevFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.phase == 0 {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            self.phase = 1;
        }
        if self.phase == 1 {
            while let Some(inp) = self.inputs.inputs().get(self.idx) {
                if self.li == 0 { self.text = is_text(&inp.data, &mut |u| ctx.charge_work(u))?; }
                let lines = index_lines(&inp.data, &mut |u| ctx.charge_work(u))?;
                while self.li < lines.len() {
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    let Some(ix) = lines.get(self.li) else { break; };
                    let mut ix = *ix;
                    if self.li == 0 && self.text && has_bom(&inp.data) { ix.start = ix.start.saturating_add(3).min(ix.end); }
                    line_bytes(&inp.data, &ix, &mut self.line)?;
                    ctx.charge_work(1u64.saturating_add((ix.end.saturating_sub(ix.start)).div_ceil(256)))?;
                    if self.text {
                        self.starts.clear();
                        for (p, &b) in self.line.iter().enumerate() {
                            if (b & 0xC0) != 0x80 { self.starts.try_push(p)?; }
                        }
                        for &s in self.starts.iter().rev() {
                            let e = self.line.iter().skip(s.saturating_add(1)).position(|&b| (b & 0xC0) != 0x80).map_or(self.line.len(), |r| s.saturating_add(1).saturating_add(r));
                            self.out_buf.try_append(self.line.get(s..e).unwrap_or(b""))?;
                        }
                    } else {
                        for &b in self.line.iter().rev() { self.out_buf.try_append(&[b])?; }
                    }
                    if ix.had_nl { self.out_buf.try_append(b"\n")?; }
                    self.li = self.li.saturating_add(1);
                }
                self.idx = self.idx.saturating_add(1);
                self.li = 0;
            }
            let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
            let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
            if self.out_buf.len() > cap { return Err(support::limit(ctx, "rev", "output size", cap, true, cname)); }
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.phase = 2;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        self.inputs.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(self.inputs.any_failed())))
    }
}
