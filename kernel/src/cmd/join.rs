use super::support::{
    self,
    lines::{LineOut, LineScan, LineStep},
    Dash, Inputs,
};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::mem::{Budget, TryClone};
use core::cmp::Ordering;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "join", kind: CommandKind::Standard,
    flags: &["-1", "-2", "-t", "-a", "-v", "-e", "-o", "-i"], start,
}];

const HELP: &str = "join - join lines of two files on a common field\n\nUsage: join [OPTION]... FILE1 FILE2\n\nDescription:\n  For each pair of input lines with identical join fields, write a line to standard output. The default join field is the first, delimited by blanks.\n\nOptions:\n  -1 FIELD     Join on this FIELD of file 1 (default: 1)\n  -2 FIELD     Join on this FIELD of file 2 (default: 1)\n  -t CHAR      Use CHAR as input and output field separator\n  -a FILENUM   Also print unpairable lines from file FILENUM (1 or 2)\n  -v FILENUM   Like -a but only output unpairable lines\n  -e STRING    Replace missing fields with STRING\n  -o FORMAT    Output format (comma-separated list of FILENUM.FIELD)\n  -i           Ignore case when comparing fields\n\nExamples:\n  join file1 file2               # Join on first field\n  join -1 2 -2 1 file1 file2     # Join file1 col 2 with file2 col 1\n  join -t ',' file1.csv file2.csv  # Join CSV files\n  join -a 1 file1 file2          # Left outer join\n";

fn digits_val(v: &[u8]) -> Option<u64> {
    if v.is_empty() || !v.iter().all(|b| b.is_ascii_digit()) { return None; }
    let mut n: u64 = 0;
    for &b in v { n = n.saturating_mul(10).saturating_add(u64::from(b - b'0')); }
    Some(n)
}

fn field_error(ctx: &mut CmdCtx<'_>, what: &[u8], val: &[u8]) -> Result<CmdPoll, Fail> {
    let mut text = KBytes::new_in(ctx.live_budget());
    text.try_extend_from_slice(what)?;
    text.try_extend_from_slice(val)?;
    text.try_push(b'\'')?;
    support::usage_error(ctx, "join", &text, 1)
}

fn parse_format(ctx: &mut CmdCtx<'_>, val: &[u8]) -> Result<Result<KVec<(u8, u64)>, CmdPoll>, Fail> {
    let mut fmt = KVec::new_in(ctx.live_budget());
    for entry in val.split(|&b| b == b',') {
        let parsed = entry.iter().position(|&b| b == b'.').and_then(|dot| {
            let file = digits_val(entry.get(..dot).unwrap_or(b""))?;
            let field = digits_val(entry.get(dot.saturating_add(1)..).unwrap_or(b""))?;
            if file == 1 || file == 2 { Some((file as u8, field)) } else { None }
        });
        match parsed {
            Some(e) => fmt.try_push(e)?,
            None => return field_error(ctx, b"invalid field spec: '", val).map(|p| Err(p)),
        }
    }
    if fmt.is_empty() {
        return field_error(ctx, b"invalid field spec: '", val).map(|p| Err(p));
    }
    Ok(Ok(fmt))
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut f1, mut f2, mut ignore, mut after_dd) = (1u64, 1u64, false, false);
    let (mut a_flag, mut v_flag) = ([false; 2], [false; 2]);
    let (mut sep, mut e_str, mut format): (Option<KBytes>, Option<KBytes>, Option<KVec<(u8, u64)>>) = (None, None, None);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(arg.try_clone()?)?;
        } else if w == b"--" {
            after_dd = true;
        } else if w == b"--ignore-case" || w == b"-i" {
            ignore = true;
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "join", w);
        } else if w.len() >= 2 && matches!(w.get(1), Some(b'1' | b'2' | b't' | b'a' | b'v' | b'e' | b'o')) {
            let kind = w[1];
            let val: &[u8] = if w.len() > 2 {
                w.get(2..).unwrap_or(b"")
            } else if let Some(next) = args.get(i.saturating_add(1)) {
                i = i.saturating_add(1);
                next.as_slice()
            } else {
                return support::unknown_option(ctx, "join", w.get(..2).unwrap_or(b"-"));
            };
            match kind {
                b'1' | b'2' => match digits_val(val) {
                    Some(n) if n >= 1 => if kind == b'1' { f1 = n; } else { f2 = n; },
                    _ => return field_error(ctx, b"invalid field number: '", val),
                },
                b'a' | b'v' => match digits_val(val) {
                    Some(1) | Some(2) => {
                        let n = digits_val(val).unwrap_or(1) as usize;
                        if kind == b'a' { a_flag[n - 1] = true; } else { v_flag[n - 1] = true; }
                    }
                    _ => return field_error(ctx, b"invalid file number: '", val),
                },
                b't' => sep = Some(crate::util::bytes_in(val, ctx.live_budget())?),
                b'e' => e_str = Some(crate::util::bytes_in(val, ctx.live_budget())?),
                _ => match parse_format(ctx, val)? {
                    Ok(f) => format = Some(f),
                    Err(poll) => return Ok(poll),
                },
            }
        } else {
            return support::unknown_option(ctx, "join", w);
        }
        i = i.saturating_add(1);
    }
    if operands.len() < 2 { return support::usage_error(ctx, "join", b"missing file operand", 1); }
    if operands.len() > 2 { return support::usage_error(ctx, "join", b"extra operand", 1); }
    let mut inputs = Inputs::new(ctx, "join", operands, Dash::Stdin)?;
    inputs.set_repeat_stdin();
    let b = ctx.live_budget().clone();
    let out_sep = match &sep {
        None => b" ".as_slice(),
        Some(s) => s.as_slice(),
    };
    let mut out_sep_b = KBytes::new_in(&b);
    out_sep_b.try_extend_from_slice(out_sep)?;
    let mut frame = JoinFrame {
        inputs, f1, f2, ignore, a_flag, v_flag, sep, e_str, format, out_sep: out_sep_b,
        lines: LineScan::new(ctx.live_budget()), phase: Phase::Acquire,
        left: KVec::new_in(&b), right: KVec::new_in(&b), mi: 0, mj: 0, out_buf: KChunks::new_in(&b), written: 0,
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

enum Phase { Acquire, Collect, Merge, Flush }

struct JoinFrame {
    inputs: Inputs, f1: u64, f2: u64, ignore: bool, a_flag: [bool; 2], v_flag: [bool; 2],
    sep: Option<KBytes>, e_str: Option<KBytes>, format: Option<KVec<(u8, u64)>>, out_sep: KBytes,
    lines: LineScan, phase: Phase,
    left: KVec<KBytes>, right: KVec<KBytes>, mi: usize, mj: usize, out_buf: KChunks, written: u64,
}

fn is_ws(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\r' | 0x0b | 0x0c) }

fn split_ws(line: &[u8], budget: &Budget) -> Result<KVec<KBytes>, Fail> {
    let mut out = KVec::new_in(budget);
    let mut pos = 0usize;
    while pos < line.len() {
        while pos < line.len() && is_ws(line[pos]) { pos = pos.saturating_add(1); }
        let start = pos;
        while pos < line.len() && !is_ws(line[pos]) { pos = pos.saturating_add(1); }
        if start < pos {
            let mut f = KBytes::new_in(budget);
            f.try_extend_from_slice(line.get(start..pos).unwrap_or(b""))?;
            out.try_push(f)?;
        }
    }
    Ok(out)
}

fn split_sep(line: &[u8], sep: &[u8], budget: &Budget) -> Result<KVec<KBytes>, Fail> {
    let mut out = KVec::new_in(budget);
    let (mut start, mut pos) = (0usize, 0usize);
    while pos + sep.len() <= line.len() {
        if line.get(pos..pos.saturating_add(sep.len())) == Some(sep) {
            let mut f = KBytes::new_in(budget);
            f.try_extend_from_slice(line.get(start..pos).unwrap_or(b""))?;
            out.try_push(f)?;
            pos = pos.saturating_add(sep.len());
            start = pos;
        } else {
            pos = pos.saturating_add(1);
        }
    }
    let mut f = KBytes::new_in(budget);
    f.try_extend_from_slice(line.get(start..).unwrap_or(b""))?;
    out.try_push(f)?;
    Ok(out)
}

fn fields_of(line: &[u8], sep: Option<&[u8]>, budget: &Budget) -> Result<KVec<KBytes>, Fail> {
    match sep {
        Some(s) if !s.is_empty() => split_sep(line, s, budget),
        _ => split_ws(line, budget),
    }
}

fn lowered(v: &[u8], budget: &Budget) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(budget);
    for &b in v { out.try_push(b.to_ascii_lowercase())?; }
    Ok(out)
}

fn cmp_key(a: &[u8], b: &[u8], ignore: bool) -> Ordering {
    if !ignore { return a.cmp(b); }
    let mut i = 0usize;
    loop {
        match (a.get(i), b.get(i)) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(&x), Some(&y)) => {
                let (x, y) = (x.to_ascii_lowercase(), y.to_ascii_lowercase());
                if x != y { return x.cmp(&y); }
                i = i.saturating_add(1);
            }
        }
    }
}

impl JoinFrame {
    fn key_of(&self, fields: &[KBytes], fnum: u64) -> Result<KBytes, Fail> {
        let budget = self.out_buf.budget().clone();
        match usize::try_from(fnum.saturating_sub(1)).ok().and_then(|i| fields.get(i)) {
            Some(f) => crate::util::bytes_in(f.as_slice(), &budget).map_err(Fail::from),
            None => Ok(KBytes::new_in(&budget)),
        }
    }

    fn missing(&self) -> &[u8] { self.e_str.as_ref().map_or(b"".as_slice(), KBytes::as_slice) }

    fn emit_parts(&mut self, parts: &[KBytes]) -> Result<(), Fail> {
        for (n, part) in parts.iter().enumerate() {
            if n > 0 { self.out_buf.try_append(self.out_sep.as_slice())?; }
            self.out_buf.try_append(part.as_slice())?;
        }
        self.out_buf.try_append(b"\n")?;
        Ok(())
    }

    fn push_part(parts: &mut KVec<KBytes>, v: &[u8], budget: &Budget) -> Result<(), Fail> {
        parts.try_push(crate::util::bytes_in(v, budget)?)?;
        Ok(())
    }

    fn emit_paired(&mut self, li: usize, rj: usize) -> Result<(), Fail> {
        let budget = self.out_buf.budget().clone();
        let l1 = self.left.get(li).map_or(b"".as_slice(), KBytes::as_slice);
        let l2 = self.right.get(rj).map_or(b"".as_slice(), KBytes::as_slice);
        let f1v = fields_of(l1, self.sep.as_ref().map(KBytes::as_slice), &budget)?;
        let f2v = fields_of(l2, self.sep.as_ref().map(KBytes::as_slice), &budget)?;
        let k1 = self.key_of(&f1v, self.f1)?;
        let key_out = if self.ignore { lowered(k1.as_slice(), &budget)? } else { k1 };
        let mut parts = KVec::new_in(&budget);
        match &self.format {
            Some(fmt) => {
                for &(file, num) in fmt.iter() {
                    if num == 0 {
                        Self::push_part(&mut parts, key_out.as_slice(), &budget)?;
                    } else {
                        let fields = if file == 1 { &f1v } else { &f2v };
                        let v = usize::try_from(num.saturating_sub(1)).ok().and_then(|i| fields.get(i)).map_or(self.missing(), KBytes::as_slice);
                        Self::push_part(&mut parts, v, &budget)?;
                    }
                }
            }
            None => {
                Self::push_part(&mut parts, key_out.as_slice(), &budget)?;
                for (n, f) in f1v.iter().enumerate() {
                    if (n as u64).saturating_add(1) != self.f1 { Self::push_part(&mut parts, f.as_slice(), &budget)?; }
                }
                for (n, f) in f2v.iter().enumerate() {
                    if (n as u64).saturating_add(1) != self.f2 { Self::push_part(&mut parts, f.as_slice(), &budget)?; }
                }
            }
        }
        self.emit_parts(parts.as_slice())
    }

    fn emit_unpaired(&mut self, side: usize, idx: usize) -> Result<(), Fail> {
        let budget = self.out_buf.budget().clone();
        let line = if side == 0 { self.left.get(idx) } else { self.right.get(idx) }.map_or(b"".as_slice(), KBytes::as_slice);
        let fields = fields_of(line, self.sep.as_ref().map(KBytes::as_slice), &budget)?;
        let fnum = if side == 0 { self.f1 } else { self.f2 };
        let own_key = self.key_of(&fields, fnum)?;
        let key_out = if self.ignore { lowered(own_key.as_slice(), &budget)? } else { own_key };
        let mut parts = KVec::new_in(&budget);
        match &self.format {
            Some(fmt) => {
                for &(file, num) in fmt.iter() {
                    let here = (file as usize) == side.saturating_add(1);
                    if num == 0 && here {
                        Self::push_part(&mut parts, key_out.as_slice(), &budget)?;
                    } else if here {
                        let v = usize::try_from(num.saturating_sub(1)).ok().and_then(|i| fields.get(i)).map_or(self.missing(), KBytes::as_slice);
                        Self::push_part(&mut parts, v, &budget)?;
                    } else {
                        Self::push_part(&mut parts, self.missing(), &budget)?;
                    }
                }
            }
            None => {
                Self::push_part(&mut parts, key_out.as_slice(), &budget)?;
                for (n, f) in fields.iter().enumerate() {
                    if (n as u64).saturating_add(1) != fnum { Self::push_part(&mut parts, f.as_slice(), &budget)?; }
                }
            }
        }
        self.emit_parts(parts.as_slice())
    }

    fn key_at(&self, side: usize, idx: usize) -> Result<KBytes, Fail> {
        let budget = self.out_buf.budget().clone();
        let line = if side == 0 { self.left.get(idx) } else { self.right.get(idx) }.map_or(b"".as_slice(), KBytes::as_slice);
        let fields = fields_of(line, self.sep.as_ref().map(KBytes::as_slice), &budget)?;
        let fnum = if side == 0 { self.f1 } else { self.f2 };
        self.key_of(&fields, fnum)
    }
}

impl CmdFrame for JoinFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if matches!(self.phase, Phase::Acquire) {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            if let Some((idx, code)) = self.inputs.first_failed() {
                let op = self.inputs.operands().get(idx).map_or(b"".as_slice(), KBytes::as_slice);
                return support::input_error(ctx, "join", op, code);
            }
            self.phase = Phase::Collect;
        }
        if matches!(self.phase, Phase::Collect) {
            loop {
                match self.lines.poll_line(ctx, &self.inputs)? {
                    LineStep::Yield => return Ok(CmdPoll::Yield),
                    LineStep::Done => break,
                    LineStep::Line(out) => {
                        let LineOut { operand, text, .. } = out;
                        match operand {
                            Some(0) => self.left.try_push(text)?,
                            _ => self.right.try_push(text)?,
                        }
                    }
                }
            }
            self.phase = Phase::Merge;
        }
        if matches!(self.phase, Phase::Merge) {
            let print_paired = !self.v_flag[0] && !self.v_flag[1];
            while self.mi < self.left.len() || self.mj < self.right.len() {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let (i, j) = (self.mi, self.mj);
                let has_l = i < self.left.len();
                let has_r = j < self.right.len();
                if has_l && has_r {
                    let k1 = self.key_at(0, i)?;
                    let k2 = self.key_at(1, j)?;
                    match cmp_key(k1.as_slice(), k2.as_slice(), self.ignore) {
                        Ordering::Less => {
                            if self.a_flag[0] || self.v_flag[0] { self.emit_unpaired(0, i)?; }
                            self.mi = i.saturating_add(1);
                        }
                        Ordering::Greater => {
                            if self.a_flag[1] || self.v_flag[1] { self.emit_unpaired(1, j)?; }
                            self.mj = j.saturating_add(1);
                        }
                        Ordering::Equal => {
                            let mut i2 = i;
                            while i2 < self.left.len() && cmp_key(self.key_at(0, i2)?.as_slice(), k1.as_slice(), self.ignore) == Ordering::Equal { i2 = i2.saturating_add(1); }
                            let mut j2 = j;
                            while j2 < self.right.len() && cmp_key(self.key_at(1, j2)?.as_slice(), k2.as_slice(), self.ignore) == Ordering::Equal { j2 = j2.saturating_add(1); }
                            if print_paired {
                                for x in i..i2 {
                                    for y in j..j2 {
                                        ctx.charge_work(1)?;
                                        self.emit_paired(x, y)?;
                                    }
                                }
                            }
                            self.mi = i2;
                            self.mj = j2;
                        }
                    }
                } else if has_l {
                    if self.a_flag[0] || self.v_flag[0] { self.emit_unpaired(0, i)?; }
                    self.mi = i.saturating_add(1);
                } else {
                    if self.a_flag[1] || self.v_flag[1] { self.emit_unpaired(1, j)?; }
                    self.mj = j.saturating_add(1);
                }
            }
            support::check_out_cap(ctx, "join", self.out_buf.len())?;
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.phase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(0))
    }
}
