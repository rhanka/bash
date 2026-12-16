//! Shared completion tables (L6b-1 S6 creates; S5 reuses): the stored
//! name sets of spec section 4.5, NUL-joined in the `shopt.rs` style.

/// The 24 `-A` action names of spec section 5.6.2 (validation set only).
pub(super) const COMP_ACTIONS: &[u8] = b"\
alias\0arrayvar\0binding\0builtin\0command\0directory\0disabled\0enabled\0\
export\0file\0function\0group\0helptopic\0hostname\0job\0keyword\0running\0\
service\0setopt\0shopt\0signal\0stopped\0user\0variable";

/// The 7 `-o` names `compgen` accepts (spec section 4.5).
pub(super) const COMPGEN_OPTS: &[u8] = b"\
bashdefault\0default\0dirnames\0filenames\0noquote\0nospace\0plusdirs";

/// The 8 `-o` names `complete`/`compopt` accept: the `compgen` set plus `nosort`.
pub(super) const COMPLETE_OPTS: &[u8] = b"\
bashdefault\0default\0dirnames\0filenames\0noquote\0nospace\0plusdirs\0nosort";
