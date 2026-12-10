//! Filesystem diagnostic words shared by the leaf commands (spec L9b section 4.2).
use crate::fiber::Fail;
use crate::fs::Code;
use crate::mem::MemError;

/// The reason words of a filesystem failure, `ref` (§4.2 table).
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

/// The `Fail` of a memory-class filesystem failure: `NoSpace` is a memory ceiling (S4), not a
/// diagnostic. A command writes `Err(fail_of(code))` for `NoSpace` and diagnoses every other code.
pub(crate) fn fail_of(_code: Code) -> Fail {
    Fail::Mem(MemError::Ceiling)
}
