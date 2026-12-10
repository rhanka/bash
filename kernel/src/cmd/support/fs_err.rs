//! Filesystem failure words and diagnostics (spec L9b section 4.2, owner S6 by the
//! identical-file rule; owner slice S5).
use super::super::CmdCtx;
use super::write_stderr_parts;
use crate::fiber::Fail;
use crate::fs::Code;
use crate::mem::{KVec, MemError};

/// The reason words of a filesystem failure, `ref` (section 4.2 table).
pub(crate) fn reason(code: Code) -> &'static str {
    match code {
        Code::NotFound => "No such file or directory",
        Code::Exists => "File exists",
        Code::NotDirectory => "Not a directory",
        Code::IsDirectory => "Is a directory",
        Code::NotEmpty => "Directory not empty",
        Code::Permission => "Permission denied",
        Code::Invalid => "Invalid argument",
        Code::TooLarge => "File too large",
        Code::NoSpace => "No space left on device",
        Code::Busy => "Device or resource busy",
        Code::CrossDevice => "Invalid cross-device link",
        Code::ReadOnly => "Read-only file system",
        Code::Unsupported | Code::Io => "Input/output error",
        Code::LinkLoop => "Too many levels of symbolic links",
    }
}

/// Appends every part to `out` (the shared buffered append behind the builders below).
#[inline(never)]
pub(crate) fn append_parts(out: &mut KVec<u8>, parts: &[&[u8]]) -> Result<(), Fail> {
    for part in parts {
        out.try_extend_from_slice(part)?;
    }
    Ok(())
}

/// Appends `<cmd>: cannot <verb> '<operand>': <reason>\n` to `out` (the buffered form of `diag`).
pub(crate) fn diag_to(out: &mut KVec<u8>, cmd: &str, verb: &str, operand: &[u8], code: Code) -> Result<(), Fail> {
    append_parts(out, &[cmd.as_bytes(), b": cannot ".as_slice(), verb.as_bytes(), b" '".as_slice(), operand, b"': ".as_slice(), reason(code).as_bytes(), b"\n".as_slice()])
}

/// Appends `<cmd>: cannot <verb> '<src>' to '<dst>': <reason>\n` to `out` (the two-operand form of `diag_to`).
#[inline(never)]
pub(crate) fn cannot_to(out: &mut KVec<u8>, cmd: &str, verb: &str, src: &[u8], dst: &[u8], code: Code) -> Result<(), Fail> {
    append_parts(out, &[cmd.as_bytes(), b": cannot ".as_slice(), verb.as_bytes(), b" '".as_slice(), src, b"' to '".as_slice(), dst, b"': ".as_slice(), reason(code).as_bytes(), b"\n".as_slice()])
}

/// `<cmd>: cannot <verb> '<operand>': <reason>\n` on stderr, status `status` returned by the caller.
#[allow(dead_code)]
pub(crate) fn diag(
    ctx: &mut CmdCtx<'_>,
    cmd: &str,
    verb: &str,
    operand: &[u8],
    code: Code,
) -> Result<(), Fail> {
    let mut out = KVec::new_in(ctx.live_budget());
    diag_to(&mut out, cmd, verb, operand, code)?;
    write_stderr_parts(ctx, &[&out])
}

/// The `Fail` of a memory-class filesystem failure: `NoSpace` is a memory ceiling (S4), not a
/// diagnostic. A command writes `Err(fail_of(code))` for `NoSpace` and diagnoses every other code.
pub(crate) fn fail_of(code: Code) -> Fail {
    match code {
        Code::NoSpace => Fail::Mem(MemError::Ceiling),
        _ => Fail::Mem(MemError::Ceiling),
    }
}
