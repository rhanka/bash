//! Single `u8` 59-builtin table and Step 7-10 dispatch precedence (L5-6, §5.13.2-§5.13.4).
use super::*;
use crate::cmd::COVERAGE_FEATURES;

const COV_BASE: usize = 12;
pub(super) const BUILTIN_COUNT: usize = 59;

const GRP_MASK: u8 = 0x03;
const EXT: u8 = 0;
const PRE: u8 = 1;
const PRE_POSIX: u8 = 2;
const POST: u8 = 3;
const SP: u8 = 1 << 2; // POSIX special builtin (fatal in POSIX FunctionDef, 14 names)
const PS: u8 = 1 << 3; // POSIX prefix-assign persistence (12 names; excludes unset/eval/exec)

pub(super) const ID_EVAL: u8 = 12;
pub(super) const ID_SOURCE: u8 = 21;
pub(super) const ID_DOT: u8 = 22;
pub(super) const ID_COMMAND: u8 = 30;

/// Flags indexed by `COVERAGE_FEATURES[12 + id]` (`bash:builtin:<name>`), zero duplicated strings.
static BUILTIN_FLAGS: [u8; BUILTIN_COUNT] = [
    POST | SP | PS, POST, POST, POST,                                  // 0..3:   : true false cd
    PRE | SP | PS, PRE | SP, PRE | SP | PS, PRE,                       // 4..7:   export unset exit local
    PRE | SP | PS, PRE | SP | PS, PRE | SP | PS, PRE | SP | PS,        // 8..11:  set break continue return
    PRE_POSIX | SP, PRE | SP | PS, PRE, PRE,                           // 12..15: eval shift getopts compgen
    PRE, PRE, PRE, PRE,                                                // 16..19: complete compopt pushd popd
    PRE, PRE | PS, PRE | SP | PS, PRE,                                 // 20..23: dirs source . read
    PRE, PRE, PRE, PRE,                                                // 24..27: mapfile readarray declare typeset
    PRE | SP | PS, POST, POST, POST,                                   // 28..31: readonly let command shopt
    POST | SP, POST, POST, EXT,                                        // 32..35: exec test [ echo
    EXT, EXT, POST, POST,                                               // 36..39: printf pwd alias unalias
    POST, POST, EXT, EXT,                                              // 40..43: type hash ulimit umask
    POST | SP | PS, EXT, POST, EXT,                                    // 44..47: trap times wait kill
    EXT, EXT, EXT, EXT,                                                // 48..51: jobs fg bg disown
    EXT, EXT, POST, POST,                                               // 52..55: suspend fc history help
    EXT, POST, EXT,                                                    // 56..58: enable builtin caller
];

pub(super) fn lookup(name: &[u8]) -> Option<u8> {
    let mut i = 0usize;
    while i < BUILTIN_COUNT {
        let feat = COVERAGE_FEATURES.get(COV_BASE + i)?.as_bytes();
        if feat.len() == 13 + name.len() && feat.get(13..) == Some(name) {
            return Some(i as u8);
        }
        i += 1;
    }
    None
}

pub(super) fn cov_id(id: u8) -> u16 { (COV_BASE as u16).saturating_add(u16::from(id)) }
fn flags(id: u8) -> u8 { BUILTIN_FLAGS.get(usize::from(id)).copied().unwrap_or(0) }
pub(super) fn is_pre(id: u8, posix: bool) -> bool { let g = flags(id) & GRP_MASK; g == PRE || (g == PRE_POSIX && posix) }
pub(super) fn is_post(id: u8, posix: bool) -> bool { let g = flags(id) & GRP_MASK; g == POST || (g == PRE_POSIX && !posix) }
pub(super) fn is_posix_special(name: &[u8]) -> bool { lookup(name).is_some_and(|id| flags(id) & SP != 0) }
pub(super) fn posix_persist_assign(id: u8) -> bool { flags(id) & PS != 0 }

impl Fiber {
    /// Drops the current command's pending `Frame::Restore` when a POSIX special builtin persists prefix assignments.
    #[inline(never)]
    pub(super) fn cancel_prefix_restore(&mut self) {
        let mut idx = self.vm.frames.len();
        while let Some(next) = idx.checked_sub(1) {
            idx = next;
            match self.vm.frames.get(idx) {
                Some(Frame::FdRestore(_) | Frame::ProcCleanup { .. } | Frame::SetLastArg(_)) => {}
                Some(Frame::Restore { .. }) => { let _ = self.vm.frames.remove(idx); return; }
                _ => return,
            }
        }
    }

    /// Runs a matched Step-8 or Step-10 builtin by table ID (`None` if unimplemented until L6a/L6b).
    #[inline(never)]
    pub(super) fn dispatch_builtin(
        &mut self, id: u8, name: &[u8], args: &mut KVec<KBytes>, last_arg: &mut KBytes,
    ) -> Result<Option<Flow>, Fail> {
        let persist = self.opts.posix && posix_persist_assign(id);
        match id {
            ID_EVAL => {
                let args = self.finish_dispatch(args, last_arg)?;
                self.exec_eval(&args).map(Some)
            }
            ID_SOURCE | ID_DOT => {
                if persist { self.cancel_prefix_restore(); }
                let args = self.finish_dispatch(args, last_arg)?;
                self.exec_source(args).map(Some)
            }
            _ => {
                if persist && matches!(name, b":" | b"export" | b"exit" | b"set" | b"break" | b"continue" | b"return" | b"readonly" | b"trap") {
                    self.cancel_prefix_restore();
                }
                let Some(flow) = self.run_builtin_io(name, args)? else { return Ok(None); };
                let _ = self.finish_dispatch(args, last_arg)?;
                Ok(Some(flow))
            }
        }
    }
}
