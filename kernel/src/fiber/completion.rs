//! Shared completion tables (L6b-1 spec 4.5): the stored action and option name sets only.
//! The keyword and shopt candidate sets are derived in `compgen` from the lexer and `shopt`
//! tables; no slice may store a second copy of either list here.

/// The 24 `-A` action names accepted by `compgen` (validation set; most generators are empty).
pub(super) const COMP_ACTIONS: &[u8] = b"\
alias\0arrayvar\0binding\0builtin\0command\0directory\0disabled\0enabled\0export\0file\0\
function\0group\0helptopic\0hostname\0job\0keyword\0running\0service\0setopt\0shopt\0\
signal\0stopped\0user\0variable";

/// The 7 `-o` names `compgen` accepts (`nosort` is invalid there).
pub(super) const COMPGEN_OPTS: &[u8] = b"bashdefault\0default\0dirnames\0filenames\0noquote\0nospace\0plusdirs";

/// The 8 `-o` names `complete`/`compopt` accept (the same 7 plus `nosort`).
pub(super) const COMPLETE_OPTS: &[u8] = b"bashdefault\0default\0dirnames\0filenames\0noquote\0nospace\0nosort\0plusdirs";
