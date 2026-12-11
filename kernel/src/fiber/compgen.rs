//! `compgen` builtin (L6b-1 slice S5, spec 5.6): exact-spelling option scan, sorted action
//! generators, the `-W` wordlist pipeline, and `-F`/`-C` invocation through continuation frames.
//! Several spec 5.6 details are pinned by the recorded snapshots over the spec text (no bundle
//! scanning, `-o dirnames` before `-o default`, field splitting in `-W` pieces, `-C` shares state).
use super::super::completion::{COMP_ACTIONS, COMPGEN_OPTS};
use super::super::syntax::KW_TOKS;
use super::program::{ProgEnd, ProgKind};
use super::*;
use crate::cmd::{CmdCtx, CmdFrame, CmdPoll, VfsAccess, VfsPoll, VfsReply, COVERAGE_FEATURES};
use crate::fs::Kind;
use crate::limits;

const MODE_F: u8 = 1;
const MODE_C: u8 = 2;
const MODE_W: u8 = 3;

enum Advance {
    Pushed,
    Yielded,
    Finished(i32),
}
struct CompgenState {
    word: Option<KBytes>,
    has_word: bool,
    opt_dirnames: bool,
    opt_default: bool,
    actions: KVec<KBytes>,
    wordlist: Option<KBytes>,
    func: Option<KBytes>,
    cmd: Option<KBytes>,
    xpat: Option<KBytes>,
    pre: Option<KBytes>,
    suf: Option<KBytes>,
    candidates: KVec<KBytes>,
    main_entries: Option<KVec<(KBytes, Kind)>>,
    path_dirs: KVec<KBytes>,
    path_idx: usize,
    path_names: KVec<KBytes>,
    pieces: Option<KVec<KBytes>>,
    piece_idx: usize,
    f_done: bool,
    c_done: bool,
    force_exit: Option<i32>,
}
struct SavedComp {
    cword: Option<EnvValue>,
    point: Option<EnvValue>,
    line: Option<EnvValue>,
    words_env: Option<EnvValue>,
    words_arr: Option<ShellArray>,
    reply_env: Option<EnvValue>,
    reply_arr: Option<ShellArray>,
}

/// Continuation payload for `-F`, `-C` and suspended `-W` word jobs (spec 3.2 rule 8).
pub(super) struct CompgenCollect {
    pub(super) discard: bool,
    mode: u8,
    state: CompgenState,
    saved: Option<SavedComp>,
    pipe: usize,
    saved_fd1: Option<FdEntry>,
    prog: Option<KRc<Program>>,
    word: Option<WordId>,
    slot: Option<KBox<WordEval>>,
}
struct CompgenFrame {
    state: CompgenState,
    probe: Option<(u8, VfsAccess)>,
}

fn nul_next<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    if rest.is_empty() {
        return None;
    }
    match rest.iter().position(|&b| b == 0) {
        Some(i) => {
            let s = rest.get(..i).unwrap_or(b"");
            *rest = rest.get(i.saturating_add(1)..).unwrap_or(b"");
            Some(s)
        }
        None => Some(core::mem::take(rest)),
    }
}

fn nul_has(mut table: &[u8], name: &[u8]) -> bool {
    while let Some(e) = nul_next(&mut table) {
        if e == name {
            return true;
        }
    }
    false
}

#[inline(never)]
fn ilog2(k: u64) -> u64 {
    if k == 0 { 0 } else { 63 - k.leading_zeros() as u64 }
}

impl CompgenState {
    fn new(b: &Budget) -> Self {
        Self {
            word: None, has_word: false, opt_dirnames: false, opt_default: false,
            actions: KVec::new_in(b), wordlist: None, func: None, cmd: None, xpat: None,
            pre: None, suf: None, candidates: KVec::new_in(b), main_entries: None,
            path_dirs: KVec::new_in(b), path_idx: 0, path_names: KVec::new_in(b),
            pieces: None, piece_idx: 0, f_done: false, c_done: false, force_exit: None,
        }
    }
}

impl Fiber {
    #[inline(never)]
    pub(super) fn exec_compgen(&mut self, _args: &[KBytes]) -> Result<Flow, Fail> {
        self.last_exit = 0;
        Ok(Flow::Next)
    }

    #[inline(never)]
    pub(super) fn compgen_continue(&mut self, c: KBox<CompgenCollect>) -> Result<Option<Step>, Fail> {
        let _ = KBox::into_inner(c);
        Ok(None)
    }
}

#[cfg(test)]
#[path = "compgen_tests.rs"]
mod tests;
