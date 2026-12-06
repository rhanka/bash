//! Shared unary file predicates, integer parsing, and `StatProbe` for `test`, `[`, and `[[ ]]`.
use super::syntax::{CondBinOp, CondUnaryOp};
use super::*;
use crate::cmd::{VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Kind, Stat};

/// File predicates shared by `test`, `[`, and `[[ ]]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TestOp {
    Exists,
    NotStored,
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
        CondUnaryOp::ExistsA | CondUnaryOp::ExistsE => TestOp::Exists,
        CondUnaryOp::DirD => TestOp::Dir,
        CondUnaryOp::FileF => TestOp::File,
        CondUnaryOp::ReadableR => TestOp::Perm(0o444),
        CondUnaryOp::WritableW => TestOp::Perm(0o222),
        CondUnaryOp::ExecutableX => TestOp::Perm(0o111),
        CondUnaryOp::SetuidU => TestOp::Perm(0o4000),
        CondUnaryOp::SetgidG => TestOp::Perm(0o2000),
        CondUnaryOp::StickyK => TestOp::Perm(0o1000),
        CondUnaryOp::NonZeroSizeS => TestOp::Size,
        CondUnaryOp::SymlinkL | CondUnaryOp::SymlinkH => TestOp::Symlink,
        CondUnaryOp::BlockB | CondUnaryOp::CharC | CondUnaryOp::PipeP | CondUnaryOp::SocketS => TestOp::NotStored,
        _ => return None,
    })
}

pub(crate) fn test_op_of_arg(arg: &[u8]) -> Option<TestOp> {
    Some(match arg {
        b"-a" | b"-e" => TestOp::Exists,
        b"-b" | b"-c" | b"-p" | b"-S" | b"-O" | b"-G" | b"-N" => TestOp::NotStored,
        b"-d" => TestOp::Dir,
        b"-f" => TestOp::File,
        b"-r" => TestOp::Perm(0o444),
        b"-w" => TestOp::Perm(0o222),
        b"-x" => TestOp::Perm(0o111),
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
        TestOp::NotStored => false,
        TestOp::Dir => info.kind == Kind::Dir,
        TestOp::File => info.kind == Kind::File,
        TestOp::Symlink => info.kind == Kind::Symlink,
        TestOp::Perm(mask) => info.mode & mask != 0,
        TestOp::Size => info.kind == Kind::File && info.size > 0,
    }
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

pub(crate) fn eval_binary_simple(op: CondBinOp, l: &[u8], r: &[u8]) -> bool {
    match op {
        CondBinOp::StrEq => l == r,
        CondBinOp::StrNe => l != r,
        CondBinOp::StrLt => l < r,
        CondBinOp::StrGt => l > r,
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
