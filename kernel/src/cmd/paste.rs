use super::support::{self, lines::{index_into, ix_at, ix_count, line_bytes, LineFrame, LineIx, K_PASTE}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;
use crate::limits::{I_INPUT_BYTES, I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{MemError, TryClone};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "paste", kind: CommandKind::Standard, flags: &["-d", "-s"], start }];

const HELP: &str = "paste - merge lines of files\n\nUsage: paste [OPTION]... [FILE]...\n\nDescription:\n  Write lines consisting of the sequentially corresponding lines from\n  each FILE, separated by TABs, to standard output.\n\n  With no FILE, or when FILE is -, read standard input.\n\nOptions:\n  -d, --delimiters=LIST   reuse characters from LIST instead of TABs\n  -s, --serial            paste one file at a time instead of in parallel\n      --help              display this help and exit\n\nExamples:\n  paste file1 file2       Merge file1 and file2 side by side\n  paste -d, file1 file2   Use comma as delimiter\n  paste -s file1          Paste all lines of file1 on one line\n  paste - - < file        Paste pairs of lines from file\n";

fn scalar_len(lead: u8) -> usize {
    match lead { 0x00..=0x7F => 1, 0xC0..=0xDF => 2, 0xE0..=0xEF => 3, 0xF0..=0xF7 => 4, _ => 1 }
}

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
    let inert = Inputs::new(ctx, "paste", KVec::new_in(ctx.live_budget()), Dash::Stdin)?;
    let mut frame = LineFrame::new(K_PASTE, inert, ctx.live_budget());
    frame.operands = operands;
    frame.delims = delims;
    frame.serial = serial;
    let poll = resume(&mut frame, ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn is_stdin(f: &LineFrame, s: usize) -> bool { f.src_stdin.get(s).copied() == Some(1) }

fn src_range(f: &LineFrame, s: usize) -> (usize, usize) {
    let lo = f.line_off.get(s).copied().unwrap_or(0) as usize;
    let hi = f.line_off.get(s.saturating_add(1)).copied().unwrap_or(0) as usize;
    (lo, hi)
}

fn cell(f: &mut LineFrame, s: usize, ix: &LineIx) -> Result<(), Fail> {
    if is_stdin(f, s) {
        match f.stdin_data.as_ref() {
            Some(d) => { line_bytes(d, ix, &mut f.line)?; f.out_buf.try_append(&f.line)?; }
            None => {}
        }
    } else {
        line_bytes(&f.blob, ix, &mut f.line)?;
        f.out_buf.try_append(&f.line)?;
    }
    Ok(())
}

fn delim(f: &mut LineFrame, gap: usize) -> Result<(), Fail> {
    let dn = f.delims.len();
    let d: &[u8] = if dn == 0 { b"" } else { f.delims.get(gap % dn).map_or(b"".as_slice(), KBytes::as_slice) };
    f.out_buf.try_append(d)?;
    Ok(())
}

fn acquire(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, outcome: &mut Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
            while f.cursor < f.operands.len() {
                if let Some(vfs) = f.in_flight.as_mut() {
                    match vfs.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(poll) => return Ok(Some(poll)),
                        VfsPoll::Ready(Ok(VfsReply::Bytes(data))) => {
                            f.in_flight = None;
                            ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64))?;
                            f.aggregate = f.aggregate.saturating_add(data.len());
                            let base = f.blob.len();
                            index_into(&data, &mut |u| ctx.charge_work(u), &mut f.scratch, base)?;
                            f.line_off.try_push(ix_count(&f.lines) as u32)?;
                            for ix in f.scratch.iter() { f.lines.try_push(*ix)?; }
                            for chunk in data.chunks() { f.blob.try_append(chunk)?; }
                            f.src_stdin.try_push(0)?;
                            f.cursor = f.cursor.saturating_add(1);
                        }
                        VfsPoll::Ready(Err(Code::TooLarge)) => { let max = ctx.limits().vals[I_INPUT_BYTES]; return Err(support::limit(ctx, "paste", "aggregate input size", max, true, "maxInputBytes")); }
                        VfsPoll::Ready(Err(Code::NoSpace)) => return Err(Fail::Mem(MemError::Ceiling)),
                        VfsPoll::Ready(_) => {
                            f.in_flight = None;
                            f.failed.try_push(f.cursor)?;
                            f.line_off.try_push(ix_count(&f.lines) as u32)?;
                            f.src_stdin.try_push(0)?;
                            f.cursor = f.cursor.saturating_add(1);
                        }
                    }
                    continue;
                }
                if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
                ctx.charge_work(1)?;
                let op = match f.operands.get(f.cursor) { Some(o) => o.try_clone()?, None => KBytes::new_in(ctx.live_budget()) };
                if op.as_slice() == b"-" {
                    if f.stdin_data.is_none() {
                        let budget = ctx.live_budget().clone();
                        let data = core::mem::replace(ctx.stdin(), KChunks::new_in(&budget));
                        ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64).max(1))?;
                        f.stdin_data = Some(data);
                    }
                    f.line_off.try_push(ix_count(&f.lines) as u32)?;
                    f.src_stdin.try_push(1)?;
                    f.cursor = f.cursor.saturating_add(1);
                    continue;
                }
                if op.is_empty() || op.as_slice().contains(&0) {
                    f.failed.try_push(f.cursor)?;
                    f.line_off.try_push(ix_count(&f.lines) as u32)?;
                    f.src_stdin.try_push(0)?;
                    f.cursor = f.cursor.saturating_add(1);
                    continue;
                }
                let max = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(f.aggregate);
                f.in_flight = Some(VfsAccess::read_all(ctx, &op, max)?);
            }
            if !f.failed.is_empty() {
                for &idx in f.failed.iter() {
                    let op = f.operands.get(idx).map_or(b"".as_slice(), KBytes::as_slice);
                    support::write_stderr_parts(ctx, &[b"paste: ", op, b": No such file or directory\n"])?;
                }
                return Ok(Some(CmdPoll::Done(1)));
            }
            match f.stdin_data.as_ref() { Some(d) => index_into(d, &mut |u| ctx.charge_work(u), &mut f.stdin_lines, 0)?, None => f.stdin_lines.clear() }
            f.line_off.try_push(ix_count(&f.lines) as u32)?;
            f.phase = 1;
            Ok(None)
}

impl CmdFrame for PasteFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.phase == 0 {
            while self.cursor < self.operands.len() {
                if let Some(vfs) = self.in_flight.as_mut() {
                    match vfs.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(poll) => return Ok(poll),
                        VfsPoll::Ready(reply) => {
                            self.in_flight = None;
                            match reply {
                                Ok(VfsReply::Bytes(data)) => {
                                    ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64))?;
                                    self.aggregate = self.aggregate.saturating_add(data.len());
                                    self.src_data.try_push(data)?;
                                    self.src_stdin.try_push(0)?;
                                }
                                Ok(_) => { self.failed.try_push(self.cursor)?; self.src_data.try_push(KChunks::new_in(ctx.live_budget()))?; self.src_stdin.try_push(0)?; }
                                Err(Code::TooLarge) => { let max = ctx.limits().vals[I_INPUT_BYTES]; return Err(support::limit(ctx, "paste", "aggregate input size", max, true, "maxInputBytes")); }
                                Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                                Err(_) => { self.failed.try_push(self.cursor)?; self.src_data.try_push(KChunks::new_in(ctx.live_budget()))?; self.src_stdin.try_push(0)?; }
                            }
                            self.cursor = self.cursor.saturating_add(1);
                        }
                    }
                    continue;
                }
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                ctx.charge_work(1)?;
                let op = match self.operands.get(self.cursor) { Some(o) => o.try_clone()?, None => KBytes::new_in(ctx.live_budget()) };
                if op.as_slice() == b"-" {
                    if self.stdin_data.is_none() {
                        let budget = ctx.live_budget().clone();
                        let data = core::mem::replace(ctx.stdin(), KChunks::new_in(&budget));
                        ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64).max(1))?;
                        self.stdin_data = Some(data);
                    }
                    self.src_data.try_push(KChunks::new_in(ctx.live_budget()))?;
                    self.src_stdin.try_push(1)?;
                    self.cursor = self.cursor.saturating_add(1);
                    continue;
                }
                if op.is_empty() || op.as_slice().contains(&0) {
                    self.failed.try_push(self.cursor)?;
                    self.src_data.try_push(KChunks::new_in(ctx.live_budget()))?;
                    self.src_stdin.try_push(0)?;
                    self.cursor = self.cursor.saturating_add(1);
                    continue;
                }
                let max = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.aggregate);
                self.in_flight = Some(VfsAccess::read_all(ctx, &op, max)?);
            }
            if !self.failed.is_empty() {
                for &idx in self.failed.iter() {
                    let op = self.operands.get(idx).map_or(b"".as_slice(), KBytes::as_slice);
                    support::write_stderr_parts(ctx, &[b"paste: ", op, b": No such file or directory\n"])?;
                }
                return Ok(CmdPoll::Done(1));
            }
            self.stdin_lines = match self.stdin_data.as_ref() { Some(d) => index_lines(d, &mut |u| ctx.charge_work(u))?, None => KVec::new_in(ctx.live_budget()) };
            for s in 0..self.src_data.len() {
                let lines = if self.src_stdin.get(s).copied() == Some(1) { KVec::new_in(ctx.live_budget()) } else { match self.src_data.get(s) { Some(d) => index_lines(d, &mut |u| ctx.charge_work(u))?, None => KVec::new_in(ctx.live_budget()) } };
                self.src_lines.try_push(lines)?;
            }
            if self.serial {
                for _ in 0..self.src_data.len() { self.dealt.try_push(KVec::new_in(ctx.live_budget()))?; }
                let mut p = 0usize;
                loop {
                    let mut any = false;
                    for s in 0..self.src_data.len() {
                        if self.src_stdin.get(s).copied() == Some(1) {
                            if let Some(ix) = self.stdin_lines.get(p).copied() {
                                if let Some(slot) = self.dealt.get_mut(s) { slot.try_push(ix)?; }
                                p = p.saturating_add(1);
                                any = true;
                            }
                        }
                    }
                    if !any { break; }
                }
            }
            self.phase = 1;
        }
        if self.phase == 1 && self.serial {
            while self.sidx < self.src_data.len() {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                ctx.charge_work(1)?;
                let s = self.sidx;
                let n = if self.src_stdin.get(s).copied() == Some(1) { self.dealt.get(s).map_or(0, KVec::len) } else { self.src_lines.get(s).map_or(0, KVec::len) };
                for j in 0..n {
                    if j > 0 { let g = j.saturating_sub(1); let dn = self.delims.len(); let d: &[u8] = if dn == 0 { b"" } else { self.delims.get(g % dn).map_or(b"".as_slice(), KBytes::as_slice) }; self.out_buf.try_append(d)?; }
                    let ix = if self.src_stdin.get(s).copied() == Some(1) { self.dealt.get(s).and_then(|l| l.get(j)).copied() } else { self.src_lines.get(s).and_then(|l| l.get(j)).copied() };
                    match ix { Some(ix) => self.cell(s, &ix)?, None => {} }
                }
                self.out_buf.try_append(b"\n")?;
                self.sidx = self.sidx.saturating_add(1);
            }
            self.phase = 2;
        }
        if self.phase == 1 && !self.serial {
            loop {
                let any_file = (0..self.src_lines.len()).any(|s| self.src_stdin.get(s).copied() != Some(1) && self.src_lines.get(s).is_some_and(|l| l.len() > self.row));
                let any_stdin = self.src_stdin.iter().any(|&f| f == 1) && self.stdin_cursor < self.stdin_lines.len();
                if !any_file && !any_stdin { break; }
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                ctx.charge_work(1)?;
                for s in 0..self.src_data.len() {
                    if s > 0 { let g = s.saturating_sub(1); let dn = self.delims.len(); let d: &[u8] = if dn == 0 { b"" } else { self.delims.get(g % dn).map_or(b"".as_slice(), KBytes::as_slice) }; self.out_buf.try_append(d)?; }
                    let cell_ix = if self.src_stdin.get(s).copied() == Some(1) {
                        let ix = self.stdin_lines.get(self.stdin_cursor).copied();
                        if ix.is_some() { self.stdin_cursor = self.stdin_cursor.saturating_add(1); }
                        ix
                    } else { self.src_lines.get(s).and_then(|l| l.get(self.row)).copied() };
                    match cell_ix { Some(ix) => self.cell(s, &ix)?, None => {} }
                }
                self.out_buf.try_append(b"\n")?;
                self.row = self.row.saturating_add(1);
            }
            self.phase = 2;
        }
        if self.phase == 2 {
            let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
            let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
            if self.out_buf.len() > cap { return Err(support::limit(ctx, "paste", "output size", cap, true, cname)); }
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.phase = 3;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(0))
    }
}
