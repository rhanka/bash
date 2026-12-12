//! Filesystem failure words and diagnostics (spec L9b section 4.2; owner S6, slice S5).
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

/// Appends `<cmd>: cannot <verb> '<operand>': <reason>\n` to `out` (the buffered form of `diag`).
pub(crate) fn diag_to(out: &mut KVec<u8>, cmd: &str, verb: &str, operand: &[u8], code: Code) -> Result<(), Fail> {
    for part in diag_parts(cmd, verb, operand, code) {
        out.try_extend_from_slice(part)?;
    }
    Ok(())
}

fn diag_parts<'a>(cmd: &'a str, verb: &'a str, operand: &'a [u8], code: Code) -> [&'a [u8]; 8] {
    [cmd.as_bytes(), b": cannot ", verb.as_bytes(), b" '", operand, b"': ", reason(code).as_bytes(), b"\n"]
}

/// `<cmd>: cannot <verb> '<operand>': <reason>\n` on stderr, status `status` returned by the caller.
pub(crate) fn diag(
    ctx: &mut CmdCtx<'_>,
    cmd: &str,
    verb: &str,
    operand: &[u8],
    code: Code,
) -> Result<(), Fail> {
    write_stderr_parts(ctx, &diag_parts(cmd, verb, operand, code))
}

/// The `Fail` of a memory-class filesystem failure (`NoSpace` is a ceiling, not a diagnostic).
pub(crate) fn fail_of(_code: Code) -> Fail {
    Fail::Mem(MemError::Ceiling)
}
