use super::support::{
    self,
    fields::split_fields,
    lines::{LineOut, LineScan, LineStep},
    Dash, Inputs,
};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome};
use crate::mem::{Budget, TryClone};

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

fn parse_entry(entry: &[u8]) -> Option<(u8, u64)> {
    entry.iter().position(|&b| b == b'.').and_then(|dot| {
        let file = digits_val(entry.get(..dot).unwrap_or(b""))?;
        let field = digits_val(entry.get(dot.saturating_add(1)..).unwrap_or(b""))?;
        if file == 1 || file == 2 { Some((file as u8, field)) } else { None }
    })
}

fn parse_format(ctx: &mut CmdCtx<'_>, val: &[u8]) -> Result<Result<KVec<KBytes>, CmdPoll>, Fail> {
    let mut fmt = KVec::new_in(ctx.live_budget());
    for entry in val.split(|&b| b == b',') {
        if parse_entry(entry).is_none() {
            return field_error(ctx, b"invalid field spec: '", val).map(|p| Err(p));
        }
        fmt.try_push(crate::util::bytes_in(entry, ctx.live_budget())?)?;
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
    let (mut sep, mut e_str): (Option<KBytes>, Option<KBytes>) = (None, None);
    let mut format: KVec<KBytes> = KVec::new_in(ctx.live_budget());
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
                    Ok(f) => format = f,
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
        left_all: KVec::new_in(&b), left_start: KVec::new_in(&b), left_count: KVec::new_in(&b), left_keys: KVec::new_in(&b),
        right_all: KVec::new_in(&b), right_start: KVec::new_in(&b), right_count: KVec::new_in(&b), right_keys: KVec::new_in(&b),
        matched: KVec::new_in(&b), mi: 0, mj: 0, out_buf: KChunks::new_in(&b), written: 0,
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
    sep: Option<KBytes>, e_str: Option<KBytes>, format: KVec<KBytes>, out_sep: KBytes,
    lines: LineScan, phase: Phase,
    left_all: KVec<KBytes>, left_start: KVec<usize>, left_count: KVec<usize>, left_keys: KVec<KBytes>,
    right_all: KVec<KBytes>, right_start: KVec<usize>, right_count: KVec<usize>, right_keys: KVec<KBytes>,
    matched: KVec<bool>, mi: usize, mj: usize, out_buf: KChunks, written: u64,
}

fn lowered(v: &[u8], budget: &Budget) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(budget);
    for &b in v { out.try_push(b.to_ascii_lowercase())?; }
    Ok(out)
}

fn key_of(fields: &[KBytes], fnum: u64, ignore: bool, budget: &Budget) -> Result<KBytes, Fail> {
    let raw = match usize::try_from(fnum.saturating_sub(1)).ok().and_then(|i| fields.get(i)) {
        Some(f) => f.as_slice(),
        None => b"",
    };
    if ignore { lowered(raw, budget) } else { crate::util::bytes_in(raw, budget).map_err(Fail::from) }
}

fn put_part(out: &mut KChunks, sep: &[u8], first: &mut bool, v: &[u8]) -> Result<(), Fail> {
    if !*first { out.try_append(sep)?; }
    *first = false;
    out.try_append(v)?;
    Ok(())
}

fn row_fields<'a>(all: &'a [KBytes], starts: &[usize], counts: &[usize], idx: usize, empty: &'a [KBytes]) -> &'a [KBytes] {
    match (starts.get(idx), counts.get(idx)) {
        (Some(&s), Some(&c)) => all.get(s..s.saturating_add(c)).unwrap_or(empty),
        _ => empty,
    }
}

impl JoinFrame {

    fn emit_paired(&mut self, li: usize, rj: usize) -> Result<(), Fail> {
        let empty: &[KBytes] = &[];
        let (f1v, f2v, k1) = (
            row_fields(self.left_all.as_slice(), self.left_start.as_slice(), self.left_count.as_slice(), li, empty),
            row_fields(self.right_all.as_slice(), self.right_start.as_slice(), self.right_count.as_slice(), rj, empty),
            self.left_keys.get(li).map_or(b"".as_slice(), KBytes::as_slice),
        );
        let missing = self.e_str.as_ref().map_or(b"".as_slice(), KBytes::as_slice);
        let mut first = true;
        if !self.format.is_empty() {
            for entry in self.format.as_slice() {
                let Some((file, num)) = parse_entry(entry.as_slice()) else { continue; };
                if num == 0 {
                    put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, k1)?;
                } else {
                    let fields = if file == 1 { f1v } else { f2v };
                    let v = usize::try_from(num.saturating_sub(1)).ok().and_then(|i| fields.get(i)).map_or(missing, KBytes::as_slice);
                    put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, v)?;
                }
            }
        } else {
                put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, k1)?;
                for (n, f) in f1v.iter().enumerate() {
                    if (n as u64).saturating_add(1) != self.f1 { put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, f.as_slice())?; }
                }
                for (n, f) in f2v.iter().enumerate() {
                    if (n as u64).saturating_add(1) != self.f2 { put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, f.as_slice())?; }
                }
        }
        self.out_buf.try_append(b"\n")?;
        Ok(())
    }

    fn emit_unpaired(&mut self, side: usize, idx: usize) -> Result<(), Fail> {
        let empty: &[KBytes] = &[];
        let (fields, key_out) = if side == 0 {
            (row_fields(self.left_all.as_slice(), self.left_start.as_slice(), self.left_count.as_slice(), idx, empty), self.left_keys.get(idx).map_or(b"".as_slice(), KBytes::as_slice))
        } else {
            (row_fields(self.right_all.as_slice(), self.right_start.as_slice(), self.right_count.as_slice(), idx, empty), self.right_keys.get(idx).map_or(b"".as_slice(), KBytes::as_slice))
        };
        let fnum = if side == 0 { self.f1 } else { self.f2 };
        let missing = self.e_str.as_ref().map_or(b"".as_slice(), KBytes::as_slice);
        let mut first = true;
        if !self.format.is_empty() {
            for entry in self.format.as_slice() {
                let Some((file, num)) = parse_entry(entry.as_slice()) else { continue; };
                let here = (file as usize) == side.saturating_add(1);
                if num == 0 && here {
                    put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, key_out)?;
                } else if here {
                    let v = usize::try_from(num.saturating_sub(1)).ok().and_then(|i| fields.get(i)).map_or(missing, KBytes::as_slice);
                    put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, v)?;
                } else {
                    put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, missing)?;
                }
            }
        } else {
            put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, key_out)?;
            for (n, f) in fields.iter().enumerate() {
                if (n as u64).saturating_add(1) != fnum { put_part(&mut self.out_buf, self.out_sep.as_slice(), &mut first, f.as_slice())?; }
            }
        }
        self.out_buf.try_append(b"\n")?;
        Ok(())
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
                        if text.is_empty() { continue; }
                        let side = matches!(operand, Some(0));
                        let budget = self.out_buf.budget().clone();
                        let keep_empty = matches!(self.sep.as_ref(), Some(s) if !s.is_empty());
                        let fields = split_fields(text.as_slice(), self.sep.as_ref().map(KBytes::as_slice), keep_empty, &budget)?;
                        let key = key_of(fields.as_slice(), if side { self.f1 } else { self.f2 }, self.ignore, &budget)?;
                        let (all, starts, counts) = if side {
                            (&mut self.left_all, &mut self.left_start, &mut self.left_count)
                        } else {
                            (&mut self.right_all, &mut self.right_start, &mut self.right_count)
                        };
                        let start = all.len();
                        for f in fields.as_slice() { all.try_push(f.try_clone()?)?; }
                        starts.try_push(start)?;
                        counts.try_push(fields.len())?;
                        if side { self.left_keys.try_push(key)?; } else { self.right_keys.try_push(key)?; }
                    }
                }
            }
            self.phase = Phase::Merge;
        }
        if matches!(self.phase, Phase::Merge) {
            let print_paired = !self.v_flag[0] && !self.v_flag[1];
            while self.matched.len() < self.right_keys.len() { self.matched.try_push(false)?; }
            while self.mi < self.left_keys.len() {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                ctx.charge_work(1)?;
                let i = self.mi;
                let mut any = false;
                for j in 0..self.right_keys.len() {
                    let eq = {
                        let k1 = self.left_keys.get(i).map_or(b"".as_slice(), KBytes::as_slice);
                        let k2 = self.right_keys.get(j).map_or(b"".as_slice(), KBytes::as_slice);
                        k1 == k2
                    };
                    if eq {
                        any = true;
                        if let Some(m) = self.matched.get_mut(j) { *m = true; }
                        if print_paired {
                            ctx.charge_work(1)?;
                            self.emit_paired(i, j)?;
                        }
                    }
                }
                if !any && (self.a_flag[0] || self.v_flag[0]) { self.emit_unpaired(0, i)?; }
                self.mi = i.saturating_add(1);
            }
            while self.mj < self.right_keys.len() {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let j = self.mj;
                let is_matched = self.matched.get(j).copied().unwrap_or(false);
                if !is_matched && (self.a_flag[1] || self.v_flag[1]) { self.emit_unpaired(1, j)?; }
                self.mj = j.saturating_add(1);
            }
            support::check_out_cap(ctx, "join", self.out_buf.len())?;
            if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
            self.phase = Phase::Flush;
        }
        if matches!(support::flush_chunks(ctx, &self.out_buf, &mut self.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
        Ok(CmdPoll::Done(0))
    }
}
