use super::support::{self, lines::{ix_at, ix_count, line_bytes, line_frame, LineFrame, K_UNIQ}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fs::Code;
use crate::mem::TryClone;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "uniq", kind: CommandKind::Standard, flags: &["-c", "-d", "-u", "-i"], start }];

const HELP: &str = "uniq - report or omit repeated lines\n\nUsage: uniq [OPTION]... [INPUT [OUTPUT]]\n\nOptions:\n  -c, --count        prefix lines by the number of occurrences\n  -d, --repeated     only print duplicate lines\n  -i, --ignore-case  ignore case when comparing\n  -u, --unique       only print unique lines\n      --help         display this help and exit\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut count, mut repeated, mut unique, mut fold) = (false, false, false, false);
    let mut operands = KVec::new_in(ctx.live_budget());
    let mut after_dd = false;
    for arg in args.iter() {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") { operands.try_push(arg.try_clone()?)?; continue; }
        if w == b"--" { after_dd = true; continue; }
        if w.starts_with(b"--") {
            match w {
                b"--count" => count = true, b"--repeated" => repeated = true,
                b"--unique" => unique = true, b"--ignore-case" => fold = true,
                _ => return support::unknown_option(ctx, "uniq", w),
            }
            continue;
        }
        for (p, &b) in w.iter().enumerate().skip(1) {
            match b {
                b'c' => count = true, b'd' => repeated = true,
                b'u' => unique = true, b'i' => fold = true,
                _ => return support::invalid_bundle_opt(ctx, "uniq", w.get(p..).unwrap_or(b"")),
            }
        }
    }
    if operands.len() > 2 {
        let third = operands.get(2).map_or(b"".as_slice(), KBytes::as_slice);
        let mut msg = KBytes::with_capacity_in(third.len().saturating_add(18), ctx.live_budget())?;
        msg.try_extend_from_slice(b"extra operand '")?;
        msg.try_extend_from_slice(third)?;
        msg.try_push(b'\'')?;
        return support::usage_error(ctx, "uniq", &msg, 1);
    }
    let mut output = None;
    if operands.len() == 2 {
        if let Some(o) = operands.pop() {
            if o.as_slice() != b"-" { output = Some(o); }
        }
    }
    let inputs = Inputs::new(ctx, "uniq", operands, Dash::Stdin)?;
    let mut frame = line_frame(K_UNIQ, inputs, ctx.live_budget());
    frame.count = count;
    frame.repeated = repeated;
    frame.unique = unique;
    frame.fold = fold;
    frame.output = output;
    let poll = <LineFrame as super::CmdFrame>::resume(&mut frame, ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn emit_run(out: &mut KChunks, first: &[u8], len: u64, count: bool, repeated: bool, unique: bool) -> Result<(), Fail> {
    if len == 0 { return Ok(()); }
    let selected = if repeated { len >= 2 } else if unique { len == 1 } else { true };
    if selected {
        if count {
            let mut num = [0u8; 20];
            let digits = support::fmt_u64(len, &mut num);
            for _ in digits.len()..4 { out.try_append(b" ")?; }
            out.try_append(digits)?;
            out.try_append(b" ")?;
        }
        out.try_append(first)?;
        out.try_append(b"\n")?;
    }
    Ok(())
}

fn is_cased(c: char) -> bool { c.is_lowercase() || c.is_uppercase() }

fn is_case_ignorable(c: char) -> bool {
    // Combining marks, modifier letters/symbols, format chars and mid-word
    // punctuation of Unicode's Final_Sigma condition (probed blocks).
    matches!(c, '\'' | '\u{2019}' | '\u{00B7}' | '\u{0387}' | '\u{2027}' | ':' | '.'
        | '^' | '`' | '\u{00A8}' | '\u{00AF}' | '\u{00B4}' | '\u{00B8}'
        | '\u{02B0}'..='\u{02FF}' | '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}'
        | '\u{200C}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{FEFF}' | '\u{FE20}'..='\u{FE2F}'
        | '\u{0483}'..='\u{0489}' | '\u{0591}'..='\u{05BD}' | '\u{05BF}'
        | '\u{05C1}'..='\u{05C2}' | '\u{05C4}'..='\u{05C7}'
        | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}'
        | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E4}' | '\u{06E7}'..='\u{06E8}'
        | '\u{06EA}'..='\u{06ED}' | '\u{0900}'..='\u{0903}' | '\u{093A}' | '\u{093C}'
        | '\u{0941}'..='\u{0948}' | '\u{094D}' | '\u{0951}'..='\u{0957}'
        | '\u{0962}'..='\u{0963}' | '\u{0E31}' | '\u{0E34}'..='\u{0E3A}'
        | '\u{0E47}'..='\u{0E4E}')
}

/// Lowercase stream with Unicode's Final_Sigma context: `Σ` becomes `ς` after
/// a cased letter (ignoring case-ignorable chars) when no cased letter follows
/// (again ignoring case-ignorable chars), and `σ` otherwise.
struct Lowered<'a> { rest: &'a str, preceded_cased: bool, pending: [char; 3], pending_at: usize, pending_end: usize }

impl Iterator for Lowered<'_> {
    type Item = char;
    fn next(&mut self) -> Option<char> {
        if self.pending_at < self.pending_end {
            let c = self.pending[self.pending_at];
            self.pending_at += 1;
            return Some(c);
        }
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        if c == '\u{03A3}' {
            let mut followed_cased = false;
            for d in self.rest.chars() {
                if is_case_ignorable(d) { continue; }
                followed_cased = is_cased(d);
                break;
            }
            self.pending[0] = if self.preceded_cased && !followed_cased { '\u{03C2}' } else { '\u{03C3}' };
            self.pending_end = 1;
        } else {
            self.pending_end = 0;
            for lc in c.to_lowercase() {
                if self.pending_end < self.pending.len() { self.pending[self.pending_end] = lc; self.pending_end += 1; }
            }
            if self.pending_end == 0 { self.pending[0] = c; self.pending_end = 1; }
        }
        self.pending_at = 0;
        if !is_case_ignorable(c) { self.preceded_cased = is_cased(c); }
        self.next()
    }
}

fn lowered_eq(a: &str, b: &str) -> bool {
    let (mut la, mut lb) = (Lowered { rest: a, preceded_cased: false, pending: ['\0'; 3], pending_at: 0, pending_end: 0 }, Lowered { rest: b, preceded_cased: false, pending: ['\0'; 3], pending_at: 0, pending_end: 0 });
    loop {
        match (la.next(), lb.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if x == y => {}
            _ => return false,
        }
    }
}

fn same_line(fold: bool, a: &[u8], b: &[u8]) -> bool {
    if a == b { return true; }
    if !fold { return false; }
    match (core::str::from_utf8(a), core::str::from_utf8(b)) {
        (Ok(sa), Ok(sb)) => lowered_eq(sa, sb),
        _ => a.len() == b.len() && a.iter().zip(b.iter()).all(|(&x, &y)| x.eq_ignore_ascii_case(&y)),
    }
}

#[inline(never)]
pub(crate) fn resume(f: &mut LineFrame, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if f.phase == 0 {
            if let Some(poll) = f.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            f.phase = 1;
        }
        if f.phase == 1 {
            if f.ensure_lines(ctx, 0)? {
                while f.li < ix_count(&f.lines) {
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                    let Some(ix) = ix_at(&f.lines, f.li) else { break; };
                    let Some(inp) = f.inputs.inputs().first() else { break; };
                    line_bytes(&inp.data, &ix, &mut f.line)?;
                    ctx.charge_work(1u64.saturating_add((ix.end.saturating_sub(ix.start)).div_ceil(256)))?;
                    if f.run_len > 0 && same_line(f.fold, &f.run_first, &f.line) {
                        f.run_len = f.run_len.saturating_add(1);
                    } else {
                        emit_run(&mut f.out_buf, &f.run_first, f.run_len, f.count, f.repeated, f.unique)?;
                        f.run_first.clear();
                        f.run_first.try_extend_from_slice(&f.line)?;
                        f.run_len = 1;
                    }
                    f.li = f.li.saturating_add(1);
                }
                if f.li >= ix_count(&f.lines) { emit_run(&mut f.out_buf, &f.run_first, f.run_len, f.count, f.repeated, f.unique)?; }
            }
            if f.output.is_none() { support::check_out_cap(ctx, "uniq", f.out_buf.len())?; }
            f.phase = if f.output.is_some() && !f.inputs.any_failed() { 2 } else { 4 };
        }
        if f.phase == 2 {
            if f.write.is_none() {
                let mut data = KBytes::new_in(ctx.live_budget());
                for chunk in f.out_buf.chunks() { data.try_extend_from_slice(chunk)?; }
                let path = match f.output.as_ref() { Some(o) => o.try_clone()?, None => bytes_in(b"", ctx.live_budget())? };
                f.write = Some(VfsAccess::write_all(ctx, &path, &data, false, true, None, None)?);
            }
            if let Some(write) = f.write.as_mut() {
                match write.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(res) => match res {
                        Ok(_) => {}
                        Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                        Err(code) => {
                            f.write_failed = true;
                            let out = f.output.as_ref().map_or(b"".as_slice(), KBytes::as_slice);
                            support::write_stderr_parts(ctx, &[b"uniq: cannot write '", out, b"': ", support::fs_err::reason(code).as_bytes(), b"\n"])?;
                        }
                    },
                }
            }
            f.phase = 5;
        }
        if f.phase == 4 {
            if matches!(support::flush_chunks(ctx, &f.out_buf, &mut f.written)?, CmdPoll::Yield) { return Ok(CmdPoll::Yield); }
            f.phase = 5;
        }
        if f.phase == 5 {
            f.inputs.write_failures(ctx)?;
            let failed = f.inputs.any_failed() || f.write_failed;
            return Ok(CmdPoll::Done(i32::from(failed)));
        }
        Ok(CmdPoll::Yield)
}

#[cfg(test)]
mod tests {
    use super::same_line;

    #[test]
    fn fold_shapes() -> Result<(), &'static str> {
        let cases: [(bool, &[u8], &[u8], bool); 16] = [
            (true, "É".as_bytes(), "é".as_bytes(), true),
            (false, "É".as_bytes(), "é".as_bytes(), false),
            (true, "İ".as_bytes(), "i\u{307}".as_bytes(), true),
            (true, b"AbC", b"aBc", true),
            (true, b"ab", b"aB\n", false),
            (true, &[0xff, b'A'], &[0xff, b'a'], true),
            (true, &[0xff, b'A'], &[0xff, b'b'], false),
            (true, "ΑΣ".as_bytes(), "ας".as_bytes(), true),
            (true, "ΑΣ".as_bytes(), "ασ".as_bytes(), false),
            (true, "ΑΣΑ".as_bytes(), "ασα".as_bytes(), true),
            (true, "Σ".as_bytes(), "σ".as_bytes(), true),
            (true, "ΑΣ'Α".as_bytes(), "ασ'α".as_bytes(), true),
            (true, "Α'Σ".as_bytes(), "α'ς".as_bytes(), true),
            (true, "Α\u{5B0}Σ".as_bytes(), "α\u{5B0}ς".as_bytes(), true),
            (true, "ΑΣ\u{64B}Α".as_bytes(), "ασ\u{64B}α".as_bytes(), true),
            (true, "Α\u{93C}Σ".as_bytes(), "α\u{93C}σ".as_bytes(), false),
        ];
        for (fold, a, b, want) in cases {
            let got = same_line(fold, a, b);
            if got != want { return Err("fold mismatch"); }
            if same_line(fold, b, a) != want { return Err("fold asymmetry"); }
        }
        Ok(())
    }
}
