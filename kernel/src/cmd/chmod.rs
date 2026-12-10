use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};
use crate::mem::{Budget, MemError};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "chmod", kind: CommandKind::Standard, flags: &["-R", "-v"], start }];

const HELP: &str = "chmod - change file mode bits\n\nUsage: chmod [OPTIONS] MODE FILE...\n\nOptions:\n  -R      change files recursively\n  -v      output a diagnostic for every file processed\n      --help display this help and exit\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Load, StatOp, RealPath, Walk, Act, StatOne, ChmodOne }

#[derive(Clone, Copy)]
struct Clause { who: u8, op: u8, perm: u8 }

enum Parsed { Oct(u32), Sym(KVec<Clause>) }

struct Target { path: KBytes, disp: KBytes, mode: Option<u32>, dir: bool }

fn parse_clause(seg: &[u8]) -> Option<Clause> {
    let (mut p, mut who) = (0usize, 0u8);
    while let Some(&b) = seg.get(p) {
        match b {
            b'u' => who |= 1,
            b'g' => who |= 2,
            b'o' => who |= 4,
            b'a' => who |= 7,
            _ => break,
        }
        p = p.saturating_add(1);
    }
    let op = *seg.get(p)?;
    if op != b'+' && op != b'-' && op != b'=' { return None; }
    p = p.saturating_add(1);
    if who == 0 { who = 7; }
    let mut perm = 0u8;
    while let Some(&b) = seg.get(p) {
        match b {
            b'r' => perm |= 1,
            b'w' => perm |= 2,
            b'x' => perm |= 4,
            b'X' => perm |= 8,
            b's' => perm |= 16,
            b't' => perm |= 32,
            _ => return None,
        }
        p = p.saturating_add(1);
    }
    Some(Clause { who, op, perm })
}

fn parse_mode(w: &[u8], budget: &Budget) -> Result<Option<Parsed>, MemError> {
    if !w.is_empty() && w.iter().all(|b| b.is_ascii_digit()) {
        if w.iter().any(|&b| (b'8'..=b'9').contains(&b)) { return Ok(None); }
        let mut v: u64 = 0;
        for &b in w {
            v = v * 8 + u64::from(b - b'0');
            if v > u64::from(u32::MAX) { return Ok(None); }
        }
        return Ok(Some(Parsed::Oct(v as u32)));
    }
    let mut clauses = KVec::<Clause>::new_in(budget);
    let mut i = 0usize;
    loop {
        let start = i;
        while matches!(w.get(i), Some(&b) if b != b',') { i = i.saturating_add(1); }
        let seg = match w.get(start..i) { Some(s) => s, None => return Ok(None) };
        if seg.is_empty() { return Ok(None); }
        match parse_clause(seg) {
            Some(c) => clauses.try_push(c)?,
            None => return Ok(None),
        }
        if i >= w.len() { break; }
        i = i.saturating_add(1);
    }
    Ok(Some(Parsed::Sym(clauses)))
}

fn apply_sym(clauses: &[Clause], cur: u32, is_dir: bool) -> u32 {
    let mut mode = cur;
    for c in clauses {
        let x_ok = is_dir || mode & 0o111 != 0;
        let mut bits = 0u32;
        if c.perm & 1 != 0 { bits |= 4; }
        if c.perm & 2 != 0 { bits |= 2; }
        if c.perm & 4 != 0 || (c.perm & 8 != 0 && x_ok) { bits |= 1; }
        for (class, shift) in [(1u8, 6u32), (2, 3), (4, 0)] {
            if c.who & class == 0 { continue; }
            match c.op {
                b'+' => mode |= bits << shift,
                b'-' => mode &= !(bits << shift),
                _ => mode = (mode & !(7 << shift)) | (bits << shift),
            }
        }
        let mut sb = 0u32;
        if c.perm & 16 != 0 {
            if c.who & 1 != 0 { sb |= 0o4000; }
            if c.who & 2 != 0 { sb |= 0o2000; }
        }
        if c.perm & 32 != 0 { sb |= 0o1000; }
        match c.op {
            b'-' => mode &= !sb,
            _ => mode |= sb,
        }
    }
    mode
}

fn mode_error(ctx: &mut CmdCtx<'_>, pre: &[u8], word: &[u8]) -> Result<CmdPoll, Fail> {
    let mut m = KBytes::new_in(ctx.live_budget());
    m.try_extend_from_slice(pre)?;
    m.try_extend_from_slice(word)?;
    m.try_push(b'\'')?;
    support::usage_error(ctx, "chmod", &m, 1)
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    support::usage_error(ctx, "chmod", b"missing operand", 1)
}
