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
use crate::regex::decode_scalar;

const MODE_F: u8 = 1;
const MODE_C: u8 = 2;
const MODE_W: u8 = 3;

enum Advance {
    Pushed,
    Yielded,
    Finished(i32),
}

/// Continuation payload for `-F`, `-C` and suspended `-W` word jobs (spec 3.2 rule 8).
/// The `sv_*` fields hold the saved `COMP_*`/`COMPREPLY` slots for `-F` (inlined for size).
pub(in crate::fiber) struct CompgenCollect {
    pub(super) discard: bool,
    mode: u8,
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
    main_entries: KVec<(KBytes, Kind)>,
    main_done: bool,
    path_dirs: KVec<KBytes>,
    path_idx: usize,
    path_names: KVec<KBytes>,
    pieces: KVec<KBytes>,
    pieces_on: bool,
    piece_idx: usize,
    f_done: bool,
    c_done: bool,
    force_exit: Option<i32>,
    probe: Option<(u8, VfsAccess)>,
    pipe: usize,
    saved_fd1: FdEntry,
    has_fd1: bool,
    prog: KRc<Program>,
    job_word: Option<WordId>,
    slot: Option<KBox<WordEval>>,
    sv_cword: Option<EnvValue>,
    sv_point: Option<EnvValue>,
    sv_line: Option<EnvValue>,
    sv_words_env: Option<EnvValue>,
    sv_words_arr: Option<ShellArray>,
    sv_reply_env: Option<EnvValue>,
    sv_reply_arr: Option<ShellArray>,
}

impl CompgenCollect {
    pub(super) fn is_command(&self) -> bool {
        self.mode == MODE_C
    }

    #[inline(never)]
    fn new(b: &Budget) -> Result<Self, Fail> {
        let prog = KRc::try_new_in(
            Program { source: KBytes::new_in(b), ast: Ast::new_in(b), source_name: None },
            b,
        )
        .map_err(|(_, e)| Fail::Mem(e))?;
        Ok(Self {
            discard: false, mode: 0, pipe: 0, saved_fd1: FdEntry::Stdout, has_fd1: false,
            prog, job_word: None, slot: None, sv_cword: None, sv_point: None, sv_line: None,
            sv_words_env: None, sv_words_arr: None, sv_reply_env: None, sv_reply_arr: None,
            word: None, has_word: false, opt_dirnames: false, opt_default: false,
            actions: KVec::new_in(b), wordlist: None, func: None, cmd: None, xpat: None,
            pre: None, suf: None, candidates: KVec::new_in(b), main_entries: KVec::new_in(b),
            main_done: false, path_dirs: KVec::new_in(b), path_idx: 0,
            path_names: KVec::new_in(b), pieces: KVec::new_in(b), pieces_on: false,
            piece_idx: 0, f_done: false, c_done: false, force_exit: None, probe: None,
        })
    }
}

#[inline(never)]
fn nul_next<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    if rest.is_empty() {
        return None;
    }
    let data = *rest;
    match data.iter().position(|&b| b == 0) {
        Some(i) => {
            *rest = &data[i + 1..];
            Some(&data[..i])
        }
        None => {
            *rest = &[];
            Some(data)
        }
    }
}

/// Encodes one lone UTF-16 surrogate half with the sentinel lead byte 0xF5, which
/// never starts a valid UTF-8 sequence. Raw ED B8 81-style bytes stay raw, so the
/// host can tell a generated half from ordinary invalid UTF-8.
fn push_lone_surrogate(out: &mut KBytes, u: u16) -> Result<(), Fail> {
    let v = u - 0xD800;
    out.try_extend_from_slice(&[0xF5, 0x80 | ((v >> 6) & 0x1F) as u8, 0x80 | (v & 0x3F) as u8])?;
    Ok(())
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

impl Fiber {
    /// Takes the collect state out, leaving a fresh one behind (the continuation hand-off shape).
    #[inline(never)]
    fn compgen_swap(&self, st: &mut CompgenCollect) -> Result<CompgenCollect, Fail> {
        Ok(core::mem::replace(st, CompgenCollect::new(&self.live)?))
    }

    /// Charges `bytes` prospectively, then copies it into `out`.
    #[inline(never)]
    fn compgen_push_charged(&self, out: &mut KVec<KBytes>, bytes: &[u8]) -> Result<(), Fail> {
        self.charge_work(1 + (bytes.len() / BYTE_CHUNK) as u64)?;
        out.try_push(bytes_in(bytes, &self.live)?)?;
        Ok(())
    }

    /// Copies `bytes` into `out` (no work charge).
    #[inline(never)]
    fn compgen_push_copy(&self, out: &mut KVec<KBytes>, bytes: &[u8]) -> Result<(), Fail> {
        out.try_push(bytes_in(bytes, &self.live)?)?;
        Ok(())
    }

    /// Pushes the token built in `cur` and starts a fresh one.
    #[inline(never)]
    fn compgen_flush_tok(&self, toks: &mut KVec<KBytes>, cur: &mut KBytes) -> Result<(), Fail> {
        toks.try_push(core::mem::replace(cur, KBytes::new_in(&self.live)))?;
        Ok(())
    }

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
    fn compgen_scan(&mut self, args: &[KBytes]) -> Result<Option<CompgenCollect>, Fail> {
        let mut st = CompgenCollect::new(&self.live)?;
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
                    self.charge_work(1 + (raw.len() / BYTE_CHUNK) as u64)?;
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
                b"-f" => self.compgen_push_copy(&mut st.actions, b"file")?,
                b"-d" => self.compgen_push_copy(&mut st.actions, b"directory")?,
                b"-v" => self.compgen_push_copy(&mut st.actions, b"variable")?,
                b"-k" => self.compgen_push_copy(&mut st.actions, b"keyword")?,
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
        let mut frame = st;
        let poll = frame.step(&mut CmdCtx { fiber: self, xpg_echo: false }, None)?;
        Ok(match poll {
            CmdPoll::Done(code) => { self.last_exit = code; Flow::Next }
            CmdPoll::Request { argv, stdin } => {
                let boxed = crate::cmd::dyn_frame(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?);
                self.park_nested(boxed, argv, stdin)?;
                Flow::Next
            }
            CmdPoll::Yield | CmdPoll::Host(_) => {
                self.active = Some(crate::cmd::dyn_frame(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?));
                match poll { CmdPoll::Host(req) => Flow::Host(Pending::Kernel, req), _ => Flow::Yield }
            }
        })
    }

    fn compgen_path_dirs(&mut self, st: &mut CompgenCollect) -> Result<(), Fail> {
        let Some(raw) = self.env.get(b"PATH").map(|v| v.value.as_slice()) else { return Ok(()) };
        // Charge the whole PATH scan prospectively, before splitting or materializing any part.
        self.charge_work(1 + (raw.len() / BYTE_CHUNK) as u64)?;
        let mut start = 0usize;
        loop {
            let end = raw.iter().skip(start).position(|&b| b == b':').map(|p| start + p).unwrap_or(raw.len());
            let part = &raw[start..end];
            self.charge_work(1)?;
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
    fn compgen_push_cand(&mut self, st: &mut CompgenCollect, cand: &[u8]) -> Result<(), Fail> {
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
    fn compgen_finish(&mut self, st: &mut CompgenCollect, preserve: bool) -> Result<i32, Fail> {
        let cands = core::mem::replace(&mut st.candidates, KVec::new_in(&self.live));
        let extglob = self.shopt.extglob;
        let mut printed = 0i64;
        for cand in cands.iter() {
            let keep = match st.xpat.as_ref() {
                None => true,
                Some(p) if p.first() == Some(&b'!') => self.match_glob_pattern(cand, &p[1..], extglob)?,
                Some(p) => !self.match_glob_pattern(cand, p, extglob)?,
            };
            if !keep {
                continue;
            }
            if let Some(pre) = st.pre.as_ref() {
                self.write_out(Chan::Stdout, pre)?;
            }
            self.write_out(Chan::Stdout, cand)?;
            if let Some(suf) = st.suf.as_ref() {
                self.write_out(Chan::Stdout, suf)?;
            }
            self.write_out(Chan::Stdout, b"\n")?;
            printed += 1;
        }
        let code = if preserve {
            self.last_exit
        } else if let Some(f) = st.force_exit {
            f
        } else if st.has_word && printed == 0 {
            1
        } else {
            0
        };
        if !preserve {
            self.last_exit = code;
        }
        Ok(code)
    }

    #[cfg(not(feature = "bc2"))]
    #[inline(never)]
    fn compgen_ast_parse(&mut self, text: &[u8]) -> Result<Ast, super::super::syntax::Error> {
        let max_hd = limits::index_of("maxHeredocSize").and_then(|i| self.shell.lim.vals.get(i).copied()).unwrap_or(u64::MAX);
        Ast::parse(text, max_hd, &self.live, &mut |u| self.charge_work(u).map_err(|_| ()))
    }

    /// Parses one `-W` piece; `None` asks the caller for the literal fallback.
    #[cfg(not(feature = "bc2"))]
    fn compgen_parse_piece(&mut self, text: &[u8]) -> Result<Option<(KRc<Program>, WordId)>, Fail> {
        let mut wid = WordId(0);
        let ast = match Ast::parse_word(text, &self.live, &mut |u| self.charge_work(u).map_err(|_| ()), &mut wid) {
            Ok(a) => a,
            Err(super::super::syntax::Error::Memory(e)) => return Err(Fail::Mem(e)),
            Err(super::super::syntax::Error::Work) => return Err(Fail::Work),
            Err(_) => return Ok(None),
        };
        let source = bytes_in(text, &self.live)?;
        let prog = KRc::try_new_in(Program { source, ast, source_name: None }, &self.live).map_err(|(_, e)| Fail::Mem(e))?;
        Ok(Some((prog, wid)))
    }

    #[inline(never)]
    fn compgen_unquote(&mut self, s: &[u8]) -> Result<KBytes, Fail> {
        let mut out = KBytes::new_in(&self.live);
        let mut i = 0usize;
        while i < s.len() {
            match s[i] {
                b'\\' if i + 1 < s.len() => {
                    out.try_push(s[i + 1])?;
                    i += 2;
                }
                b'\'' | b'"' => i += 1,
                b => {
                    out.try_push(b)?;
                    i += 1;
                }
            }
        }
        Ok(out)
    }

    /// Snapshot-pinned coverage: piece expansion fires no coverage hits at all.
    #[inline(never)]
    fn compgen_piece_run(&mut self, prog: &Program, wid: WordId, slot: &mut Option<KBox<WordEval>>, out: &mut KVec<KBytes>) -> Result<bool, Fail> {
        let was = self.opts.noglob;
        self.opts.noglob = true;
        let r = match self.fields_word_job(&prog.ast, slot, Src::Word(wid)) {
            Ok(Some(ev)) => self.finish_fields(&prog.ast, &ev.segs, out, false).map(|()| true),
            Ok(None) => Ok(false),
            Err(f) => Err(f),
        };
        self.opts.noglob = was;
        r
    }

    /// Parks a suspended `-W` word job: collect frame, program switch, substitution on top.
    #[inline(never)]
    fn compgen_suspend_w(&mut self, collect: CompgenCollect) -> Result<Advance, Fail> {
        let part = self.vm.subst_req.take();
        let prog = collect.prog.clone();
        self.vm.frames.try_push(Frame::CompgenCollect(KBox::try_new_in(collect, &self.live).map_err(|(_, e)| e)?))?;
        let Some(part) = part else { return Ok(Advance::Yielded) };
        let prior = self.switch_program(prog.clone());
        self.vm.source_depth += 1;
        // A refused allocation hands the frame back. It is built with `ProgKind::Eval`, which owns
        // nothing, so releasing the previous program is the whole cleanup and neither the `ProgEnd`
        // nor the `ProgKind` drop glue is emitted (R10).
        let pe = KBox::try_new_in(ProgEnd { prior, kind: ProgKind::Eval }, &self.live).map_err(
            |(ProgEnd { prior, kind }, e)| {
                drop(prior);
                core::mem::forget(kind);
                Fail::Mem(e)
            },
        )?;
        self.vm.frames.try_push(Frame::ProgEnd(pe))?;
        self.start_subst(&prog.ast, part, 1)?;
        Ok(Advance::Pushed)
    }

    #[inline(never)]
    fn compgen_advance(&mut self, st: &mut CompgenCollect) -> Result<Advance, Fail> {
        if st.pieces_on {
            loop {
                let Some(raw) = st.pieces.get(st.piece_idx).map(|p| p.as_slice()) else { break };
                let raw_len = raw.len();
                self.charge_work(1 + (raw_len / BYTE_CHUNK) as u64)?;
                let piece = bytes_in(raw, &self.live)?;
                let text: KBytes = if piece.starts_with(b"~/") {
                    match self.env.get(b"HOME").map(|h| h.value.as_slice()) {
                        Some(home) => {
                            let mut t = bytes_in(home, &self.live)?;
                            self.hit("bash:expansion:tilde")?;
                            t.try_extend_from_slice(&piece[1..])?;
                            t
                        }
                        None => piece,
                    }
                } else if piece.first() == Some(&b'~') {
                    // Bare `~` and `~user` stay literal in the reference (snapshot-pinned):
                    // escape the tilde so the fields expansion does not expand it.
                    let mut t = bytes_in(b"\\", &self.live)?;
                    t.try_extend_from_slice(&piece)?;
                    t
                } else {
                    piece
                };
                #[cfg(feature = "bc2")]
                {
                    let live = self.live.clone();
                    let w = if super::super::bc2::bc_check_word(&text, &live, &mut |u| self.charge_work(u))? {
                        text
                    } else {
                        let u = self.compgen_unquote(&text)?;
                        if u.as_slice() != text.as_slice() && super::super::bc2::bc_check_word(&u, &live, &mut |u| self.charge_work(u))? {
                            u
                        } else {
                            if st.word.as_ref().is_none_or(|w| u.starts_with(w)) { self.compgen_push_cand(st, &u)?; }
                            st.piece_idx += 1;
                            continue;
                        }
                    };
                    if !self.vm.bc.active() { return Err(Fail::Unsupported("compgen")); }
                    let collect = self.compgen_swap(st)?;
                    self.bc_comp_start_w(w, collect)?;
                    return Ok(Advance::Pushed);
                }
                #[cfg(not(feature = "bc2"))]
                {
                let mut prepared = self.compgen_parse_piece(&text)?;
                let mut literal: Option<KBytes> = None;
                if prepared.is_none() {
                    let u = self.compgen_unquote(&text)?;
                    if u.as_slice() != text.as_slice() {
                        prepared = self.compgen_parse_piece(&u)?;
                    }
                    if prepared.is_none() {
                        literal = Some(u);
                    }
                }
                if let Some(u) = literal {
                    if st.word.as_ref().is_none_or(|w| u.starts_with(w)) {
                        self.compgen_push_cand(st, &u)?;
                    }
                    st.piece_idx += 1;
                    continue;
                }
                let Some((prog, wid)) = prepared else { continue };
                let mut slot: Option<KBox<WordEval>> = None;
                let mut fields = KVec::new_in(&self.live);
                if self.compgen_piece_run(&prog, wid, &mut slot, &mut fields)? {
                    for f in fields.iter() {
                        if st.word.as_ref().is_none_or(|w| f.starts_with(w)) {
                            self.compgen_push_cand(st, f)?;
                        }
                    }
                    st.piece_idx += 1;
                    continue;
                }
                let mut collect = self.compgen_swap(st)?;
                collect.mode = MODE_W;
                collect.prog = prog;
                collect.job_word = Some(wid);
                collect.slot = slot;
                return self.compgen_suspend_w(collect);
                }
            }
        }
        if self.compgen_start_f(st)? {
            return Ok(Advance::Pushed);
        }
        if self.compgen_start_c(st)? {
            return Ok(Advance::Pushed);
        }
        Ok(Advance::Finished(self.compgen_finish(st, false)?))
    }

    /// Starts the `-F` invocation once; `true` when the function call was pushed.
    #[inline(never)]
    fn compgen_start_f(&mut self, st: &mut CompgenCollect) -> Result<bool, Fail> {
        if st.f_done {
            return Ok(false);
        }
        st.f_done = true;
        let Some(fname) = st.func.as_ref().map(|f| bytes_in(f, &self.live)).transpose()? else {
            return Ok(false);
        }; #[cfg(feature = "bc2")] if self.vm.bc.active() { return self.bc_compgen_f(st, fname); }
        if self.vm.functions.get(&fname).is_none() {
            return Ok(false);
        }
        let word2 = match st.word.as_ref() {
            Some(w) => bytes_in(w, &self.live)?,
            None => bytes_in(b"", &self.live)?,
        };
        let mut collect = self.compgen_swap(st)?;
        collect.mode = MODE_F;
        self.compgen_fill_saved(&mut collect)?;
        self.compgen_setup_comp()?;
        self.vm.frames.try_push(Frame::CompgenCollect(KBox::try_new_in(collect, &self.live).map_err(|(_, e)| e)?))?;
        let mut fargs = KVec::new_in(&self.live);
        self.compgen_push_copy(&mut fargs, b"compgen")?;
        fargs.try_push(word2)?;
        self.compgen_push_copy(&mut fargs, b"")?;
        let mut last = KBytes::new_in(&self.live);
        // A pushed call reports `Flow::Next`, which the continuation applies itself: the
        // flow is consumed here instead of the whole `Option` being dropped (R10).
        if let Some(flow) = self.try_call_function(&fname, &mut fargs, &mut last)? {
            drop(flow);
        }
        Ok(true)
    }

    /// Starts the `-C` invocation once; `true` when the captured command was pushed.
    #[inline(never)]
    fn compgen_start_c(&mut self, st: &mut CompgenCollect) -> Result<bool, Fail> {
        if st.c_done {
            return Ok(false);
        }
        st.c_done = true;
        let Some(cmd) = st.cmd.as_ref().map(|c| bytes_in(c, &self.live)).transpose()? else {
            return Ok(false);
        };
        #[cfg(feature = "bc2")]
        {
            let (live, shell) = (self.live.clone(), self.shell.clone());
            let cwd = bytes_in(&self.cwd, &live)?;
            let res = super::super::bc2::bc_parse_check(&cmd, &live, &shell, &cwd, &mut |u| self.charge_work(u))?;
            let (line, col, msg): (i64, i64, KBytes) = match res {
                super::super::bc2::ParseCheck::Ok | super::super::bc2::ParseCheck::Blank | super::super::bc2::ParseCheck::Unsupported => {
                    if !self.vm.bc.active() { return Err(Fail::Unsupported("compgen")); }
                    let collect = self.compgen_swap(st)?;
                    self.bc_comp_start_c(cmd, collect)?;
                    return Ok(true);
                }
                super::super::bc2::ParseCheck::Lexer { line, msg } => (i64::from(line), 1, bytes_in(msg, &live)?),
                super::super::bc2::ParseCheck::Parser { line, col, msg } => (i64::from(line), i64::from(col), msg),
            };
            self.write_out(Chan::Stderr, b"compgen: -C: Parse error at ")?;
            self.write_out(Chan::Stderr, super::super::expand::number(line).bytes())?;
            self.write_out(Chan::Stderr, b":")?;
            self.write_out(Chan::Stderr, super::super::expand::number(col).bytes())?;
            self.write_out(Chan::Stderr, b": ")?;
            self.write_out(Chan::Stderr, &msg)?;
            self.write_out(Chan::Stderr, b"\n")?;
            st.force_exit = Some(2);
            return Ok(false);
        }
        #[cfg(not(feature = "bc2"))]
        match self.compgen_ast_parse(&cmd) {
            Ok(_) => {
                let idx = self.vm.pipes.len();
                self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
                let saved_fd1 = core::mem::replace(&mut self.fds.std[1], FdEntry::Pipe(idx));
                let mut collect = self.compgen_swap(st)?;
                collect.mode = MODE_C;
                collect.pipe = idx;
                collect.saved_fd1 = saved_fd1;
                collect.has_fd1 = true;
                self.vm.frames.try_push(Frame::CompgenCollect(KBox::try_new_in(collect, &self.live).map_err(|(_, e)| e)?))?;
                self.parse_and_enter(cmd, b"compgen", None, None)?;
                Ok(true)
            }
            Err(super::super::syntax::Error::Memory(e)) => Err(Fail::Mem(e)),
            Err(super::super::syntax::Error::Work) => Err(Fail::Work),
            Err(e) => {
                let (line, col, msg): (i64, i64, &[u8]) = match &e {
                    super::super::syntax::Error::Lexer { line, message } => (i64::from(*line), 1, message),
                    super::super::syntax::Error::Parser { line, col, message } => (i64::from(*line), i64::from(*col), message),
                    _ => (1, 1, b"syntax error"),
                };
                self.write_out(Chan::Stderr, b"compgen: -C: Parse error at ")?;
                self.write_out(Chan::Stderr, super::super::expand::number(line).bytes())?;
                self.write_out(Chan::Stderr, b":")?;
                self.write_out(Chan::Stderr, super::super::expand::number(col).bytes())?;
                self.write_out(Chan::Stderr, b": ")?;
                self.write_out(Chan::Stderr, msg)?;
                self.write_out(Chan::Stderr, b"\n")?;
                st.force_exit = Some(2);
                Ok(false)
            }
        }
    }

    /// One sorted action set: sort bytewise, dedup, prefix-filter, append.
    #[inline(never)]
    fn compgen_emit_set(&mut self, st: &mut CompgenCollect, set: &mut KVec<KBytes>) -> Result<(), Fail> {
        self.compgen_charge_sort(set.len())?;
        self.charge_work(set.len() as u64)?;
        Self::sort_kbytes(set.as_mut_slice());
        let mut previous = None;
        for cand in set.iter() {
            if previous == Some(cand) {
                continue;
            }
            previous = Some(cand);
            if st.word.as_ref().is_some_and(|w| !cand.starts_with(w)) {
                continue;
            }
            self.compgen_push_cand(st, cand)?;
        }
        Ok(())
    }

    /// The shared file listing set of the current `word` (`dirpart + name`, base prefix).
    #[inline(never)]
    fn compgen_listing_set(&mut self, st: &CompgenCollect, dirs_only: bool, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let entries = &st.main_entries;
        // Charge the word scan prospectively, before locating its last slash.
        if let Some(w) = st.word.as_ref() {
            self.charge_work(1 + (w.len() / BYTE_CHUNK) as u64)?;
        }
        let (dirpart, base): (&[u8], &[u8]) = match st.word.as_ref() {
            Some(w) => match w.iter().rposition(|&b| b == b'/') {
                Some(i) => (&w[..=i], &w[i + 1..]),
                None => (b"", w.as_slice()),
            },
            None => (b"", b""),
        };
        for (name, kind) in entries.iter() {
            // Charge byte-proportionally before the kind and prefix examinations,
            // so rejected long names cannot escape the accounting.
            self.charge_work(1 + ((dirpart.len() + name.len()) / BYTE_CHUNK) as u64)?;
            if dirs_only && *kind != Kind::Dir {
                continue;
            }
            if !name.starts_with(base) {
                continue;
            }
            let mut cand = bytes_in(dirpart, &self.live)?;
            cand.try_extend_from_slice(name)?;
            out.try_push(cand)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_action_set(&mut self, st: &CompgenCollect, action: &[u8], out: &mut KVec<KBytes>) -> Result<(), Fail> {
        match action {
            b"file" => self.compgen_listing_set(st, false, out),
            b"directory" => self.compgen_listing_set(st, true, out),
            b"variable" => {
                for (name, _) in self.env.iter() {
                    self.compgen_push_charged(out, name.bytes())?;
                }
                for name in self.arrays.arrays.keys() {
                    self.compgen_push_charged(out, name)?;
                }
                // A materialized PIPESTATUS was already charged and copied in the loop above.
                if self.arrays.pipestatus.is_some() {
                    self.compgen_push_charged(out, b"PIPESTATUS")?;
                }
                Ok(())
            }
            b"export" => {
                for (name, v) in self.env.iter() {
                    self.charge_work(1 + (name.bytes().len() / BYTE_CHUNK) as u64)?;
                    if v.exported {
                        out.try_push(bytes_in(name.bytes(), &self.live)?)?;
                    }
                }
                Ok(())
            }
            b"function" => { #[cfg(feature = "bc2")] if self.vm.bc.active() { return self.bc_compgen_fns(out); }
                for name in self.vm.functions.keys() {
                    self.compgen_push_charged(out, name)?;
                }
                Ok(())
            }
            b"alias" => {
                for (name, _) in self.env.iter() {
                    self.charge_work(1 + (name.bytes().len() / BYTE_CHUNK) as u64)?;
                    if let Some(suffix) = name.bytes().strip_prefix(b"BASH_ALIAS_") {
                        out.try_push(bytes_in(suffix, &self.live)?)?;
                    }
                }
                Ok(())
            }
            b"builtin" | b"helptopic" => {
                for feat in COVERAGE_FEATURES.iter() {
                    if let Some(name) = feat.as_bytes().strip_prefix(b"bash:builtin:") {
                        self.compgen_push_charged(out, name)?;
                    }
                }
                Ok(())
            }
            b"command" => self.compgen_command_set(st, out),
            b"keyword" => self.compgen_keyword_set(out),
            b"shopt" => self.compgen_shopt_set(out),
            b"user" => {
                self.compgen_push_charged(out, b"nobody")?;
                self.compgen_push_charged(out, b"root")?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    #[inline(never)]
    fn compgen_command_set(&mut self, st: &CompgenCollect, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        self.compgen_action_set(st, b"builtin", out)?;
        for spec in self.shell.commands.iter() {
            self.compgen_push_charged(out, spec.name.as_bytes())?;
        }
        for name in self.shell.custom.borrow().iter() {
            self.compgen_push_charged(out, name.as_bytes())?;
        }
        self.compgen_action_set(st, b"alias", out)?;
        self.compgen_action_set(st, b"function", out)?;
        for name in st.path_names.iter() {
            self.compgen_push_charged(out, name)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_keyword_set(&mut self, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let mut rest = KW_TOKS;
        while let Some(kw) = nul_next(&mut rest) {
            self.compgen_push_charged(out, kw)?;
        }
        for extra in [&b"!"[..], b"[[", b"]]", b"{"] {
            self.compgen_push_charged(out, extra)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_shopt_set(&mut self, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let (eff, stubs) = self.shopt_name_tables();
        for table in [eff, stubs] {
            let mut rest = table;
            while let Some(name) = nul_next(&mut rest) {
                if name != b"globskipdots" {
                    self.compgen_push_charged(out, name)?;
                }
            }
        }
        self.compgen_push_charged(out, b"assoc_expand_once")?;
        Ok(())
    }

    /// Synchronous generators: `-o` dirnames, `-o` default, then actions in appearance order.
    #[inline(never)]
    fn compgen_generate(&mut self, st: &mut CompgenCollect) -> Result<(), Fail> {
        let mut set = KVec::new_in(&self.live);
        if st.opt_dirnames {
            self.compgen_listing_set(st, true, &mut set)?;
            self.compgen_emit_set(st, &mut set)?;
            set.clear();
        }
        if st.opt_default {
            self.compgen_listing_set(st, false, &mut set)?;
            self.compgen_emit_set(st, &mut set)?;
            set.clear();
        }
        let actions = core::mem::replace(&mut st.actions, KVec::new_in(&self.live));
        for action in actions.iter() {
            self.compgen_action_set(st, action, &mut set)?;
            self.compgen_emit_set(st, &mut set)?;
            set.clear();
        }
        drop(set);
        self.compgen_wordlist_pieces(st)
    }

    /// Split on Unicode IFS characters, then split each token at brace alternatives.
    #[inline(never)]
    fn compgen_wordlist_pieces(&mut self, st: &mut CompgenCollect) -> Result<(), Fail> {
        let Some(list) = st.wordlist.take() else { return Ok(()) };
        // The reference splits on UTF-16 code units: an astral IFS character delimits by each
        // surrogate half, so a piece may carry one lone half (encoded with the sentinel lead by `push_lone_surrogate`).
        let ifs_len = match self.env.get(b"IFS") {
            Some(v) => v.value.len(),
            None => 3,
        };
        self.charge_work(1 + (ifs_len / BYTE_CHUNK) as u64)?;
        let ifs = match self.env.get(b"IFS") {
            Some(v) => bytes_in(v.value.as_slice(), &self.live)?,
            None => bytes_in(b" \t\n", &self.live)?,
        };
        // Delimiter units: a stack array for the common tiny IFS, a bitmap past eight units
        // (the `Delimiters::load` shape, so no new owned-type drop instantiation appears).
        let mut small = [0u16; 8];
        let mut small_len = 0usize;
        let mut bits = KBytes::new_in(&self.live);
        {
            let mut add = |u: u16| -> Result<(), Fail> {
                if !bits.is_empty() {
                    bits[(u >> 3) as usize] |= 1 << (u & 7);
                    return Ok(());
                }
                if small[..small_len].contains(&u) {
                    return Ok(());
                }
                if let Some(slot) = small.get_mut(small_len) {
                    *slot = u;
                    small_len += 1;
                    return Ok(());
                }
                bits = KBytes::with_capacity_in(0x10000 / 8, &self.live)?;
                bits.try_resize(0x10000 / 8, 0)?;
                for &s in &small {
                    bits[(s >> 3) as usize] |= 1 << (s & 7);
                }
                bits[(u >> 3) as usize] |= 1 << (u & 7);
                Ok(())
            };
            let mut at = 0usize;
            while at < ifs.len() {
                let (cp, w) = decode_scalar(&ifs, at);
                at += w;
                if (0x1_0000..0x11_0000).contains(&cp) {
                    let v = cp - 0x1_0000;
                    add((0xD800 + (v >> 10)) as u16)?;
                    add((0xDC00 + (v & 0x3FF)) as u16)?;
                } else {
                    add((cp & 0xFFFF) as u16)?;
                }
            }
        }
        let is_delim = |u: u16| {
            if bits.is_empty() {
                small[..small_len].contains(&u)
            } else {
                bits[(u >> 3) as usize] & (1 << (u & 7)) != 0
            }
        };
        self.charge_work(1 + (list.len() / BYTE_CHUNK) as u64)?;
        let mut toks = KVec::new_in(&self.live);
        let mut cur = KBytes::new_in(&self.live);
        // Snapshot-pinned: `IFS` characters inside a substitution do not split (`$(echo a b)` is
        // one token); quote characters do not group. Track `$(`, `${`, `$((` and backticks.
        let mut stack: KVec<u8> = KVec::new_in(&self.live);
        let mut i = 0usize;
        while i < list.len() {
            let b = list[i];
            if b == b'\\' && i + 1 < list.len() {
                // An escape covers one code unit: the low half of an astral scalar may still split.
                let (cp, w) = decode_scalar(&list, i + 1);
                let astral = (0x1_0000..0x11_0000).contains(&cp);
                let lo_splits = astral && stack.is_empty() && is_delim((0xDC00 + ((cp - 0x1_0000) & 0x3FF)) as u16);
                cur.try_push(b)?;
                if lo_splits {
                    push_lone_surrogate(&mut cur, (0xD800 + ((cp - 0x1_0000) >> 10)) as u16)?;
                    self.compgen_flush_tok(&mut toks, &mut cur)?;
                } else {
                    cur.try_extend_from_slice(&list[i + 1..i + 1 + w])?;
                }
                i += 1 + w;
                continue;
            }
            if b == b'$' && list.get(i + 1) == Some(&b'(') {
                cur.try_push(b)?;
                cur.try_push(b'(')?;
                stack.try_push(b')')?;
                i += 2;
                if list.get(i) == Some(&b'(') {
                    cur.try_push(b'(')?;
                    stack.try_push(b')')?;
                    i += 1;
                }
                continue;
            }
            if b == b'$' && list.get(i + 1) == Some(&b'{') {
                cur.try_push(b)?;
                cur.try_push(b'{')?;
                stack.try_push(b'}')?;
                i += 2;
                continue;
            }
            if b == b'`' {
                if stack.last() == Some(&b'`') {
                    stack.pop();
                } else {
                    stack.try_push(b'`')?;
                }
                cur.try_push(b)?;
                i += 1;
                continue;
            }
            if stack.last() == Some(&b) {
                stack.pop();
                cur.try_push(b)?;
                i += 1;
                continue;
            }
            let (ch, width) = decode_scalar(&list, i);
            if stack.is_empty() && (0x1_0000..0x11_0000).contains(&ch) {
                let v = ch - 0x1_0000;
                let hi = (0xD800 + (v >> 10)) as u16;
                let lo = (0xDC00 + (v & 0x3FF)) as u16;
                match (is_delim(hi), is_delim(lo)) {
                    (false, false) => cur.try_extend_from_slice(&list[i..i + width])?,
                    (true, true) => {
                        if !cur.is_empty() {
                            self.compgen_flush_tok(&mut toks, &mut cur)?;
                        }
                    }
                    (true, false) => {
                        if !cur.is_empty() {
                            self.compgen_flush_tok(&mut toks, &mut cur)?;
                        }
                        push_lone_surrogate(&mut cur, lo)?;
                    }
                    (false, true) => {
                        push_lone_surrogate(&mut cur, hi)?;
                        self.compgen_flush_tok(&mut toks, &mut cur)?;
                    }
                }
            } else if stack.is_empty() && is_delim((ch & 0xFFFF) as u16) {
                if !cur.is_empty() {
                    self.compgen_flush_tok(&mut toks, &mut cur)?;
                }
            } else {
                cur.try_extend_from_slice(&list[i..i + width])?;
            }
            i += width;
        }
        if !cur.is_empty() {
            toks.try_push(cur)?;
        }
        let mut pieces = KVec::new_in(&self.live);
        for tok in toks.iter() {
            self.compgen_brace_expand(tok, &mut pieces)?;
        }
        st.pieces = pieces;
        st.pieces_on = true;
        Ok(())
    }

    /// First expandable brace group: matching close brace, at least one top-level comma.
    #[inline(never)]
    fn compgen_brace_group(&self, s: &[u8], commas: &mut KVec<usize>) -> Result<Option<(usize, usize)>, Fail> {
        self.charge_work(1 + (s.len() / BYTE_CHUNK) as u64)?;
        let mut i = 0usize;
        while i < s.len() {
            match s[i] {
                b'\\' => i += 2,
                b'{' => {
                    let mut depth = 1usize;
                    commas.clear();
                    let mut j = i + 1;
                    let mut charged_to = j;
                    while j < s.len() {
                        if j >= charged_to {
                            self.charge_work(1)?;
                            charged_to = j + BYTE_CHUNK;
                        }
                        match s[j] {
                            b'\\' => j += 1,
                            b'{' => depth += 1,
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    if !commas.is_empty() {
                                        return Ok(Some((i, j)));
                                    }
                                    break;
                                }
                            }
                            b',' if depth == 1 => {
                                commas.try_push(j)?;
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
        Ok(None)
    }

    #[inline(never)]
    fn compgen_brace_expand(&mut self, tok: &[u8], out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let mut work = KVec::new_in(&self.live);
        let mut commas = KVec::new_in(&self.live);
        self.charge_work(1 + (tok.len() / BYTE_CHUNK) as u64)?;
        work.try_push(bytes_in(tok, &self.live)?)?;
        while let Some(piece) = work.pop() {
            let Some((open, close)) = self.compgen_brace_group(&piece, &mut commas)? else {
                out.try_push(piece)?;
                continue;
            };
            // Push right to left so nested groups are still expanded in output order.
            let mut end = close;
            for start in commas.iter().rev().copied().chain(core::iter::once(open)) {
                let prefix = if start == open { &piece[..open] } else { b"" };
                let suffix = if end == close { &piece[close + 1..] } else { b"" };
                let len = prefix.len() + (end - start - 1) + suffix.len();
                self.charge_work(1 + (len / BYTE_CHUNK) as u64)?;
                let mut alternative = KBytes::with_capacity_in(len, &self.live)?;
                alternative.try_extend_from_slice(prefix)?;
                alternative.try_extend_from_slice(&piece[start + 1..end])?;
                alternative.try_extend_from_slice(suffix)?;
                work.try_push(alternative)?;
                end = start;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_fill_saved(&mut self, c: &mut CompgenCollect) -> Result<(), Fail> {
        c.sv_cword = self.env.get(b"COMP_CWORD").cloned();
        c.sv_point = self.env.get(b"COMP_POINT").cloned();
        c.sv_line = self.env.get(b"COMP_LINE").cloned();
        c.sv_words_env = self.env.get(b"COMP_WORDS").cloned();
        c.sv_words_arr = match self.arrays.arrays.get(b"COMP_WORDS".as_slice()) {
            Some(a) => Some(a.try_clone_in(&self.live)?),
            None => None,
        };
        c.sv_reply_env = self.env.get(b"COMPREPLY").cloned();
        c.sv_reply_arr = match self.arrays.arrays.get(b"COMPREPLY".as_slice()) {
            Some(a) => Some(a.try_clone_in(&self.live)?),
            None => None,
        };
        Ok(())
    }

    #[inline(never)]
    fn compgen_setup_comp(&mut self) -> Result<(), Fail> {
        self.env.set(b"COMP_CWORD", b"-1", false)?;
        self.env.set(b"COMP_POINT", b"0", false)?;
        self.env.set(b"COMP_LINE", b"", false)?;
        for name in [&b"COMP_WORDS"[..], b"COMPREPLY"] {
            if let Some(pos) = self.env.position(name) {
                self.env.remove_at(pos);
            }
            self.arrays.arrays.remove(name);
            self.arrays.arrays.try_insert(bytes_in(name, &self.live)?, ShellArray::Indexed(KVec::new_in(&self.live)))?;
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_restore_comp(&mut self, c: &CompgenCollect) -> Result<(), Fail> {
        for (name, saved) in [
            (b"COMP_CWORD".as_slice(), &c.sv_cword),
            (b"COMP_POINT".as_slice(), &c.sv_point),
            (b"COMP_LINE".as_slice(), &c.sv_line),
            (b"COMP_WORDS".as_slice(), &c.sv_words_env),
            (b"COMPREPLY".as_slice(), &c.sv_reply_env),
        ] {
            match (self.env.position(name), saved.clone()) {
                (Some(p), Some(v)) => {
                    self.env.replace_at(p, v);
                }
                (Some(p), None) => {
                    // A scalar COMPREPLY created by the completion function after unsetting
                    // the reply array is user state, not setup state: the reference leaves it.
                    if name != b"COMPREPLY" {
                        self.env.remove_at(p);
                    }
                }
                (None, Some(v)) => {
                    self.env.insert(name, v)?;
                }
                (None, None) => {}
            }
        }
        for (name, saved_arr) in [(b"COMP_WORDS".as_slice(), &c.sv_words_arr), (b"COMPREPLY".as_slice(), &c.sv_reply_arr)] {
            let arr = match saved_arr {
                Some(a) => Some(a.try_clone_in(&self.live)?),
                None => None,
            };
            match arr {
                Some(a) => {
                    if let Some(s) = self.arrays.arrays.get_mut(name) {
                        *s = a;
                    } else {
                        self.arrays.arrays.try_insert(bytes_in(name, &self.live)?, a)?;
                    }
                }
                None => {
                    self.arrays.arrays.remove(name);
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_collect_reply(&mut self, st: &mut CompgenCollect) -> Result<(), Fail> {
        let mut vals: Option<KVec<KBytes>> = None;
        if let Some(arr) = self.arrays.arrays.get(b"COMPREPLY".as_slice()) {
            match arr {
                ShellArray::Indexed(v) if !v.is_empty() => {
                    let mut out = KVec::new_in(&self.live);
                    for (_, val) in v.iter() {
                        self.compgen_push_charged(&mut out, val)?;
                    }
                    vals = Some(out);
                }
                ShellArray::Assoc(v) => {
                    let mut out = KVec::new_in(&self.live);
                    for (_, val) in v.iter() {
                        self.compgen_push_charged(&mut out, val)?;
                    }
                    vals = Some(out);
                }
                ShellArray::Indexed(_) => {}
            }
        }
        if let Some(vals) = vals {
            for val in vals.iter() {
                self.compgen_push_cand(st, val)?;
            }
            return Ok(());
        }
        let vlen = self.env.get(b"COMPREPLY").map(|v| v.value.len());
        if let Some(vlen) = vlen {
            self.charge_work(1 + (vlen / BYTE_CHUNK) as u64)?;
            if let Some(v) = self.env.get(b"COMPREPLY").map(|v| v.value.as_slice()) {
                let val = bytes_in(v, &self.live)?;
                self.compgen_push_cand(st, &val)?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn compgen_step_of(a: Advance) -> Option<Step> {
        match a {
            Advance::Yielded => Some(Step::OutOfFuel),
            _ => None,
        }
    }

    #[inline(never)]
    pub(super) fn compgen_continue(&mut self, c: KBox<CompgenCollect>) -> Result<Option<Step>, Fail> {
        let mut c = KBox::into_inner(c);
        match c.mode {
            MODE_F => {
                if !c.discard {
                    self.compgen_collect_reply(&mut c)?;
                }
                self.compgen_restore_comp(&c)?;
                if c.discard {
                    return Ok(None);
                }
                let mut st = self.compgen_swap(&mut c)?;
                Ok(Self::compgen_step_of(self.compgen_advance(&mut st)?))
            }
            MODE_W => {
                let prog = c.prog.clone();
                let wid = c.job_word.ok_or(Fail::Unsupported("compgen: word id"))?;
                let mut slot = c.slot.take();
                let mut fields = KVec::new_in(&self.live);
                if self.compgen_piece_run(&prog, wid, &mut slot, &mut fields)? {
                    for f in fields.iter() {
                        if c.word.as_ref().is_none_or(|w| f.starts_with(w)) {
                            self.compgen_push_cand(&mut c, f)?;
                        }
                    }
                    c.piece_idx += 1;
                    let mut st = self.compgen_swap(&mut c)?;
                    return Ok(Self::compgen_step_of(self.compgen_advance(&mut st)?));
                }
                c.slot = slot;
                Ok(Self::compgen_step_of(self.compgen_suspend_w(c)?))
            }
            MODE_C => {
                if c.has_fd1 {
                    self.fds.std[1] = core::mem::replace(&mut c.saved_fd1, FdEntry::Stdout);
                }
                let pipe = if c.pipe < self.vm.pipes.len() {
                    self.vm.pipes.remove(c.pipe)
                } else {
                    KChunks::new_in(&self.live)
                };
                let mut data = KBytes::new_in(&self.live);
                for chunk in pipe.chunks() {
                    self.charge_work(1 + (chunk.len() / BYTE_CHUNK) as u64)?;
                    data.try_extend_from_slice(chunk)?;
                }
                let mut start = 0usize;
                for i in 0..data.len() {
                    if data[i] == b'\n' {
                        let line = bytes_in(&data[start..i], &self.live)?;
                        self.compgen_push_cand(&mut c, &line)?;
                        start = i + 1;
                    }
                }
                if start < data.len() {
                    let line = bytes_in(&data[start..], &self.live)?;
                    self.compgen_push_cand(&mut c, &line)?;
                }
                if c.discard {
                    self.compgen_finish(&mut c, true)?;
                    return Ok(None);
                }
                let mut st = self.compgen_swap(&mut c)?;
                Ok(Self::compgen_step_of(self.compgen_advance(&mut st)?))
            }
            _ => Ok(None),
        }
    }
}
fn compgen_listing_needed(st: &CompgenCollect) -> bool {
    st.opt_default
        || st.opt_dirnames
        || st.actions.iter().any(|a| matches!(a.as_slice(), b"file" | b"directory"))
}

impl CompgenCollect {
    fn store(&mut self, fiber: &mut Fiber, kind: u8, res: Result<VfsReply, crate::fs::Code>) -> Result<(), Fail> {
        if kind == 0 {
            self.main_entries = match res {
                Ok(VfsReply::Entries(list)) => list,
                _ => KVec::new_in(&fiber.live),
            };
            self.main_done = true;
            return Ok(());
        }
        self.path_idx += 1;
        if let Ok(VfsReply::EntriesPlus(list)) = res {
            for (name, stat) in list.iter() {
                fiber.charge_work(1)?;
                if stat.kind == Kind::File && stat.mode & 0o111 != 0 {
                    fiber.charge_work((name.len() / BYTE_CHUNK) as u64)?;
                    self.path_names.try_push(bytes_in(name, &fiber.live)?)?;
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
                if !self.main_done && compgen_listing_needed(self) {
                    // Charge the whole operand before scanning it, and scan it once.
                    let word_len = self.word.as_ref().map_or(0, |w| w.len());
                    ctx.fiber.charge_work(1 + (word_len / BYTE_CHUNK) as u64)?;
                    let slash = self.word.as_ref().and_then(|w| w.iter().rposition(|&b| b == b'/'));
                    let display: KBytes = match (self.word.as_ref(), slash) {
                        (Some(w), Some(i)) => bytes_in(&w[..=i], &ctx.fiber.live)?,
                        _ => bytes_in(b".", &ctx.fiber.live)?,
                    };
                    let access = VfsAccess::read_dir(ctx, &display, false)?;
                    self.probe = Some((0, access));
                    continue;
                }
                if self.path_idx < self.path_dirs.len() {
                    ctx.fiber.charge_work(1 + (self.path_dirs[self.path_idx].len() / BYTE_CHUNK) as u64)?;
                    let dir = bytes_in(&self.path_dirs[self.path_idx], &ctx.fiber.live)?;
                    let access = VfsAccess::read_dir(ctx, &dir, true)?;
                    self.probe = Some((1, access));
                    continue;
                }
            }
            break;
        }
        ctx.fiber.compgen_generate(self)?;
        match ctx.fiber.compgen_advance(self)? {
            Advance::Finished(code) => Ok(CmdPoll::Done(code)),
            _ => Ok(CmdPoll::Done(0)),
        }
    }
}
impl CmdFrame for CompgenCollect {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        self.step(ctx, outcome)
    }
}

#[cfg(test)]
#[path = "compgen_tests.rs"]
mod tests;

// Declared last so that no shipped source line moves.
#[cfg(feature = "bc2")]
impl Fiber {
    fn bc_compgen_f(&mut self, st: &mut CompgenCollect, fname: KBytes) -> Result<bool, Fail> {
        let Some(body) = self.bc_fn(&fname) else { return Ok(false); };
        let word2 = match st.word.as_ref() {
            Some(w) => bytes_in(w, &self.live)?,
            None => bytes_in(b"", &self.live)?,
        };
        let mut collect = self.compgen_swap(st)?;
        collect.mode = MODE_F;
        self.compgen_fill_saved(&mut collect)?;
        self.compgen_setup_comp()?;
        let mut fargs = KVec::new_in(&self.live);
        self.compgen_push_copy(&mut fargs, b"compgen")?;
        fargs.try_push(word2)?;
        self.compgen_push_copy(&mut fargs, b"")?;
        self.bc_comp_start_f(body, fname, fargs, collect)?;
        Ok(true)
    }
    pub(in crate::fiber) fn bc_compgen_push(&self, out: &mut KVec<KBytes>, bytes: &[u8]) -> Result<(), Fail> { self.compgen_push_charged(out, bytes) }
    pub(in crate::fiber) fn bc_compgen_finish(&mut self, st: &mut CompgenCollect, preserve: bool) -> Result<i32, Fail> { self.compgen_finish(st, preserve) }
    pub(in crate::fiber) fn bc_compgen_advance(&mut self, st: &mut CompgenCollect) -> Result<(), Fail> { self.compgen_advance(st).map(drop) }
    pub(in crate::fiber) fn bc_compgen_restore(&mut self, c: &CompgenCollect) -> Result<(), Fail> { self.compgen_restore_comp(c) }
    pub(in crate::fiber) fn bc_compgen_reply(&mut self, st: &mut CompgenCollect) -> Result<(), Fail> { self.compgen_collect_reply(st) }
    pub(in crate::fiber) fn compgen_finish_bc_word(&mut self, st: &mut CompgenCollect, fields: &[KBytes]) -> Result<(), Fail> {
        for f in fields.iter() {
            if st.word.as_ref().is_none_or(|w| f.starts_with(w)) { self.compgen_push_cand(st, f)?; }
        }
        st.piece_idx += 1;
        Ok(())
    }
    pub(in crate::fiber) fn compgen_drain_pipe(&mut self, c: &mut CompgenCollect, idx: usize) -> Result<(), Fail> {
        let pipe = if idx < self.vm.pipes.len() { self.vm.pipes.remove(idx) } else { KChunks::new_in(&self.live) };
        let mut data = KBytes::new_in(&self.live);
        for chunk in pipe.chunks() {
            self.charge_work(1 + (chunk.len() / BYTE_CHUNK) as u64)?;
            data.try_extend_from_slice(chunk)?;
        }
        let mut start = 0usize;
        for i in 0..data.len() {
            if data[i] == b'\n' {
                let line = bytes_in(&data[start..i], &self.live)?;
                self.compgen_push_cand(c, &line)?;
                start = i + 1;
            }
        }
        if start < data.len() {
            let line = bytes_in(&data[start..], &self.live)?;
            self.compgen_push_cand(c, &line)?;
        }
        Ok(())
    }
}
