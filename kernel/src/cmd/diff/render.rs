//! Shared change-range grouping, label quoting, and resumable diff renderers.
use super::super::support;
use super::super::{CmdCtx, CmdPoll};
use super::edit::{chg_at, chg_count};
use super::input::{charge_bytes, DiffSide, STEP_BYTES};
use crate::fiber::Fail;
use crate::mem::{headroom, Budget, KChunks, KVec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Style { Normal, Unified, Context }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct RenderOpts {
    pub style: Style,
    pub brief: bool,
    pub report_identical: bool,
    pub equal: bool,
}

fn append_out(ctx: &CmdCtx<'_>, out: &mut KChunks, data: &[u8]) -> Result<(), Fail> {
    if data.is_empty() { return Ok(()); }
    let next = out.len().checked_add(data.len() as u64).ok_or(Fail::Output)?;
    support::check_out_len(ctx, "diff", next)?;
    out.try_append(data)?;
    Ok(())
}

fn quotes(c: char) -> bool {
    c == '"' || c <= '\u{001F}' || c == '\u{007F}' || c == ' '
        || matches!(c, '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}'
            | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}

/// Reports whether `label[pos..stop]` holds a scalar that forces quoting, advancing `pos` past every
/// scalar it classified. A scalar straddling `stop` stays at `pos` for the next window. Invalid bytes
/// and control bytes are classified one byte at a time.
fn quote_in_window(label: &[u8], pos: &mut usize, stop: usize) -> bool {
    while *pos < stop {
        let b = label[*pos];
        if b < 0x80 {
            *pos += 1;
            if b == b'"' || b <= b' ' || b == 0x7F { return true; }
            continue;
        }
        let width = match b { 0xC2..=0xDF => 2, 0xE0..=0xEF => 3, 0xF0..=0xF4 => 4, _ => { *pos += 1; continue; } };
        let end = *pos + width;
        if end > label.len() { *pos += 1; continue; }
        if end > stop { return false; }
        match core::str::from_utf8(&label[*pos..end]) {
            Ok(s) => { *pos = end; if s.chars().any(quotes) { return true; } }
            Err(_) => *pos += 1,
        }
    }
    false
}

/// Returns `true` when `label` contains `"`, ASCII control (`0x00..=0x1F`, `0x7F`), or ECMAScript whitespace.
pub(crate) fn needs_quote(label: &[u8]) -> bool {
    let mut pos = 0usize;
    while pos < label.len() {
        let stop = (pos + STEP_BYTES).min(label.len());
        if quote_in_window(label, &mut pos, stop) { return true; }
    }
    false
}

#[inline(never)]
fn emit_label_step(
    ctx: &mut CmdCtx<'_>, out: &mut KChunks, op: &[u8], allow_quote: bool, pos: &mut usize, scan: &mut usize,
    quoted: &mut Option<bool>,
) -> Result<bool, Fail> {
    if quoted.is_none() {
        if !allow_quote { *quoted = Some(false); }
        while quoted.is_none() {
            if ctx.should_yield() { return Ok(false); }
            let end = (*scan + STEP_BYTES).min(op.len());
            charge_bytes(ctx, end.saturating_sub(*scan))?;
            if quote_in_window(op, scan, end) { *quoted = Some(true); } else if *scan >= op.len() { *quoted = Some(false); }
        }
        if let Some(true) = *quoted { append_out(ctx, out, b"\"")?; }
        if op.is_empty() {
            if let Some(true) = *quoted { append_out(ctx, out, b"\"")?; }
            ctx.charge_work(1)?;
            ctx.fiber.burn_ticks(1);
            return Ok(true);
        }
    }
    let q = matches!(*quoted, Some(true));
    while *pos < op.len() {
        if ctx.should_yield() { return Ok(false); }
        let end = (*pos + STEP_BYTES).min(op.len());
        let slice = &op[*pos..end];
        charge_bytes(ctx, slice.len())?;
        if !q {
            append_out(ctx, out, slice)?;
        } else {
            let (mut buf, mut len) = ([0u8; 512], 0usize);
            for &b in slice {
                if len + 4 > buf.len() { append_out(ctx, out, &buf[..len])?; len = 0; }
                match b {
                    b'"' | b'\\' => { buf[len] = b'\\'; buf[len + 1] = b; len += 2; }
                    b'\t' => { buf[len] = b'\\'; buf[len + 1] = b't'; len += 2; }
                    b'\n' => { buf[len] = b'\\'; buf[len + 1] = b'n'; len += 2; }
                    b'\r' => { buf[len] = b'\\'; buf[len + 1] = b'r'; len += 2; }
                    0x00..=0x1F | 0x7F => {
                        buf[len] = b'\\'; buf[len + 1] = b'0' + (b >> 6);
                        buf[len + 2] = b'0' + ((b >> 3) & 7); buf[len + 3] = b'0' + (b & 7);
                        len += 4;
                    }
                    _ => { buf[len] = b; len += 1; }
                }
            }
            append_out(ctx, out, &buf[..len])?;
        }
        *pos = end;
    }
    if q { append_out(ctx, out, b"\"")?; }
    Ok(true)
}

fn push_bytes(buf: &mut [u8; 96], pos: &mut usize, s: &[u8]) {
    for &x in s {
        if let Some(slot) = buf.get_mut(*pos) { *slot = x; *pos += 1; }
    }
}

fn push_u64(buf: &mut [u8; 96], pos: &mut usize, n: u64) {
    let mut tmp = [0u8; 20];
    push_bytes(buf, pos, support::fmt_u64(n, &mut tmp));
}

fn push_range(buf: &mut [u8; 96], pos: &mut usize, lo: u64, hi: u64, unified: bool, ctx_zero: bool) {
    let cnt = hi.saturating_sub(lo);
    if cnt == 0 {
        push_u64(buf, pos, if ctx_zero { 0 } else { lo });
        if unified { push_bytes(buf, pos, b",0"); }
        return;
    }
    push_u64(buf, pos, lo + 1);
    if cnt > 1 {
        push_bytes(buf, pos, b",");
        push_u64(buf, pos, if unified { cnt } else { hi });
    }
}

fn push_ctx_hdr(buf: &mut [u8; 96], pos: &mut usize, pre: &[u8], lo: u64, hi: u64, suf: &[u8]) {
    push_bytes(buf, pos, pre);
    push_range(buf, pos, lo, hi, false, true);
    push_bytes(buf, pos, suf);
}

fn emit_line_step(
    ctx: &mut CmdCtx<'_>, out: &mut KChunks, side: &DiffSide, line_idx: usize, prefix: &[u8], line_pos: &mut u64,
) -> Result<bool, Fail> {
    let Some(ix) = side.line_ix(line_idx) else { return Ok(true); };
    let len = ix.end.saturating_sub(ix.start);
    let mut buf = [0u8; 4130];
    loop {
        if ctx.should_yield() { return Ok(false); }
        let mut off = 0usize;
        if *line_pos == 0 {
            for &b in prefix { if let Some(s) = buf.get_mut(off) { *s = b; off += 1; } }
        }
        let want = len.saturating_sub(*line_pos).min(4096) as usize;
        let n = if want > 0 { side.data.read_at(ix.start + *line_pos, &mut buf[off..off + want]) } else { 0 };
        charge_bytes(ctx, n)?;
        off += n;
        *line_pos += n as u64;
        let done = *line_pos >= len || n < want;
        if done {
            let tail = if ix.had_nl { b"\n".as_slice() } else { b"\n\\ No newline at end of file\n".as_slice() };
            for &b in tail { if let Some(s) = buf.get_mut(off) { *s = b; off += 1; } }
        }
        append_out(ctx, out, &buf[..off])?;
        if done { *line_pos = 0; return Ok(true); }
    }
}

/// Resumable renderer for normal, unified, context, `-q`, and `-s` `diff` outputs.
pub(crate) struct DiffRender {
    pub opts: RenderOpts, phase: u8, lbl_slot: u8, lbl_pos: usize, lbl_scan: usize, lbl_quoted: Option<bool>,
    chg_i: usize, hunk_end: usize, grp_end: usize, grp_old: bool, grp_new: bool, sub_ci: usize, sec: u8,
    cur_line: u64, old_lo: u64, old_hi: u64, new_lo: u64, new_hi: u64, line_pos: u64,
    out: KChunks, written: u64,
}

impl DiffRender {
    pub(crate) fn new(budget: &Budget, opts: RenderOpts) -> Self {
        Self {
            opts, phase: 0, lbl_slot: 0, lbl_pos: 0, lbl_scan: 0, lbl_quoted: None, chg_i: 0,
            hunk_end: 0, grp_end: usize::MAX, grp_old: false, grp_new: false, sub_ci: 0, sec: 0,
            cur_line: 0, old_lo: 0, old_hi: 0, new_lo: 0, new_hi: 0, line_pos: 0,
            out: KChunks::new_in(budget), written: 0,
        }
    }

    /// §4.1: the output container owns a cloned `Budget` handle; replacing it with an empty container on
    /// the transfer account frees the block, releases the charge and drops the handle.
    pub(crate) fn release(&mut self) {
        self.out = KChunks::new_in(&headroom());
    }

    fn emit_lines(&mut self, ctx: &mut CmdCtx<'_>, side: &DiffSide, end: u64, pfx: &[u8]) -> Result<bool, Fail> {
        while self.cur_line < end {
            if !emit_line_step(ctx, &mut self.out, side, self.cur_line as usize, pfx, &mut self.line_pos)? { return Ok(false); }
            self.cur_line += 1;
        }
        Ok(true)
    }

    #[inline(never)]
    fn start_hunk(&mut self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], changes: &KVec<u64>) -> Result<bool, Fail> {
        let Some(first) = chg_at(changes, self.chg_i) else { self.phase = 3; return Ok(false); };
        if ctx.should_yield() { return Ok(true); }
        // The setup charge belongs to the hunk, not to the resume: `grp_end` stays off `usize::MAX`
        // while a grouping pass is open, so a low fuel slice adds yields without adding work units.
        if self.grp_end == usize::MAX {
            ctx.charge_work(1)?;
            ctx.fiber.burn_ticks(1);
        }
        let (mut b, mut p) = ([0u8; 96], 0usize);
        match self.opts.style {
            Style::Normal => {
                (self.old_lo, self.old_hi, self.new_lo, self.new_hi) = (first.old_start, first.old_end, first.new_start, first.new_end);
                push_range(&mut b, &mut p, first.old_start, first.old_end, false, false);
                push_bytes(&mut b, &mut p, &[if first.old_start == first.old_end { b'a' } else if first.new_start == first.new_end { b'd' } else { b'c' }]);
                push_range(&mut b, &mut p, first.new_start, first.new_end, false, false);
                push_bytes(&mut b, &mut p, b"\n");
                self.cur_line = if first.old_start < first.old_end { first.old_start } else { first.new_start };
                self.sec = if first.old_start < first.old_end { 0 } else { 2 };
            }
            Style::Unified | Style::Context => {
                if self.grp_end == usize::MAX {
                    (self.grp_end, self.grp_old, self.grp_new) =
                        (self.chg_i, first.old_end > first.old_start, first.new_end > first.new_start);
                }
                let mut ops = 0u16;
                while let (Some(cur), Some(next)) = (chg_at(changes, self.grp_end), chg_at(changes, self.grp_end.saturating_add(1))) {
                    if ops >= 256 || ctx.should_yield() { return Ok(true); }
                    ctx.charge_work(1)?;
                    ctx.fiber.burn_ticks(1);
                    ops += 1;
                    if next.old_start.saturating_sub(cur.old_end) > 6 { break; }
                    self.grp_end += 1;
                    self.grp_old |= next.old_end > next.old_start;
                    self.grp_new |= next.new_end > next.new_start;
                }
                self.hunk_end = self.grp_end;
                self.grp_end = usize::MAX;
                let Some(last) = chg_at(changes, self.hunk_end) else { self.phase = 3; return Ok(false); };
                self.old_lo = first.old_start.saturating_sub(3);
                self.old_hi = last.old_end.saturating_add(3).min(sides[0].line_count() as u64);
                self.new_lo = first.new_start.saturating_sub(3);
                self.new_hi = last.new_end.saturating_add(3).min(sides[1].line_count() as u64);
                self.sub_ci = self.chg_i;
                if self.opts.style == Style::Unified {
                    push_bytes(&mut b, &mut p, b"@@ -");
                    push_range(&mut b, &mut p, self.old_lo, self.old_hi, true, false);
                    push_bytes(&mut b, &mut p, b" +");
                    push_range(&mut b, &mut p, self.new_lo, self.new_hi, true, false);
                    push_bytes(&mut b, &mut p, b" @@\n");
                    self.cur_line = self.old_lo;
                    self.sec = 0;
                } else {
                    push_ctx_hdr(&mut b, &mut p, b"***************\n*** ", self.old_lo, self.old_hi, b" ****\n");
                    self.cur_line = self.old_lo;
                    self.sec = if self.grp_old { 0 } else { 2 };
                }
            }
        }
        append_out(ctx, &mut self.out, &b[..p])?;
        self.line_pos = 0;
        self.phase = 2;
        Ok(false)
    }

    #[inline(never)]
    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], changes: &KVec<u64>) -> Result<CmdPoll, Fail> {
        if self.phase == 0 {
            if self.opts.equal && !self.opts.report_identical { self.phase = 4; }
            else {
                let banner = self.opts.equal || self.opts.brief;
                if !banner && self.opts.style == Style::Normal { self.phase = 1; }
                let hdr: [&[u8]; 3] = if banner {
                    [b"Files ", b" and ", if self.opts.equal { b" are identical\n" } else { b" differ\n" }]
                } else if self.opts.style == Style::Unified {
                    [b"--- ", b"\n+++ ", b"\n"]
                } else {
                    [b"*** ", b"\n--- ", b"\n"]
                };
                while self.phase == 0 {
                    if self.lbl_slot & 1 == 0 {
                        if let Some(&h) = hdr.get((self.lbl_slot >> 1) as usize) {
                            append_out(ctx, &mut self.out, h)?;
                        }
                        if self.lbl_slot == 4 { self.phase = if banner { 3 } else { 1 }; }
                        self.lbl_slot += 1;
                    } else {
                        let Some(side) = sides.get(usize::from(self.lbl_slot == 3)) else { break; };
                        if !emit_label_step(ctx, &mut self.out, side.operand.as_slice(), !banner, &mut self.lbl_pos, &mut self.lbl_scan, &mut self.lbl_quoted)? {
                            return Ok(CmdPoll::Yield);
                        }
                        self.lbl_pos = 0; self.lbl_scan = 0; self.lbl_quoted = None; self.lbl_slot += 1;
                    }
                }
            }
        }
        while self.phase == 1 || self.phase == 2 {
            if self.phase == 1 {
                if self.start_hunk(ctx, sides, changes)? { return Ok(CmdPoll::Yield); }
                continue;
            }
            if self.opts.style == Style::Context && self.sec == 2 {
                let (mut b, mut p) = ([0u8; 96], 0usize);
                push_ctx_hdr(&mut b, &mut p, b"--- ", self.new_lo, self.new_hi, b" ----\n");
                append_out(ctx, &mut self.out, &b[..p])?;
                if self.grp_new { self.sub_ci = self.chg_i; self.cur_line = self.new_lo; self.sec = 4; }
                else { self.chg_i = self.hunk_end + 1; self.phase = 1; }
                continue;
            }
            let cur_c = if self.sub_ci <= self.hunk_end { chg_at(changes, self.sub_ci) } else { None };
            let (side_idx, target, pfx): (usize, u64, &[u8]) = match self.opts.style {
                Style::Normal => if self.sec == 0 { (0, self.old_hi, b"< ") } else { (1, self.new_hi, b"> ") },
                Style::Unified => match self.sec {
                    0 => (0, cur_c.map_or(self.old_hi, |c| c.old_start), b" "),
                    1 => { let Some(c) = cur_c else { self.phase = 1; continue; }; (0, c.old_end, b"-") }
                    _ => { let Some(c) = cur_c else { self.phase = 1; continue; }; (1, c.new_end, b"+") }
                },
                Style::Context => {
                    let is_new = self.sec >= 4;
                    if self.sec & 1 == 0 {
                        let hi = if is_new { self.new_hi } else { self.old_hi };
                        (usize::from(is_new), cur_c.map_or(hi, |c| if is_new { c.new_start } else { c.old_start }), b"  ")
                    } else {
                        let Some(c) = cur_c else { self.phase = 1; continue; };
                        let p = if is_new {
                            if c.old_end > c.old_start { b"! ".as_slice() } else { b"+ ".as_slice() }
                        } else if c.new_end > c.new_start { b"! ".as_slice() } else { b"- ".as_slice() };
                        (usize::from(is_new), if is_new { c.new_end } else { c.old_end }, p)
                    }
                }
            };
            let Some(side) = sides.get(side_idx) else { break; };
            if !self.emit_lines(ctx, side, target, pfx)? { return Ok(CmdPoll::Yield); }
            match self.opts.style {
                Style::Normal => if self.sec == 0 && self.new_lo < self.new_hi {
                    append_out(ctx, &mut self.out, b"---\n")?; self.cur_line = self.new_lo; self.sec = 2;
                } else { self.chg_i += 1; self.phase = 1; },
                Style::Unified => match self.sec {
                    0 if self.sub_ci <= self.hunk_end => self.sec = 1,
                    1 => { if let Some(c) = cur_c { self.cur_line = c.new_start; } self.sec = 2; }
                    2 => { if let Some(c) = cur_c { self.cur_line = c.old_end; } self.sub_ci += 1; self.sec = 0; }
                    _ => { self.chg_i = self.hunk_end + 1; self.phase = 1; }
                },
                Style::Context => if self.sec & 1 == 0 {
                    if self.sub_ci <= self.hunk_end { self.sec += 1; }
                    else if self.sec < 4 { self.sec = 2; }
                    else { self.chg_i = self.hunk_end + 1; self.phase = 1; }
                } else { self.sub_ci += 1; self.sec -= 1; },
            }
        }
        if self.phase == 3 {
            support::check_out_len(ctx, "diff", self.out.len())?;
            self.phase = 4;
        }
        if matches!(support::flush_chunks(ctx, &self.out, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(i32::from(!self.opts.equal)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::super::CmdFrame;
    use super::super::edit::DiffEdit;
    use super::super::input::{tests::{chk, fiber_with, run_frame, side, TRes}, DiffPrep, DiffStreamEq};
    use crate::fiber::{Outcome, Status};
    use std::vec::Vec;

    struct RenderRun(Option<[DiffSide; 2]>, DiffPrep, DiffStreamEq, DiffEdit, DiffRender, bool, bool, u8);
    impl CmdFrame for RenderRun {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let s = self.0.as_mut().ok_or(Fail::Output)?;
            if self.7 == 0 {
                if !self.1.poll(ctx, s, self.5)? { return Ok(CmdPoll::Yield); }
                self.7 = 1;
            }
            if self.7 == 1 {
                if self.6 {
                    let Some(eq) = self.2.poll(ctx, s, self.5)? else { return Ok(CmdPoll::Yield); };
                    self.4.opts.equal = eq;
                    self.7 = 3;
                } else {
                    if !self.3.poll(ctx, s, self.5)? { return Ok(CmdPoll::Yield); }
                    self.4.opts.equal = chg_count(&self.3.changes) == 0;
                    self.7 = 3;
                }
            }
            self.4.poll(ctx, s, &self.3.changes)
        }
    }

    fn run_render(
        la: &[u8], a: &[u8], lb: &[u8], b: &[u8], style: Style, brief: bool, rep_id: bool, fold: bool, ov: &[(&str, u64)], fuel: u64,
    ) -> Result<(Vec<u8>, i32, Status, Option<std::string::String>, usize), std::string::String> {
        let mut f = fiber_with(0, ov, |_| Ok(()))?;
        let mut s = [side(&f, la)?, side(&f, lb)?];
        if !a.is_empty() { s[0].data.try_append(a).map_err(|e| std::format!("{e:?}"))?; }
        if !b.is_empty() { s[1].data.try_append(b).map_err(|e| std::format!("{e:?}"))?; }
        let opts = RenderOpts { style, brief, report_identical: rep_id, equal: false };
        let frame = RenderRun(
            Some(s), DiffPrep::new(f.live_budget()), DiffStreamEq::new(), DiffEdit::new(f.live_budget()),
            DiffRender::new(f.live_budget(), opts), fold, brief, 0,
        );
        let (exit, st, lim, yields) = run_frame(&mut f, frame, fuel)?;
        let mut out = Vec::new();
        f.drain_output(false, 65_536, |c| out.extend_from_slice(c));
        Ok((out, exit, st, lim, yields))
    }

    #[test]
    fn render_normal_markers_cr_nul_and_brief() -> TRes {
        for (a, b, style, want) in [
            (&b""[..], &b"one\ntwo\n"[..], Style::Normal, &b"0a1,2\n> one\n> two\n"[..]),
            (b"one\ntwo\n", b"", Style::Normal, b"1,2d0\n< one\n< two\n"),
            (b"top\nx\n", b"top\ny1\ny2\n", Style::Normal, b"2c2,3\n< x\n---\n> y1\n> y2\n"),
            (b"top\ny1\ny2\n", b"top\nx\n", Style::Normal, b"2,3c2\n< y1\n< y2\n---\n> x\n"),
            (b"a", b"a\n", Style::Normal, b"1c1\n< a\n\\ No newline at end of file\n---\n> a\n"),
            (b"a", b"a\n", Style::Unified, b"--- ano\n+++ anl\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+a\n"),
            (b"a", b"a\n", Style::Context, b"*** ano\n--- anl\n***************\n*** 1 ****\n! a\n\\ No newline at end of file\n--- 1 ----\n! a\n"),
            (b"a", b"b", Style::Normal, b"1c1\n< a\n\\ No newline at end of file\n---\n> b\n\\ No newline at end of file\n"),
            (b"a\r\nb\r\n", b"a\nb\n", Style::Normal, b"1,2c1,2\n< a\r\n< b\r\n---\n> a\n> b\n"),
            (b"a\r\nb\r\n", b"a\nb\n", Style::Unified, b"--- ano\n+++ anl\n@@ -1,2 +1,2 @@\n-a\r\n-b\r\n+a\n+b\n"),
            (b"a\0b\n", b"a\0c\n", Style::Normal, b"1c1\n< a\0b\n---\n> a\0c\n"),
            (b"a\0b\n", b"a\0c\n", Style::Unified, b"--- ano\n+++ anl\n@@ -1 +1 @@\n-a\0b\n+a\0c\n"),
        ] {
            let (out, ex, st, _, _) = run_render(b"ano", a, b"anl", b, style, false, false, false, &[], 10_000)?;
            chk(st == Status::Completed && ex == 1 && out == want, &std::format!("st={st:?} ex={ex} got={out:?} want={want:?}"))?;
        }
        let (out_eq, ex_eq, _, _, _) = run_render(b"a", b"x\n", b"b", b"x\n", Style::Unified, false, false, false, &[], 10_000)?;
        chk(ex_eq == 0 && out_eq.is_empty(), "equal silent")?;
        let (out_s, ex_s, _, _, _) = run_render(b"a b", b"x\n", b"c\"d", b"x\n", Style::Unified, true, true, false, &[], 10_000)?;
        chk(ex_s == 0 && out_s == b"Files a b and c\"d are identical\n", "-qs equal")?;
        let (out_q, ex_q, _, _, _) = run_render(b"a b", b"x\n", b"target", b"y\n", Style::Normal, true, true, false, &[], 10_000)?;
        chk(ex_q == 1 && out_q == b"Files a b and target differ\n", "-qs differ")
    }

    #[test]
    fn render_label_quoting_all_categories() -> TRes {
        for (la, lb, want_hdr) in [
            (&b"a b"[..], &b"c\"d\te"[..], &b"--- \"a b\"\n+++ \"c\\\"d\\te\"\n"[..]),
            (b"x\ny", b"target", b"--- \"x\\ny\"\n+++ target\n"),
            (b"back\\slash", "u\u{00A0}s".as_bytes(), "--- back\\slash\n+++ \"u\u{00A0}s\"\n".as_bytes()),
            (b"a'b", "é\u{0085}".as_bytes(), "--- a'b\n+++ é\u{0085}\n".as_bytes()),
            (&[0xff, 0xfe], &[b'a', b' ', 0xff], &[b"--- ".as_slice(), &[0xff, 0xfe], b"\n+++ \"a ", &[0xff], b"\"\n"].concat()),
            (&b"\0\x0b\x0c\r\x1b\x7f"[..], &b"a\\b\"c"[..], &b"--- \"\\000\\013\\014\\r\\033\\177\"\n+++ \"a\\\\b\\\"c\"\n"[..]),
        ] {
            let (out, ex, _, _, _) = run_render(la, b"1\n", lb, b"2\n", Style::Unified, false, false, false, &[], 10_000)?;
            chk(ex == 1 && out.starts_with(want_hdr), "quoting header")?;
        }
        chk(needs_quote(b"\"x") && needs_quote(b"a\\b\"") && !needs_quote(b"a\\b'c"), "needs_quote edge")?;
        for ws in ["\u{00A0}", "\u{1680}", "\u{2000}", "\u{200A}", "\u{2028}", "\u{2029}", "\u{202F}", "\u{205F}", "\u{3000}", "\u{FEFF}"] {
            chk(needs_quote(ws.as_bytes()), ws)?;
        }
        Ok(())
    }

    #[test]
    fn render_context_pure_edits_windows_and_fold() -> TRes {
        let ten = b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
        let tenx = b"1\nX\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
        let gap6 = b"1X\n2\n3\n4\n5\n6\n7\n8X\n9\n10\n";
        let gap7 = b"1X\n2\n3\n4\n5\n6\n7\n8\n9X\n10\n";
        for (la, a, lb, b, st, fold, want) in [
            (&b"ten"[..], &ten[..], &b"tenx"[..], &tenx[..], Style::Context, false,
             &b"*** ten\n--- tenx\n***************\n*** 1,4 ****\n--- 1,5 ----\n  1\n+ X\n  2\n  3\n  4\n"[..]),
            (b"tenx", tenx, b"ten", ten, Style::Context, false,
             b"*** tenx\n--- ten\n***************\n*** 1,5 ****\n  1\n- X\n  2\n  3\n  4\n--- 1,4 ----\n"),
            (b"empty", b"", b"ten", ten, Style::Unified, false,
             b"--- empty\n+++ ten\n@@ -0,0 +1,10 @@\n+1\n+2\n+3\n+4\n+5\n+6\n+7\n+8\n+9\n+10\n"),
            (b"empty", b"", b"ten", ten, Style::Context, false,
             b"*** empty\n--- ten\n***************\n*** 0 ****\n--- 1,10 ----\n+ 1\n+ 2\n+ 3\n+ 4\n+ 5\n+ 6\n+ 7\n+ 8\n+ 9\n+ 10\n"),
            (b"ten", ten, b"empty", b"", Style::Context, false,
             b"*** ten\n--- empty\n***************\n*** 1,10 ****\n- 1\n- 2\n- 3\n- 4\n- 5\n- 6\n- 7\n- 8\n- 9\n- 10\n--- 0 ----\n"),
            (b"base", ten, b"gap6", gap6, Style::Unified, false,
             b"--- base\n+++ gap6\n@@ -1,10 +1,10 @@\n-1\n+1X\n 2\n 3\n 4\n 5\n 6\n 7\n-8\n+8X\n 9\n 10\n"),
            (b"base", ten, b"gap7", gap7, Style::Context, false,
             b"*** base\n--- gap7\n***************\n*** 1,4 ****\n! 1\n  2\n  3\n  4\n--- 1,4 ----\n! 1X\n  2\n  3\n  4\n***************\n*** 6,10 ****\n  6\n  7\n  8\n! 9\n  10\n--- 6,10 ----\n  6\n  7\n  8\n! 9X\n  10\n"),
            (b"ca", b"Alpha\nBETA\nGamma\nDELTA", b"cb", b"alpha\nEDIT\ngamma\ndelta", Style::Unified, true,
             b"--- ca\n+++ cb\n@@ -1,4 +1,4 @@\n Alpha\n-BETA\n+EDIT\n Gamma\n DELTA\n\\ No newline at end of file\n"),
            (b"ca", b"Alpha\nBETA\nGamma\nDELTA", b"cb", b"alpha\nEDIT\ngamma\ndelta", Style::Context, true,
             b"*** ca\n--- cb\n***************\n*** 1,4 ****\n  Alpha\n! BETA\n  Gamma\n  DELTA\n\\ No newline at end of file\n--- 1,4 ----\n  alpha\n! EDIT\n  gamma\n  delta\n\\ No newline at end of file\n"),
        ] {
            let (out, ex, status, _, _) = run_render(la, a, lb, b, st, false, false, fold, &[], 10_000)?;
            chk(status == Status::Completed && ex == 1 && out == want, "context/window/fold")?;
        }
        Ok(())
    }

    #[test]
    fn render_resumption_and_limits() -> TRes {
        let mut big_a = std::vec![b'x'; 20_000]; big_a.push(b'\n');
        let mut big_b = std::vec![b'y'; 20_000]; big_b.push(b'\n');
        let mut big_lbl = std::vec![b'z'; 18_000]; big_lbl[0] = b' ';
        let (out, ex, st, _, yields) = run_render(&big_lbl, &big_a, b"b", &big_b, Style::Unified, false, false, false, &[], 1)?;
        let mut want = std::vec![b'-', b'-', b'-', b' ', b'"'];
        want.extend_from_slice(&big_lbl);
        want.extend_from_slice(b"\"\n+++ b\n@@ -1 +1 @@\n-");
        want.extend_from_slice(&big_a);
        want.push(b'+');
        want.extend_from_slice(&big_b);
        chk(st == Status::Completed && ex == 1 && yields >= 10 && out == want, "long line+label fuel=1")?;

        for (ov, want_lim) in [
            (&[("maxOutputSize", 10)][..], "maxOutputSize"),
            (&[("maxOutputSize", 1000), ("maxStringLength", 10)][..], "maxStringLength"),
            (&[("maxWorkUnits", 12)][..], "maxWorkUnits"),
        ] {
            let (o, _, s, l, _) = run_render(b"a", b"old\n", b"b", b"new\n", Style::Unified, false, false, false, ov, 10_000)?;
            chk(s == Status::LimitExceeded && l.as_deref() == Some(want_lim) && o.is_empty(), want_lim)?;
        }

        let mut f = fiber_with(0, &[("maxOutputSize", 20)], |_| Ok(()))?;
        f.write_out(crate::fiber::Chan::Stdout, b"prev\n").map_err(|e| std::format!("{e:?}"))?;
        let mut sides = [side(&f, b"a")?, side(&f, b"b")?];
        sides[0].data.try_append(b"1\n2\n3\n").map_err(|e| std::format!("{e:?}"))?;
        sides[1].data.try_append(b"a\nb\nc\n").map_err(|e| std::format!("{e:?}"))?;
        let opts = RenderOpts { style: Style::Normal, brief: false, report_identical: false, equal: false };
        let frame = RenderRun(Some(sides), DiffPrep::new(f.live_budget()), DiffStreamEq::new(), DiffEdit::new(f.live_budget()), DiffRender::new(f.live_budget(), opts), false, false, 0);
        let (_, st_p, _, _) = run_frame(&mut f, frame, 10_000)?;
        let mut kept = Vec::new();
        f.drain_output(false, 1024, |c| kept.extend_from_slice(c));
        chk(st_p == Status::LimitExceeded && kept == b"prev\n", "prior stdout survives preflight fail")
    }
    struct Hunks(Option<[DiffSide; 2]>, DiffPrep, KVec<u64>, DiffRender, bool);
    impl CmdFrame for Hunks {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let s = self.0.as_mut().ok_or(Fail::Output)?;
            if !self.4 {
                if !self.1.poll(ctx, s, false)? { return Ok(CmdPoll::Yield); }
                self.4 = true;
            }
            self.3.poll(ctx, s, &self.2)
        }
    }

    /// Renders a hand-built change list, so a coalesced hunk can exceed the grouping record budget.
    fn run_hunks(a: &[u8], b: &[u8], chg: &[u64], style: Style) -> Result<(Vec<u8>, u64), std::string::String> {
        let (out, _, st, lim, work) = run_hunks_at(a, b, chg, style, 200_000, &[])?;
        chk(st == Status::Completed && lim.is_none(), "coalesced hunk completes")?;
        Ok((out, work))
    }

    /// `run_hunks` under an explicit fuel slice and limit overrides, reporting exit, status and limit.
    fn run_hunks_at(
        a: &[u8], b: &[u8], chg: &[u64], style: Style, fuel: u64, ov: &[(&str, u64)],
    ) -> Result<(Vec<u8>, i32, Status, Option<std::string::String>, u64), std::string::String> {
        let mut f = fiber_with(0, ov, |_| Ok(()))?;
        let mut sides = [side(&f, b"old")?, side(&f, b"new")?];
        sides[0].data.try_append(a).map_err(|e| std::format!("{e:?}"))?;
        sides[1].data.try_append(b).map_err(|e| std::format!("{e:?}"))?;
        let mut changes = KVec::new_in(f.live_budget());
        changes.try_extend_from_slice(chg).map_err(|e| std::format!("{e:?}"))?;
        let opts = RenderOpts { style, brief: false, report_identical: false, equal: chg.is_empty() };
        let frame = Hunks(Some(sides), DiffPrep::new(f.live_budget()), changes, DiffRender::new(f.live_budget(), opts), false);
        let before = f.work.get();
        let (exit, st, lim, _) = run_frame(&mut f, frame, fuel)?;
        let work = f.work.get() - before;
        let mut out = Vec::new();
        f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
        Ok((out, exit, st, lim, work))
    }

    #[test]
    fn render_hunk_grouping_charges_each_merged_record() -> TRes {
        let (mut old, mut new, mut chg) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..300u64 {
            old.extend_from_slice(b"keep\n");
            new.extend_from_slice(std::format!("i{i}\nkeep\n").as_bytes());
            chg.extend_from_slice(&[i, i, 2 * i, 2 * i + 1]);
        }
        let (quiet, base) = run_hunks(&old, &old, &[], Style::Context)?;
        chk(quiet.is_empty(), "equal render stays silent")?;
        let (out, work) = run_hunks(&old, &new, &chg, Style::Context)?;
        chk(out.starts_with(b"*** old\n--- new\n***************\n*** 1,300 ****\n--- 1,600 ----\n+ i0\n  keep\n+ i1\n  keep\n"), "one context hunk")?;
        chk(out.ends_with(b"+ i299\n  keep\n"), "last insertion emitted once")?;
        chk(out.windows(16).filter(|w| *w == b"***************\n").count() == 1, "hunk not split")?;
        let lines = out.iter().filter(|b| **b == b'\n').count() as u64;
        chk(work >= base + 300 + lines, &std::format!("grouping charges one unit per merged record: work={work} base={base} lines={lines}"))?;
        let (mut oldu, mut newu, mut chgu) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..300u64 {
            oldu.extend_from_slice(std::format!("o{i}\nkeep\n").as_bytes());
            newu.extend_from_slice(std::format!("n{i}\nkeep\n").as_bytes());
            chgu.extend_from_slice(&[2 * i, 2 * i + 1, 2 * i, 2 * i + 1]);
        }
        let (outu, worku) = run_hunks(&oldu, &newu, &chgu, Style::Unified)?;
        chk(outu.starts_with(b"--- old\n+++ new\n@@ -1,600 +1,600 @@\n-o0\n+n0\n keep\n-o1\n+n1\n"), "one unified hunk")?;
        chk(outu.ends_with(b"+n299\n keep\n"), "last replacement emitted once")?;
        chk(outu.iter().filter(|b| **b == b'@').count() == 4, "hunk header once")?;
        let linesu = outu.iter().filter(|b| **b == b'\n').count() as u64;
        chk(worku >= base + 300 + linesu, &std::format!("grouping charges one unit per merged replacement: work={worku} base={base} lines={linesu}"))
    }

    #[test]
    fn render_hunk_setup_charged_once_per_hunk() -> TRes {
        let (mut old, mut new, mut chg) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..300u64 {
            old.extend_from_slice(std::format!("o{i}\nkeep\n").as_bytes());
            new.extend_from_slice(std::format!("n{i}\nkeep\n").as_bytes());
            chg.extend_from_slice(&[2 * i, 2 * i + 1, 2 * i, 2 * i + 1]);
        }
        let (want, ex, st, lim, work) = run_hunks_at(&old, &new, &chg, Style::Unified, 200_000, &[])?;
        chk(ex == 1 && st == Status::Completed && lim.is_none(), "uncapped crowded hunk completes")?;
        chk(want.starts_with(b"--- old\n+++ new\n@@ -1,600 +1,600 @@\n-o0\n+n0\n keep\n"), "recorded unified header")?;
        chk(want.ends_with(b"+n299\n keep\n") && want.iter().filter(|b| **b == b'@').count() == 4, "one hunk")?;
        let cap = [("maxWorkUnits", work)];
        for fuel in [200_000u64, 1] {
            let (out, ex_f, st_f, lim_f, work_f) = run_hunks_at(&old, &new, &chg, Style::Unified, fuel, &cap)?;
            chk(ex_f == 1 && st_f == Status::Completed && lim_f.is_none() && work_f == work,
                &std::format!("fuel {fuel}: exit={ex_f} st={st_f:?} lim={lim_f:?} work={work_f} capped={work}"))?;
            chk(out == want, &std::format!("fuel {fuel}: rendered bytes differ from the uncapped run"))?;
        }
        Ok(())
    }

    #[test]
    fn render_label_quote_scan_charges_each_window() -> TRes {
        let mut mid = std::vec![b'z'; 40_000];
        *mid.last_mut().ok_or("label tail")? = b' ';
        let (out, ex, st, _, _) = run_render(&mid, b"1\n", b"b", b"2\n", Style::Unified, false, false, false, &[], 1)?;
        let mut want = std::vec![b'-', b'-', b'-', b' ', b'"'];
        want.extend_from_slice(&mid);
        want.extend_from_slice(b"\"\n+++ b\n@@ -1 +1 @@\n-1\n+2\n");
        chk(st == Status::Completed && ex == 1 && out == want, "tail whitespace label is quoted")?;
        let mut tail = std::vec![b'z'; 180_000];
        *tail.last_mut().ok_or("label tail")? = b' ';
        let mut head = tail.clone();
        head[0] = b' ';
        *head.last_mut().ok_or("label tail")? = b'z';
        let cap = &[("maxWorkUnits", 1_000)][..];
        let (o_cap, _, s_cap, l_cap, _) = run_render(&tail, b"1\n", b"b", b"2\n", Style::Unified, false, false, false, cap, 10_000)?;
        chk(s_cap == Status::LimitExceeded && l_cap.as_deref() == Some("maxWorkUnits") && o_cap.is_empty(), "scan charged per window")?;
        let (o_head, _, s_head, _, _) = run_render(&head, b"1\n", b"b", b"2\n", Style::Unified, false, false, false, cap, 10_000)?;
        chk(s_head == Status::Completed && o_head.starts_with(b"--- \" z"), "same-length label under the cap")
    }
}
