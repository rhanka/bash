//! Shared unary file predicates, UTF-16 ordering, integer parsing, and `StatProbe` for `test`, `[`, and `[[ ]]`.
use super::syntax::{CondBinOp, CondUnaryOp};
use super::*;
use crate::cmd::{VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Kind, Stat, Vfs};
use core::cmp::Ordering;

/// File predicates shared by `test`, `[`, and `[[ ]]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TestOp {
    Exists,
    NotStored,
    CharDevice,
    Dir,
    File,
    Perm(u32),
    Size,
    Symlink,
}

impl TestOp {
    pub(crate) fn follow(self) -> bool { self != Self::Symlink }
}

pub(crate) fn test_op_of_unary(op: CondUnaryOp) -> Option<TestOp> {
    Some(match op {
        CondUnaryOp::ExistsA | CondUnaryOp::ExistsE | CondUnaryOp::OwnUidO | CondUnaryOp::OwnGidG | CondUnaryOp::ModifiedN => TestOp::Exists,
        CondUnaryOp::DirD => TestOp::Dir,
        CondUnaryOp::FileF => TestOp::File,
        CondUnaryOp::ReadableR => TestOp::Perm(0o400),
        CondUnaryOp::WritableW => TestOp::Perm(0o200),
        CondUnaryOp::ExecutableX => TestOp::Perm(0o100),
        CondUnaryOp::SetuidU => TestOp::Perm(0o4000),
        CondUnaryOp::SetgidG => TestOp::Perm(0o2000),
        CondUnaryOp::StickyK => TestOp::Perm(0o1000),
        CondUnaryOp::NonZeroSizeS => TestOp::Size,
        CondUnaryOp::SymlinkL | CondUnaryOp::SymlinkH => TestOp::Symlink,
        CondUnaryOp::BlockB | CondUnaryOp::PipeP | CondUnaryOp::SocketS | CondUnaryOp::TerminalT | CondUnaryOp::NamerefR => TestOp::NotStored,
        _ => return None,
    })
}

pub(crate) fn test_op_of_arg(arg: &[u8]) -> Option<TestOp> {
    Some(match arg {
        b"-a" | b"-e" | b"-O" | b"-G" | b"-N" => TestOp::Exists,
        b"-b" | b"-p" | b"-S" => TestOp::NotStored,
        b"-c" => TestOp::CharDevice,
        b"-d" => TestOp::Dir,
        b"-f" => TestOp::File,
        b"-r" => TestOp::Perm(0o400),
        b"-w" => TestOp::Perm(0o200),
        b"-x" => TestOp::Perm(0o100),
        b"-u" => TestOp::Perm(0o4000),
        b"-g" => TestOp::Perm(0o2000),
        b"-k" => TestOp::Perm(0o1000),
        b"-s" => TestOp::Size,
        b"-h" | b"-L" => TestOp::Symlink,
        _ => return None,
    })
}

pub(crate) fn test_predicate(op: TestOp, info: Option<Stat>) -> bool {
    let Some(info) = info else { return false };
    match op {
        TestOp::Exists => true,
        TestOp::NotStored | TestOp::CharDevice => false,
        TestOp::Dir => info.kind == Kind::Dir,
        TestOp::File => info.kind == Kind::File,
        TestOp::Symlink => info.kind == Kind::Symlink,
        TestOp::Perm(mask) => info.mode & mask != 0,
        TestOp::Size => info.kind == Kind::File && info.size > 0,
    }
}

/// `-c`: virtual character devices under `/dev/` without host calls (§5.7.3).
#[inline(never)]
pub(crate) fn is_char_device(vfs: &Vfs, cwd: &[u8], path: &[u8]) -> bool {
    if path.is_empty() || path.contains(&0) { return false; }
    let Ok(r) = vfs.resolve(cwd, path) else { return false };
    matches!(r.as_slice(), b"/dev/null" | b"/dev/zero" | b"/dev/random" | b"/dev/urandom" | b"/dev/tty" | b"/dev/stdin" | b"/dev/stdout" | b"/dev/stderr")
}

/// UTF-16 code-unit lexicographic comparison for `[[ < ]]` and `[[ > ]]` (§5.7.2, B11).
#[inline(never)]
pub(crate) fn cmp_utf16_bytes(a: &[u8], b: &[u8]) -> Ordering {
    let mut i = 0;
    while i < a.len().min(b.len()) && a[i] < 0x80 && b[i] < 0x80 {
        if a[i] != b[i] { return a[i].cmp(&b[i]); }
        i += 1;
    }
    Utf16Units { bytes: &a[i..], pending: None }.cmp(Utf16Units { bytes: &b[i..], pending: None })
}

struct Utf16Units<'a> { bytes: &'a [u8], pending: Option<u16> }

impl Iterator for Utf16Units<'_> {
    type Item = u16;
    fn next(&mut self) -> Option<u16> {
        if let Some(u) = self.pending.take() { return Some(u); }
        let &first = self.bytes.first()?;
        if first < 0x80 { self.bytes = &self.bytes[1..]; return Some(u16::from(first)); }
        let w = match first { 0xC2..=0xDF => 2, 0xE0..=0xEF => 3, 0xF0..=0xF4 => 4, _ => 0 };
        if w > 0 && self.bytes.len() >= w {
            if let Some(ch) = core::str::from_utf8(&self.bytes[..w]).ok().and_then(|s| s.chars().next()) {
                self.bytes = &self.bytes[w..];
                let mut buf = [0u16; 2];
                let enc = ch.encode_utf16(&mut buf);
                if enc.len() == 2 { self.pending = Some(enc[1]); }
                return Some(enc[0]);
            }
        }
        self.bytes = &self.bytes[1..];
        Some(u16::from(first))
    }
}

/// The `test` integer grammar (spec L6b-1 5.1.2): trimmed `[+-]?[0-9]+` or empty as 0,
/// compared as `f64`; anything else is invalid (`None`).
pub(crate) fn parse_test_int(bytes: &[u8]) -> Option<f64> {
    let b = bytes.trim_ascii();
    if b.is_empty() { return Some(0.0); }
    let digits = match b { [b'-', r @ ..] | [b'+', r @ ..] => r, _ => b };
    if digits.is_empty() || !digits.iter().all(|c| c.is_ascii_digit()) { return None; }
    crate::num::parse_f64_strict(b)
}

pub(crate) fn parse_int(bytes: &[u8]) -> i64 {
    let bytes = bytes.trim_ascii();
    let (neg, digits) = match bytes {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, bytes),
    };
    let mut acc: i64 = 0;
    for &b in digits {
        if !b.is_ascii_digit() { return 0; }
        acc = acc.wrapping_mul(10).wrapping_add((b - b'0') as i64);
    }
    if neg { acc.wrapping_neg() } else { acc }
}

/// Leading-integer fallback for `[[ -eq..-ge ]]` on recoverable arithmetic errors (§5.7.2).
#[inline(never)]
pub(crate) fn parse_cond_int_fallback(bytes: &[u8]) -> i64 {
    let bytes = bytes.trim_ascii();
    let (neg, rest) = match bytes { [b'-', r @ ..] => (true, r), [b'+', r @ ..] => (false, r), _ => (false, bytes) };
    let val = parse_leading_radix(rest);
    if neg { val.wrapping_neg() } else { val }
}

fn digit_in_base(b: u8, base: u32) -> Option<u32> {
    let d = match b {
        b'0'..=b'9' => (b - b'0') as u32,
        b'a'..=b'z' => (10 + b - b'a') as u32,
        b'A'..=b'Z' => if base <= 36 { (10 + b - b'A') as u32 } else { (36 + b - b'A') as u32 },
        b'@' => 62,
        b'_' => 63,
        _ => return None,
    };
    (d < base).then_some(d)
}

fn parse_leading_radix(rest: &[u8]) -> i64 {
    let (base, digits) = if let Some(h) = rest.iter().position(|&b| b == b'#').filter(|&h| h > 0 && rest[..h].iter().all(u8::is_ascii_digit)) {
        let b = rest[..h].iter().fold(0u32, |a, &c| a.saturating_mul(10).saturating_add((c - b'0') as u32));
        if (2..=64).contains(&b) { (b, &rest[h + 1..]) } else { (10, rest) }
    } else if rest.len() >= 2 && rest[0] == b'0' && matches!(rest[1], b'x' | b'X') {
        (16, &rest[2..])
    } else if rest.len() >= 2 && rest[0] == b'0' && matches!(rest[1], b'0'..=b'7') {
        (8, rest)
    } else {
        (10, rest)
    };
    let mut acc = 0i64;
    for &b in digits {
        let Some(d) = digit_in_base(b, base) else { break };
        acc = acc.wrapping_mul(base as i64).wrapping_add(d as i64);
    }
    acc
}

pub(crate) fn eval_binary_simple(op: CondBinOp, l: &[u8], r: &[u8]) -> bool {
    match op {
        CondBinOp::StrEq => l == r,
        CondBinOp::StrNe => l != r,
        CondBinOp::StrLt => cmp_utf16_bytes(l, r) == Ordering::Less,
        CondBinOp::StrGt => cmp_utf16_bytes(l, r) == Ordering::Greater,
        CondBinOp::Eq => parse_int(l) == parse_int(r),
        CondBinOp::Ne => parse_int(l) != parse_int(r),
        CondBinOp::Lt => parse_int(l) < parse_int(r),
        CondBinOp::Le => parse_int(l) <= parse_int(r),
        CondBinOp::Gt => parse_int(l) > parse_int(r),
        CondBinOp::Ge => parse_int(l) >= parse_int(r),
        CondBinOp::Nt | CondBinOp::Ot | CondBinOp::Ef | CondBinOp::RegexMatch => false,
    }
}

pub(crate) fn binary_op_of_arg(op: &[u8]) -> Option<CondBinOp> {
    Some(match op {
        b"=" | b"==" => CondBinOp::StrEq,
        b"!=" => CondBinOp::StrNe,
        b"<" => CondBinOp::StrLt,
        b">" => CondBinOp::StrGt,
        b"-eq" => CondBinOp::Eq,
        b"-ne" => CondBinOp::Ne,
        b"-lt" => CondBinOp::Lt,
        b"-le" => CondBinOp::Le,
        b"-gt" => CondBinOp::Gt,
        b"-ge" => CondBinOp::Ge,
        b"-nt" => CondBinOp::Nt,
        b"-ot" => CondBinOp::Ot,
        b"-ef" => CondBinOp::Ef,
        _ => return None,
    })
}

/// Resumes one pending `VfsAccess::stat` for `Frame::Conditional`, storing its `Stat` on `Vm`.
pub(super) struct StatProbe {
    pub(super) access: VfsAccess,
}

impl CmdFrame for StatProbe {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.access.poll(ctx, outcome)? {
            VfsPoll::Pending(poll) => Ok(poll),
            VfsPoll::Ready(res) => {
                ctx.fiber.vm.stat_reply = Some(match res { Ok(VfsReply::Info(s)) => Some(s), _ => None });
                Ok(CmdPoll::Done(ctx.fiber.last_exit))
            }
        }
    }
}
