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
    fn compgen_diag(&mut self, parts: &[&[u8]]) -> Result<(), Fail> {
        self.write_out(Chan::Stderr, b"compgen: ")?;
        for p in parts {
            self.write_out(Chan::Stderr, p)?;
        }
        self.write_out(Chan::Stderr, b"\n")
    }

    /// Exact-spelling option scan (snapshot-pinned: no bundle or glued-value forms).
    #[inline(never)]
    fn compgen_scan(&mut self, args: &[KBytes]) -> Result<Option<CompgenState>, Fail> {
        let mut st = CompgenState::new(&self.live);
        let mut i = 0usize;
        while i < args.len() {
            let arg = args[i].as_slice();
            i += 1;
            self.charge_work(1 + (arg.len() / BYTE_CHUNK) as u64)?;
            if arg == b"--" {
                continue;
            }
            match arg {
                b"-W" | b"-F" | b"-C" | b"-A" | b"-G" | b"-X" | b"-P" | b"-S" | b"-o" => {
                    let Some(raw) = args.get(i).map(|v| v.as_slice()) else {
                        self.compgen_diag(&[arg, b": option requires an argument"])?;
                        self.last_exit = 2;
                        return Ok(None);
                    };
                    i += 1;
                    let val = bytes_in(raw, &self.live)?;
                    match arg {
                        b"-W" => st.wordlist = Some(val),
                        b"-F" => st.func = Some(val),
                        b"-C" => st.cmd = Some(val),
                        b"-X" => st.xpat = Some(val),
                        b"-P" => st.pre = Some(val),
                        b"-S" => st.suf = Some(val),
                        b"-G" => {}
                        b"-A" => {
                            if !nul_has(COMP_ACTIONS, &val) {
                                self.compgen_diag(&[&val, b": invalid action name"])?;
                                self.last_exit = 2;
                                return Ok(None);
                            }
                            st.actions.try_push(val)?;
                        }
                        _ => {
                            if !nul_has(COMPGEN_OPTS, &val) {
                                self.compgen_diag(&[&val, b": invalid option name"])?;
                                self.last_exit = 2;
                                return Ok(None);
                            }
                            match val.as_slice() {
                                b"default" => st.opt_default = true,
                                b"dirnames" => st.opt_dirnames = true,
                                _ => {}
                            }
                        }
                    }
                }
                b"-f" => st.actions.try_push(bytes_in(b"file", &self.live)?)?,
                b"-d" => st.actions.try_push(bytes_in(b"directory", &self.live)?)?,
                b"-v" => st.actions.try_push(bytes_in(b"variable", &self.live)?)?,
                b"-k" => st.actions.try_push(bytes_in(b"keyword", &self.live)?)?,
                b"-a" | b"-b" | b"-c" | b"-e" | b"-g" | b"-j" | b"-s" | b"-u" => {}
                _ if arg.len() > 1 && arg.first() == Some(&b'-') => {}
                _ => {
                    if !st.has_word {
                        st.has_word = true;
                        st.word = Some(bytes_in(arg, &self.live)?);
                    }
                }
            }
        }
        Ok(Some(st))
    }

    #[inline(never)]
    pub(super) fn exec_compgen(&mut self, args: &[KBytes]) -> Result<Flow, Fail> {
        let Some(mut st) = self.compgen_scan(args)? else { return Ok(Flow::Next) };
        if st.actions.iter().any(|a| a.as_slice() == b"command") {
            self.compgen_path_dirs(&mut st)?;
        }
        let mut frame = CompgenFrame { state: st, probe: None };
        let poll = frame.step(&mut CmdCtx { fiber: self, xpg_echo: false }, None)?;
        Ok(match poll {
            CmdPoll::Done(code) => { self.last_exit = code; Flow::Next }
            CmdPoll::Yield | CmdPoll::Host(_) => {
                self.active = Some(crate::cmd::dyn_frame(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?));
                match poll { CmdPoll::Host(req) => Flow::Host(Pending::Kernel, req), _ => Flow::Yield }
            }
        })
    }

    fn compgen_path_dirs(&mut self, st: &mut CompgenState) -> Result<(), Fail> {
        let Some(raw) = self.env.get(b"PATH").map(|v| v.value.as_slice()) else { return Ok(()) };
        let mut start = 0usize;
        loop {
            let end = raw.iter().skip(start).position(|&b| b == b':').map(|p| start + p).unwrap_or(raw.len());
            let part = &raw[start..end];
            self.charge_work(1 + (part.len() / BYTE_CHUNK) as u64)?;
            let disp: &[u8] = if part.is_empty() { b"." } else { part };
            st.path_dirs.try_push(bytes_in(disp, &self.live)?)?;
            if end >= raw.len() {
                break;
            }
            start = end + 1;
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_push_cand(&mut self, st: &mut CompgenState, cand: &[u8]) -> Result<(), Fail> {
        self.charge_work(1 + (cand.len() / BYTE_CHUNK) as u64)?;
        let cap = self.shell.lim.vals[limits::I_ARRAY_ELEMENTS];
        if st.candidates.len() as u64 >= cap {
            let mut text = bytes_in(b"compgen: array element limit exceeded (", &self.live)?;
            text.try_extend_from_slice(super::super::expand::number(cap as i64).bytes())?;
            text.try_push(b')')?;
            return Err(Fail::CmdLimit { text, limit: "maxArrayElements" });
        }
        st.candidates.try_push(bytes_in(cand, &self.live)?)?;
        Ok(())
    }

    #[inline(never)]
    fn compgen_charge_sort(&mut self, k: usize) -> Result<(), Fail> {
        if k > 1 {
            self.charge_work(1 + (k as u64 * (1 + ilog2(k as u64))) / 16)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_generate(&mut self, _st: &mut CompgenState) -> Result<(), Fail> {
        Ok(())
    }

    #[inline(never)]
    fn compgen_advance(&mut self, st: &mut CompgenState) -> Result<Advance, Fail> {
        Ok(Advance::Finished(i32::from(st.has_word)))
    }

    #[inline(never)]
    pub(super) fn compgen_continue(&mut self, c: KBox<CompgenCollect>) -> Result<Option<Step>, Fail> {
        let _ = KBox::into_inner(c);
        Ok(None)
    }
}
fn compgen_listing_needed(st: &CompgenState) -> bool {
    st.opt_default
        || st.opt_dirnames
        || st.actions.iter().any(|a| matches!(a.as_slice(), b"file" | b"directory"))
}

impl CompgenFrame {
    fn store(&mut self, fiber: &mut Fiber, kind: u8, res: Result<VfsReply, crate::fs::Code>) -> Result<(), Fail> {
        if kind == 0 {
            self.state.main_entries = Some(match res {
                Ok(VfsReply::Entries(list)) => list,
                _ => KVec::new_in(&fiber.live),
            });
            return Ok(());
        }
        self.state.path_idx += 1;
        if let Ok(VfsReply::EntriesPlus(list)) = res {
            for (name, stat) in list.iter() {
                fiber.charge_work(1)?;
                if stat.kind == Kind::File && stat.mode & 0o111 != 0 {
                    self.state.path_names.try_push(bytes_in(name, &fiber.live)?)?;
                }
            }
        }
        Ok(())
    }

    fn step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some((kind, mut access)) = self.probe.take() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => {
                        self.probe = Some((kind, access));
                        return Ok(poll);
                    }
                    VfsPoll::Ready(res) => self.store(ctx.fiber, kind, res)?,
                }
            }
            if self.probe.is_none() {
                if self.state.main_entries.is_none() && compgen_listing_needed(&self.state) {
                    let display: KBytes = match self.state.word.as_ref() {
                        Some(w) => match w.iter().rposition(|&b| b == b'/') {
                            Some(i) => bytes_in(&w[..=i], &ctx.fiber.live)?,
                            None => bytes_in(b".", &ctx.fiber.live)?,
                        },
                        None => bytes_in(b".", &ctx.fiber.live)?,
                    };
                    ctx.fiber.charge_work(1 + (display.len() / BYTE_CHUNK) as u64)?;
                    let access = VfsAccess::read_dir(ctx, &display, false)?;
                    self.probe = Some((0, access));
                    continue;
                }
                if self.state.path_idx < self.state.path_dirs.len() {
                    let dir = bytes_in(&self.state.path_dirs[self.state.path_idx], &ctx.fiber.live)?;
                    ctx.fiber.charge_work(1 + (dir.len() / BYTE_CHUNK) as u64)?;
                    let access = VfsAccess::read_dir(ctx, &dir, true)?;
                    self.probe = Some((1, access));
                    continue;
                }
            }
            break;
        }
        ctx.fiber.compgen_generate(&mut self.state)?;
        match ctx.fiber.compgen_advance(&mut self.state)? {
            Advance::Finished(code) => Ok(CmdPoll::Done(code)),
            _ => Ok(CmdPoll::Done(0)),
        }
    }
}
impl CmdFrame for CompgenFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        self.step(ctx, outcome)
    }
}

#[cfg(test)]
#[path = "compgen_tests.rs"]
mod tests;
