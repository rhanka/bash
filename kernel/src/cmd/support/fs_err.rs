//! The diagnostic words of the write-side commands (spec L9b sections 4.2 and 4.3).
use super::super::CmdCtx;
use super::write_stderr_parts;
use crate::fiber::Fail;
use crate::fs::Code;
use crate::mem::MemError;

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
        Code::Busy => "Device or resource busy",
        Code::CrossDevice => "Invalid cross-device link",
        Code::ReadOnly => "Read-only file system",
        Code::NoSpace | Code::Unsupported | Code::Io => "Input/output error",
        Code::LinkLoop => "Too many levels of symbolic links",
    }
}

/// `<cmd>: cannot <verb> '<operand>': <reason>\n` on stderr, status `status` returned by the caller.
/// Kept for the chmod follow-up patch; the kept commands buffer through `cmd_mkdir::diag_line`.
#[allow(dead_code)]
pub(crate) fn diag(ctx: &mut CmdCtx<'_>, cmd: &str, verb: &str, operand: &[u8], code: Code) -> Result<(), Fail> {
    write_stderr_parts(ctx, &[cmd.as_bytes(), b": cannot ", verb.as_bytes(), b" '", operand, b"': ", reason(code).as_bytes(), b"\n"])
}

/// The `Fail` of a memory-class filesystem failure: `NoSpace` is a memory ceiling (S4), not a
/// diagnostic. A command writes `Err(fail_of(code))` for `NoSpace` and diagnoses every other code.
pub(crate) fn fail_of(code: Code) -> Fail {
    let _ = code;
    Fail::Mem(MemError::Ceiling)
}
