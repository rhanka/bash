use super::support::{
    self,
    lines::{LineOut, LineScan, LineStep},
    Dash, Inputs,
};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::mem::{Budget, TryClone};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "column", kind: CommandKind::Standard, flags: &["-t", "-s", "-o", "-c", "-n"], start }];

const HELP: &str = "column - columnate lists\n\nUsage: column [OPTION]... [FILE]...\n\nDescription:\n  Format input into multiple columns. By default, fills rows first. Use -t to create a table based on whitespace-delimited input.\n\nOptions:\n  -t           Create a table (determine columns from input)\n  -s SEP       Input field delimiter (default: whitespace)\n  -o SEP       Output field delimiter (default: two spaces)\n  -c WIDTH     Output width for fill mode (default: 80)\n  -n           Don't merge multiple adjacent delimiters\n\nExamples:\n  ls | column              # Fill columns with ls output\n  cat data | column -t     # Format as table\n  column -t -s ',' file    # Format CSV as table\n  column -c 40 file        # Fill 40-char wide columns\n";

fn width_error(ctx: &mut CmdCtx<'_>, val: &[u8]) -> Result<CmdPoll, Fail> {
    let parsed = support::parse_js_int(val);
    let mut text = KBytes::new_in(ctx.live_budget());
    text.try_extend_from_slice(b"invalid width: ")?;
    match parsed {
        None => text.try_extend_from_slice(b"NaN")?,
        Some(v) if v < 0 => {
            text.try_push(b'-')?;
            let mut buf = [0u8; 20];
            text.try_extend_from_slice(support::fmt_u64(v.unsigned_abs(), &mut buf))?;
        }
        Some(v) => {
            let mut buf = [0u8; 20];
            text.try_extend_from_slice(support::fmt_u64(v as u64, &mut buf))?;
        }
    }
    support::usage_error(ctx, "column", &text, 1)
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut table, mut no_merge, mut after_dd) = (false, false, false);
    let (mut width, mut sep, mut out_sep): (u64, Option<KBytes>, Option<KBytes>) = (80, None, None);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(arg.try_clone()?)?;
        } else if w == b"--" {
            after_dd = true;
        } else if w == b"--table" {
            table = true;
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "column", w);
        } else {
            let mut p = 1usize;
            while let Some(&c) = w.get(p) {
                match c {
                    b't' => table = true,
                    b'n' => no_merge = true,
                    b's' | b'o' | b'c' => {
                        let val: &[u8] = if p.saturating_add(1) < w.len() {
                            w.get(p.saturating_add(1)..).unwrap_or(b"")
                        } else if let Some(next) = args.get(i.saturating_add(1)) {
                            i = i.saturating_add(1);
                            next.as_slice()
                        } else {
                            support::write_stderr_parts(ctx, &[b"column: option requires an argument -- '", &[c], b"'\n"])?;
                            return Ok(CmdPoll::Done(1));
                        };
                        match c {
                            b's' => sep = Some(crate::util::bytes_in(val, ctx.live_budget())?),
                            b'o' => out_sep = Some(crate::util::bytes_in(val, ctx.live_budget())?),
                            _ => match support::parse_js_int(val) {
                                Some(v) if v > 0 => width = v as u64,
                                _ => return width_error(ctx, val),
                            },
                        }
                        break;
                    }
                    _ => return support::invalid_bundle_opt(ctx, "column", w.get(p..).unwrap_or(b"")),
                }
                p = p.saturating_add(1);
            }
        }
        i = i.saturating_add(1);
    }
    let inputs = Inputs::new(ctx, "column", operands, Dash::Path)?;
    let b = ctx.live_budget().clone();
    let mut frame = ColumnFrame {
        inputs, table, no_merge, width, sep, out_sep,
        lines: LineScan::new(ctx.live_budget()), phase: Phase::Acquire,
        text_lines: KVec::new_in(&b), cur: KBytes::new_in(&b), cur_open: false,
        out_buf: KChunks::new_in(&b), written: 0,
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

enum Phase { Acquire, Collect, Emit, Flush }

struct ColumnFrame {
    inputs: Inputs, table: bool, no_merge: bool, width: u64,
    sep: Option<KBytes>, out_sep: Option<KBytes>,
    lines: LineScan, phase: Phase,
    text_lines: KVec<KBytes>, cur: KBytes, cur_open: bool,
    out_buf: KChunks, written: u64,
}

fn utf16_len(s: &[u8]) -> u64 {
    // JS string length of the lossy UTF-8 view: scalars by UTF-16 units, invalid bytes by 1.
    let (mut n, mut pos) = (0u64, 0usize);
    while pos < s.len() {
        match s.get(pos..).and_then(|x| x.utf8_chunks().next()) {
            Some(chunk) if !chunk.valid().is_empty() => {
                let units: u64 = chunk.valid().chars().fold(0u64, |a, c| a.saturating_add(c.len_utf16() as u64));
                n = n.saturating_add(units);
                pos = pos.saturating_add(chunk.valid().len());
            }
            _ => { n = n.saturating_add(1); pos = pos.saturating_add(1); }
        }
    }
    n
}

fn is_ws(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\r' | 0x0b | 0x0c) }

fn find_sep(line: &[u8], sep: &[u8], from: usize) -> Option<usize> {
    let mut p = from;
    while p.saturating_add(sep.len()) <= line.len() {
        if line.get(p..p.saturating_add(sep.len())) == Some(sep) { return Some(p); }
        p = p.saturating_add(1);
    }
    None
}

/// Splits `line` into fields. With a non-empty separator, splits on that string;
/// otherwise on whitespace. `no_merge` keeps empty fields from adjacent delimiters.
fn split_fields(line: &[u8], sep: Option<&[u8]>, no_merge: bool, budget: &Budget) -> Result<KVec<KBytes>, Fail> {
    let mut out = KVec::new_in(budget);
    match sep {
        Some(s) if !s.is_empty() => {
            let (mut start, mut p) = (0usize, 0usize);
            loop {
                match find_sep(line, s, p) {
                    Some(at) => {
                        let mut f = KBytes::new_in(budget);
                        f.try_extend_from_slice(line.get(start..at).unwrap_or(b""))?;
                        out.try_push(f)?;
                        p = at.saturating_add(s.len());
                        start = p;
                    }
                    None => {
                        let mut f = KBytes::new_in(budget);
                        f.try_extend_from_slice(line.get(start..).unwrap_or(b""))?;
                        out.try_push(f)?;
                        break;
                    }
                }
            }
        }
        _ if no_merge => {
            let (mut start, mut p) = (0usize, 0usize);
            while p < line.len() {
                if is_ws(line[p]) {
                    let mut f = KBytes::new_in(budget);
                    f.try_extend_from_slice(line.get(start..p).unwrap_or(b""))?;
                    out.try_push(f)?;
                    p = p.saturating_add(1);
                    start = p;
                } else {
                    p = p.saturating_add(1);
                }
            }
            let mut f = KBytes::new_in(budget);
            f.try_extend_from_slice(line.get(start..).unwrap_or(b""))?;
            out.try_push(f)?;
        }
        _ => {
            let (mut p, n) = (0usize, line.len());
            while p < n {
                while p < n && is_ws(line[p]) { p = p.saturating_add(1); }
                let start = p;
                while p < n && !is_ws(line[p]) { p = p.saturating_add(1); }
                if start < p {
                    let mut f = KBytes::new_in(budget);
                    f.try_extend_from_slice(line.get(start..p).unwrap_or(b""))?;
                    out.try_push(f)?;
                }
            }
        }
    }
    if !no_merge {
        // Drop empty fields produced by adjacent explicit separators.
        let mut idx = out.len();
        while idx > 0 {
            idx = idx.saturating_sub(1);
            if out.get(idx).is_some_and(|f| f.is_empty()) { out.remove(idx); }
        }
    }
    Ok(out)
}

impl ColumnFrame {
    fn emit_table(&mut self) -> Result<(), Fail> {
        let budget = self.out_buf.budget().clone();
        let sep = self.sep.as_ref().map(KBytes::as_slice);
        let out_sep: &[u8] = match &self.out_sep { Some(s) => s.as_slice(), None => b"  " };
        let mut rows: KVec<KVec<KBytes>> = KVec::new_in(&budget);
        for line in self.text_lines.as_slice() {
            let fields = split_fields(line.as_slice(), sep, self.no_merge, &budget)?;
            if !fields.is_empty() { rows.try_push(fields)?; }
        }
        let mut widths: KVec<u64> = KVec::new_in(&budget);
        for row in rows.as_slice() {
            for (i, f) in row.iter().enumerate() {
                let w = utf16_len(f.as_slice());
                match widths.get_mut(i) {
                    Some(slot) => *slot = (*slot).max(w),
                    None => {
                        while widths.len() < i { widths.try_push(0)?; }
                        widths.try_push(w)?;
                    }
                }
            }
        }
        for row in rows.as_slice() {
            let n = row.len();
            for (i, f) in row.iter().enumerate() {
                if i > 0 { self.out_buf.try_append(out_sep)?; }
                self.out_buf.try_append(f.as_slice())?;
                if i.saturating_add(1) < n {
                    let w = widths.get(i).copied().unwrap_or(0);
                    let have = utf16_len(f.as_slice());
                    for _ in have..w { self.out_buf.try_append(b" ")?; }
                }
            }
            self.out_buf.try_append(b"\n")?;
        }
        Ok(())
    }

    fn emit_fill(&mut self) -> Result<(), Fail> {
        let budget = self.out_buf.budget().clone();
        let sep = self.sep.as_ref().map(KBytes::as_slice);
        let out_sep: &[u8] = match &self.out_sep { Some(s) => s.as_slice(), None => b"  " };
        let mut tokens: KVec<KBytes> = KVec::new_in(&budget);
        for line in self.text_lines.as_slice() {
            // Fill tokens never keep empty fields, whatever -n says.
            let fields = split_fields(line.as_slice(), sep, false, &budget)?;
            for f in fields.as_slice() { tokens.try_push(f.try_clone()?)?; }
        }
        if tokens.is_empty() { return Ok(()); }
        let maxlen = tokens.as_slice().iter().fold(0u64, |m, t| m.max(utf16_len(t.as_slice())));
        let sep_len = utf16_len(out_sep);
        let denom = maxlen.saturating_add(sep_len).max(1);
        let cols = ((self.width.saturating_add(sep_len)) / denom).max(1);
        let n = tokens.len() as u64;
        let rows_u = n.div_ceil(cols).max(1);
        let cols_actual = n.div_ceil(rows_u).max(1);
        let (rows, cols_a) = (rows_u as usize, cols_actual as usize);
        for r in 0..rows {
            let mut last = None::<usize>;
            for c in 0..cols_a {
                let idx = c.saturating_mul(rows).saturating_add(r);
                if idx < tokens.len() { last = Some(c); }
            }
            let Some(last_c) = last else { continue };
            for c in 0..cols_a {
                let idx = c.saturating_mul(rows).saturating_add(r);
                let Some(tok) = tokens.get(idx) else { break };
                if c > 0 { self.out_buf.try_append(out_sep)?; }
                self.out_buf.try_append(tok.as_slice())?;
                if c < last_c {
                    let have = utf16_len(tok.as_slice());
                    for _ in have..maxlen { self.out_buf.try_append(b" ")?; }
                }
            }
            self.out_buf.try_append(b"\n")?;
        }
        Ok(())
    }
}

impl CmdFrame for ColumnFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            if let Some((idx, code)) = self.inputs.first_failed() {
                let op = self.inputs.operands().get(idx).map_or(b"".as_slice(), KBytes::as_slice);
                return support::input_error(ctx, "column", op, code);
            }
            self.phase = Phase::Collect;
        }
        if matches!(self.phase, Phase::Collect) {
            loop {
                match self.lines.poll_line(ctx, &self.inputs)? {
                    LineStep::Yield => return Ok(CmdPoll::Yield),
                    LineStep::Done => break,
                    LineStep::Line(out) => {
                        let LineOut { text, newline, .. } = out;
                        if self.cur_open {
                            self.cur.try_extend_from_slice(text.as_slice())?;
                            if newline {
                                let done = core::mem::replace(&mut self.cur, KBytes::new_in(ctx.live_budget()));
                                self.text_lines.try_push(done)?;
                                self.cur_open = false;
                            }
                        } else if newline {
                            self.text_lines.try_push(text)?;
                        } else {
                            self.cur = text;
                            self.cur_open = true;
                        }
                    }
                }
            }
            if self.cur_open {
                let done = core::mem::replace(&mut self.cur, KBytes::new_in(ctx.live_budget()));
                self.text_lines.try_push(done)?;
                self.cur_open = false;
            }
            self.phase = Phase::Emit;
        }
        if matches!(self.phase, Phase::Emit) {
            let total: u64 = self.text_lines.as_slice().iter().fold(0u64, |a, l| a.saturating_add(l.len() as u64));
            ctx.charge_work(total.div_ceil(crate::fiber::BYTE_CHUNK as u64).max(1))?;
            if self.table { self.emit_table()?; } else { self.emit_fill()?; }
            support::check_out_cap(ctx, "column", self.out_buf.len())?;
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.phase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(0))
    }
}
