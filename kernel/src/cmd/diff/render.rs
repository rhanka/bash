//! Shared change-range grouping, label quoting, and resumable diff renderers.
use super::super::support;
use super::super::{CmdCtx, CmdPoll};
use super::edit::{chg_at, chg_count};
use super::input::{charge_bytes, DiffSide, STEP_BYTES};
use crate::fiber::Fail;
use crate::mem::{Budget, KChunks, KVec};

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

/// Returns `true` when `label` contains `"`, ASCII control (`0x00..=0x1F`, `0x7F`), or ECMAScript whitespace.
pub(crate) fn needs_quote(label: &[u8]) -> bool {
    for chunk in label.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '"' || c <= '\u{001F}' || c == '\u{007F}' || c == ' '
                || matches!(c, '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}'
                    | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
            { return true; }
        }
    }
    false
}

fn emit_label_step(
    ctx: &mut CmdCtx<'_>, out: &mut KChunks, op: &[u8], allow_quote: bool, pos: &mut usize, quoted: &mut Option<bool>,
) -> Result<bool, Fail> {
    let q = match *quoted {
        Some(q) => q,
        None => {
            if ctx.should_yield() { return Ok(false); }
            let q = allow_quote && needs_quote(op);
            if q { append_out(ctx, out, b"\"")?; }
            *quoted = Some(q);
            if op.is_empty() {
                if q { append_out(ctx, out, b"\"")?; }
                ctx.charge_work(1)?;
                ctx.fiber.burn_ticks(1);
                return Ok(true);
            }
            q
        }
    };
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
    let end = (*pos + s.len()).min(buf.len());
    let take = end - *pos;
    buf[*pos..end].copy_from_slice(&s[..take]);
    *pos = end;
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

fn emit_line_step(
    ctx: &mut CmdCtx<'_>, out: &mut KChunks, side: &DiffSide, line_idx: usize, prefix: &[u8], line_pos: &mut u64,
) -> Result<bool, Fail> {
    if ctx.should_yield() { return Ok(false); }
    let Some(ix) = side.line_ix(line_idx) else { return Ok(true); };
    let len = ix.end.saturating_sub(ix.start);
    if *line_pos == 0 { append_out(ctx, out, prefix)?; }
    if len == 0 {
        charge_bytes(ctx, 0)?;
    } else {
        let mut buf = [0u8; 4096];
        while *line_pos < len {
            if *line_pos > 0 && ctx.should_yield() { return Ok(false); }
            let want = (len - *line_pos).min(4096) as usize;
            let n = side.data.read_at(ix.start + *line_pos, &mut buf[..want]);
            charge_bytes(ctx, n)?;
            append_out(ctx, out, &buf[..n])?;
            *line_pos += n as u64;
            if n == 0 { break; }
        }
    }
    append_out(ctx, out, if ix.had_nl { b"\n" } else { b"\n\\ No newline at end of file\n" })?;
    *line_pos = 0;
    Ok(true)
}

fn hunk_end_idx(changes: &KVec<u64>, start: usize) -> usize {
    let (mut end, total) = (start, chg_count(changes));
    while end + 1 < total {
        let (Some(cur), Some(next)) = (chg_at(changes, end), chg_at(changes, end + 1)) else { break; };
        if next.old_start.saturating_sub(cur.old_end) <= 6 { end += 1; } else { break; }
    }
    end
}

fn has_edits(changes: &KVec<u64>, start: usize, end: usize, is_new: bool) -> bool {
    (start..=end).any(|i| {
        chg_at(changes, i).is_some_and(|c| if is_new { c.new_end > c.new_start } else { c.old_end > c.old_start })
    })
}

/// Resumable renderer for normal, unified, context, `-q`, and `-s` `diff` outputs.
pub(crate) struct DiffRender {
    opts: RenderOpts, phase: u8, lbl_slot: u8, lbl_pos: usize, lbl_quoted: Option<bool>,
    chg_i: usize, hunk_end: usize, sub_ci: usize, sec: u8, cur_line: u64,
    old_lo: u64, old_hi: u64, new_lo: u64, new_hi: u64, line_pos: u64,
    out: KChunks, written: u64,
}

impl DiffRender {
    pub(crate) fn new(budget: &Budget, opts: RenderOpts) -> Self {
        Self {
            opts, phase: 0, lbl_slot: 0, lbl_pos: 0, lbl_quoted: None, chg_i: 0, hunk_end: 0,
            sub_ci: 0, sec: 0, cur_line: 0, old_lo: 0, old_hi: 0, new_lo: 0, new_hi: 0,
            line_pos: 0, out: KChunks::new_in(budget), written: 0,
        }
    }

    fn emit_lines(&mut self, ctx: &mut CmdCtx<'_>, side: &DiffSide, end: u64, pfx: &[u8]) -> Result<bool, Fail> {
        while self.cur_line < end {
            if !emit_line_step(ctx, &mut self.out, side, self.cur_line as usize, pfx, &mut self.line_pos)? { return Ok(false); }
            self.cur_line += 1;
        }
        Ok(true)
    }

    fn start_hunk(&mut self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], changes: &KVec<u64>) -> Result<bool, Fail> {
        let Some(first) = chg_at(changes, self.chg_i) else { self.phase = 3; return Ok(false); };
        if ctx.should_yield() { return Ok(true); }
        ctx.charge_work(1)?;
        ctx.fiber.burn_ticks(1);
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
                self.hunk_end = hunk_end_idx(changes, self.chg_i);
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
                    push_bytes(&mut b, &mut p, b"***************\n*** ");
                    push_range(&mut b, &mut p, self.old_lo, self.old_hi, false, true);
                    push_bytes(&mut b, &mut p, b" ****\n");
                    let old_ed = has_edits(changes, self.chg_i, self.hunk_end, false);
                    self.cur_line = self.old_lo;
                    self.sec = if old_ed { 0 } else { 2 };
                }
            }
        }
        append_out(ctx, &mut self.out, &b[..p])?;
        self.line_pos = 0;
        self.phase = 2;
        Ok(false)
    }

    fn context_side_step(&mut self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], changes: &KVec<u64>, is_new: bool) -> Result<bool, Fail> {
        let (hi, side) = if is_new { (self.new_hi, &sides[1]) } else { (self.old_hi, &sides[0]) };
        if self.sec & 1 == 0 {
            let target = chg_at(changes, self.sub_ci).filter(|_| self.sub_ci <= self.hunk_end).map_or(hi, |c| if is_new { c.new_start } else { c.old_start });
            if !self.emit_lines(ctx, side, target, b"  ")? { return Ok(false); }
            if self.sub_ci <= self.hunk_end { self.sec += 1; } else if !is_new { self.sec = 2; } else { self.chg_i = self.hunk_end + 1; self.phase = 1; }
        } else {
            let Some(c) = chg_at(changes, self.sub_ci) else { self.phase = 1; return Ok(true); };
            let (end, pfx) = if is_new { (c.new_end, if c.old_end > c.old_start { b"! ".as_slice() } else { b"+ ".as_slice() }) }
                else { (c.old_end, if c.new_end > c.new_start { b"! ".as_slice() } else { b"- ".as_slice() }) };
            if !self.emit_lines(ctx, side, end, pfx)? { return Ok(false); }
            self.sub_ci += 1;
            self.sec -= 1;
        }
        Ok(true)
    }

    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, sides: &[DiffSide; 2], changes: &KVec<u64>) -> Result<CmdPoll, Fail> {
        if self.phase == 0 && self.opts.equal && !self.opts.report_identical { self.phase = 4; }
        let banner = self.opts.equal || self.opts.brief;
        while self.phase == 0 {
            match self.lbl_slot {
                0 => {
                    let s = if banner { b"Files ".as_slice() } else if self.opts.style == Style::Unified { b"--- ".as_slice() } else if self.opts.style == Style::Context { b"*** ".as_slice() } else { self.phase = 1; break; };
                    append_out(ctx, &mut self.out, s)?;
                    self.lbl_slot = 1;
                }
                1 | 3 => {
                    let slot = usize::from(self.lbl_slot == 3);
                    if !emit_label_step(ctx, &mut self.out, sides[slot].operand.as_slice(), !banner, &mut self.lbl_pos, &mut self.lbl_quoted)? { return Ok(CmdPoll::Yield); }
                    self.lbl_pos = 0; self.lbl_quoted = None; self.lbl_slot += 1;
                }
                2 => {
                    let s = if banner { b" and ".as_slice() } else if self.opts.style == Style::Unified { b"\n+++ ".as_slice() } else { b"\n--- ".as_slice() };
                    append_out(ctx, &mut self.out, s)?;
                    self.lbl_slot = 3;
                }
                _ => {
                    let s = if self.opts.equal { b" are identical\n".as_slice() } else if self.opts.brief { b" differ\n".as_slice() } else { b"\n".as_slice() };
                    append_out(ctx, &mut self.out, s)?;
                    self.phase = if banner { 3 } else { 1 };
                }
            }
        }
        while self.phase == 1 || self.phase == 2 {
            if self.phase == 1 {
                if self.start_hunk(ctx, sides, changes)? { return Ok(CmdPoll::Yield); }
                continue;
            }
            match self.opts.style {
                Style::Normal => if self.sec == 0 {
                    if !self.emit_lines(ctx, &sides[0], self.old_hi, b"< ")? { return Ok(CmdPoll::Yield); }
                    if self.new_lo < self.new_hi { append_out(ctx, &mut self.out, b"---\n")?; self.cur_line = self.new_lo; self.sec = 2; }
                    else { self.chg_i += 1; self.phase = 1; }
                } else {
                    if !self.emit_lines(ctx, &sides[1], self.new_hi, b"> ")? { return Ok(CmdPoll::Yield); }
                    self.chg_i += 1; self.phase = 1;
                },
                Style::Unified => match self.sec {
                    0 => {
                        let target = chg_at(changes, self.sub_ci).filter(|_| self.sub_ci <= self.hunk_end).map_or(self.old_hi, |c| c.old_start);
                        if !self.emit_lines(ctx, &sides[0], target, b" ")? { return Ok(CmdPoll::Yield); }
                        if self.sub_ci <= self.hunk_end { self.sec = 1; } else { self.chg_i = self.hunk_end + 1; self.phase = 1; }
                    }
                    1 => {
                        let Some(c) = chg_at(changes, self.sub_ci) else { self.phase = 1; continue; };
                        if !self.emit_lines(ctx, &sides[0], c.old_end, b"-")? { return Ok(CmdPoll::Yield); }
                        self.cur_line = c.new_start; self.sec = 2;
                    }
                    _ => {
                        let Some(c) = chg_at(changes, self.sub_ci) else { self.phase = 1; continue; };
                        if !self.emit_lines(ctx, &sides[1], c.new_end, b"+")? { return Ok(CmdPoll::Yield); }
                        self.cur_line = c.old_end; self.sub_ci += 1; self.sec = 0;
                    }
                },
                Style::Context => if self.sec == 2 {
                    let (mut b, mut p) = ([0u8; 96], 0usize);
                    push_bytes(&mut b, &mut p, b"--- ");
                    push_range(&mut b, &mut p, self.new_lo, self.new_hi, false, true);
                    push_bytes(&mut b, &mut p, b" ----\n");
                    append_out(ctx, &mut self.out, &b[..p])?;
                    if has_edits(changes, self.chg_i, self.hunk_end, true) { self.sub_ci = self.chg_i; self.cur_line = self.new_lo; self.sec = 3; }
                    else { self.chg_i = self.hunk_end + 1; self.phase = 1; }
                } else if !self.context_side_step(ctx, sides, changes, self.sec >= 3)? {
                    return Ok(CmdPoll::Yield);
                },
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
