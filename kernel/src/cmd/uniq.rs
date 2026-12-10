use super::support::{self, lines::{ix_at, ix_count, line_bytes, line_frame, LineFrame, K_UNIQ}, Dash, Inputs};
use super::{dyn_frame, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fiber::BYTE_CHUNK;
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
    let mut in_ops = KVec::new_in(ctx.live_budget());
    if let Some(first) = operands.first() { in_ops.try_push(first.try_clone()?)?; }
    let output = operands.get(1).and_then(|o| if o.as_slice() == b"-" { None } else { Some(o.try_clone().ok()) }).unwrap_or(None);
    let inputs = Inputs::new(ctx, "uniq", in_ops, Dash::Stdin)?;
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
    // punctuation of Unicode's Final_Sigma condition (common blocks only).
    matches!(c, '\'' | '\u{2019}' | '\u{00B7}' | '\u{0387}' | '\u{2027}' | ':' | '.'
        | '^' | '`' | '\u{00A8}' | '\u{00AF}' | '\u{00B4}' | '\u{00B8}'
        | '\u{02B0}'..='\u{02FF}' | '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}'
        | '\u{200C}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{FEFF}' | '\u{FE20}'..='\u{FE2F}')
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
    let _ = (f, ctx, outcome);
    Ok(CmdPoll::Done(1))
}