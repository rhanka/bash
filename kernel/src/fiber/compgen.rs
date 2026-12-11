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

/// Continuation payload for `-F`, `-C` and suspended `-W` word jobs (spec 3.2 rule 8).
/// The `sv_*` fields hold the saved `COMP_*`/`COMPREPLY` slots for `-F` (inlined for size).
pub(super) struct CompgenCollect {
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
        let mut frame = st;
        let poll = frame.step(&mut CmdCtx { fiber: self, xpg_echo: false }, None)?;
        Ok(match poll {
            CmdPoll::Done(code) => { self.last_exit = code; Flow::Next }
            CmdPoll::Yield | CmdPoll::Host(_) => {
                self.active = Some(crate::cmd::dyn_frame(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?));
                match poll { CmdPoll::Host(req) => Flow::Host(Pending::Kernel, req), _ => Flow::Yield }
            }
        })
    }

    fn compgen_path_dirs(&mut self, st: &mut CompgenCollect) -> Result<(), Fail> {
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

    /// Parses one `-W` piece as a single word; `None` asks the caller for the literal fallback.
    #[inline(never)]
    fn compgen_ast_parse(&mut self, text: &[u8]) -> Result<Ast, super::super::syntax::Error> {
        let max_hd = limits::index_of("maxHeredocSize").and_then(|i| self.shell.lim.vals.get(i).copied()).unwrap_or(u64::MAX);
        let (work_cell, work_cap) = (self.work.clone(), self.shell.lim.vals[I_WORK_UNITS]);
        let mut charge = |u: u64| -> Result<(), ()> {
            let next = work_cell.get().checked_add(u).ok_or(())?;
            if next > work_cap { return Err(()); }
            work_cell.set(next);
            Ok(())
        };
        Ast::parse(text, max_hd, &self.live, &mut charge)
    }

    fn compgen_parse_piece(&mut self, text: &[u8]) -> Result<Option<(KRc<Program>, WordId)>, Fail> {
        let ast = match self.compgen_ast_parse(text) {
            Ok(a) => a,
            Err(super::super::syntax::Error::Memory(e)) => return Err(Fail::Mem(e)),
            Err(super::super::syntax::Error::Work) => return Err(Fail::Work),
            Err(_) => return Ok(None),
        };
        let [first] = &ast.stmt_lists[ast.root.range()] else { return Ok(None) };
        let stmt = ast.stmts[first.0 as usize];
        let [pipe] = &ast.pipelines[stmt.pipelines.range()] else { return Ok(None) };
        let [cmd] = &ast.cmd_lists[pipe.commands.range()] else { return Ok(None) };
        let Command::Simple(s) = ast.commands[cmd.0 as usize] else { return Ok(None) };
        // The piece is one word: reject multi-word scripts, assignments and redirections.
        let words = &ast.word_lists[s.args.range()];
        if !s.assigns.is_empty() || !s.redirs.is_empty() || words.len() > 1 || (s.name.is_some() && !words.is_empty()) {
            return Ok(None);
        }
        let Some(wid) = s.name.or_else(|| words.first().copied()) else {
            return Ok(None);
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
            Ok(Some(ev)) => match self.finish_fields(&prog.ast, &ev.segs, out, false) {
                Ok(()) => Ok(true),
                Err(f) => Err(f),
            },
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
        let pe = KBox::try_new_in(ProgEnd { prior, kind: ProgKind::Eval }, &self.live).map_err(|(_, e)| e)?;
        self.vm.frames.try_push(Frame::ProgEnd(pe))?;
        self.start_subst(&prog.ast, part, 1)?;
        Ok(Advance::Pushed)
    }

    #[inline(never)]
    fn compgen_advance(&mut self, st: &mut CompgenCollect) -> Result<Advance, Fail> {
        if st.pieces_on {
            loop {
                let Some(raw) = st.pieces.get(st.piece_idx).map(|p| p.as_slice()) else { break };
                let piece = bytes_in(raw, &self.live)?;
                self.charge_work(1 + (piece.len() / BYTE_CHUNK) as u64)?;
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
                let mut collect = core::mem::replace(st, CompgenCollect::new(&self.live)?);
                collect.mode = MODE_W;
                collect.prog = prog;
                collect.job_word = Some(wid);
                collect.slot = slot;
                return self.compgen_suspend_w(collect);
            }
        }
        if !st.f_done {
            st.f_done = true;
            if let Some(fname) = st.func.as_ref().map(|f| bytes_in(f, &self.live)).transpose()? {
                if self.vm.functions.get(&fname).is_some() {
                    let word2 = match st.word.as_ref() {
                        Some(w) => bytes_in(w, &self.live)?,
                        None => bytes_in(b"", &self.live)?,
                    };
                    let saved = self.compgen_save_comp()?;
                    self.compgen_setup_comp()?;
                    let taken = core::mem::replace(st, CompgenState::new(&self.live));
                    self.vm.frames.try_push(Frame::CompgenCollect(KBox::try_new_in(
                        CompgenCollect { discard: false, mode: MODE_F, state: taken, saved: Some(saved), pipe: 0, saved_fd1: None, prog: None, word: None, slot: None },
                        &self.live,
                    ).map_err(|(_, e)| e)?))?;
                    let mut fargs = KVec::new_in(&self.live);
                    fargs.try_push(bytes_in(b"compgen", &self.live)?)?;
                    fargs.try_push(word2)?;
                    fargs.try_push(bytes_in(b"", &self.live)?)?;
                    let mut last = KBytes::new_in(&self.live);
                    self.try_call_function(&fname, &mut fargs, &mut last)?;
                    return Ok(Advance::Pushed);
                }
            }
        }
        if !st.c_done {
            st.c_done = true;
            if let Some(cmd) = st.cmd.as_ref().map(|c| bytes_in(c, &self.live)).transpose()? {
                match self.compgen_parse_check(&cmd)? {
                    Some((line, col, msg)) => {
                        self.write_out(Chan::Stderr, b"compgen: -C: Parse error at ")?;
                        self.write_out(Chan::Stderr, super::super::expand::number(line).bytes())?;
                        self.write_out(Chan::Stderr, b":")?;
                        self.write_out(Chan::Stderr, super::super::expand::number(col).bytes())?;
                        self.write_out(Chan::Stderr, b": ")?;
                        self.write_out(Chan::Stderr, &msg)?;
                        self.write_out(Chan::Stderr, b"\n")?;
                        st.force_exit = Some(2);
                    }
                    None => {
                        let idx = self.vm.pipes.len();
                        self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
                        let saved_fd1 = core::mem::replace(&mut self.fds.std[1], FdEntry::Pipe(idx));
                        let taken = core::mem::replace(st, CompgenState::new(&self.live));
                        self.vm.frames.try_push(Frame::CompgenCollect(KBox::try_new_in(
                            CompgenCollect { discard: false, mode: MODE_C, state: taken, saved: None, pipe: idx, saved_fd1: Some(saved_fd1), prog: None, word: None, slot: None },
                            &self.live,
                        ).map_err(|(_, e)| e)?))?;
                        self.parse_and_enter(cmd, b"compgen", None, None)?;
                        return Ok(Advance::Pushed);
                    }
                }
            }
        }
        Ok(Advance::Finished(self.compgen_finish(st, false)?))
    }

    /// One sorted action set: sort bytewise, dedup, prefix-filter, append.
    #[inline(never)]
    fn compgen_emit_set(&mut self, st: &mut CompgenState, set: &mut KVec<KBytes>) -> Result<(), Fail> {
        self.compgen_charge_sort(set.len())?;
        set.as_mut_slice().sort_unstable();
        let mut i = 1usize;
        while i < set.len() {
            if set.as_slice()[i] == set.as_slice()[i - 1] {
                set.remove(i);
            } else {
                i += 1;
            }
        }
        for cand in set.iter() {
            if st.word.as_ref().is_some_and(|w| !cand.starts_with(w)) {
                continue;
            }
            self.compgen_push_cand(st, cand)?;
        }
        Ok(())
    }

    /// The shared file listing set of the current `word` (`dirpart + name`, base prefix).
    #[inline(never)]
    fn compgen_listing_set(&mut self, st: &CompgenState, dirs_only: bool, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let Some(entries) = st.main_entries.as_ref() else { return Ok(()) };
        let (dirpart, base): (&[u8], &[u8]) = match st.word.as_ref() {
            Some(w) => match w.iter().rposition(|&b| b == b'/') {
                Some(i) => (&w[..=i], &w[i + 1..]),
                None => (b"", w.as_slice()),
            },
            None => (b"", b""),
        };
        for (name, kind) in entries.iter() {
            self.charge_work(1)?;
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
    fn compgen_action_set(&mut self, st: &CompgenState, action: &[u8], out: &mut KVec<KBytes>) -> Result<(), Fail> {
        match action {
            b"file" => self.compgen_listing_set(st, false, out),
            b"directory" => self.compgen_listing_set(st, true, out),
            b"variable" => {
                for (name, _) in self.env.iter() {
                    self.charge_work(1 + (name.bytes().len() / BYTE_CHUNK) as u64)?;
                    out.try_push(bytes_in(name.bytes(), &self.live)?)?;
                }
                for name in self.arrays.arrays.keys() {
                    out.try_push(bytes_in(name, &self.live)?)?;
                }
                if self.arrays.pipestatus.is_some() || self.arrays.arrays.keys().any(|k| k.as_slice() == b"PIPESTATUS") {
                    out.try_push(bytes_in(b"PIPESTATUS", &self.live)?)?;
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
            b"function" => {
                for name in self.vm.functions.keys() {
                    out.try_push(bytes_in(name, &self.live)?)?;
                }
                Ok(())
            }
            b"alias" => {
                for (name, _) in self.env.iter() {
                    self.charge_work(1)?;
                    if let Some(suffix) = name.bytes().strip_prefix(b"BASH_ALIAS_") {
                        out.try_push(bytes_in(suffix, &self.live)?)?;
                    }
                }
                Ok(())
            }
            b"builtin" | b"helptopic" => {
                for feat in COVERAGE_FEATURES.iter() {
                    if let Some(name) = feat.as_bytes().strip_prefix(b"bash:builtin:") {
                        out.try_push(bytes_in(name, &self.live)?)?;
                    }
                }
                Ok(())
            }
            b"command" => {
                self.compgen_action_set(st, b"builtin", out)?;
                for spec in self.shell.commands.iter() {
                    out.try_push(bytes_in(spec.name.as_bytes(), &self.live)?)?;
                }
                for name in self.shell.custom.borrow().iter() {
                    out.try_push(bytes_in(name.as_bytes(), &self.live)?)?;
                }
                self.compgen_action_set(st, b"alias", out)?;
                self.compgen_action_set(st, b"function", out)?;
                for name in st.path_names.iter() {
                    out.try_push(bytes_in(name, &self.live)?)?;
                }
                Ok(())
            }
            b"keyword" => {
                let mut rest = KW_TOKS;
                while let Some(kw) = nul_next(&mut rest) {
                    out.try_push(bytes_in(kw, &self.live)?)?;
                }
                for extra in [&b"!"[..], b"[[", b"]]", b"{"] {
                    out.try_push(bytes_in(extra, &self.live)?)?;
                }
                Ok(())
            }
            b"shopt" => {
                let (eff, stubs) = self.shopt_name_tables();
                for table in [eff, stubs] {
                    let mut rest = table;
                    while let Some(name) = nul_next(&mut rest) {
                        if name != b"globskipdots" {
                            out.try_push(bytes_in(name, &self.live)?)?;
                        }
                    }
                }
                out.try_push(bytes_in(b"assoc_expand_once", &self.live)?)?;
                Ok(())
            }
            b"user" => {
                out.try_push(bytes_in(b"nobody", &self.live)?)?;
                out.try_push(bytes_in(b"root", &self.live)?)?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Synchronous generators: `-o` dirnames, `-o` default, then actions in appearance order.
    #[inline(never)]
    fn compgen_generate(&mut self, st: &mut CompgenState) -> Result<(), Fail> {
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

    /// `-W` steps 1-2 (snapshot-pinned): split the raw list on every current `IFS` byte
    /// (backslash escapes the next byte; empty tokens dropped), then brace-comma splitting.
    #[inline(never)]
    fn compgen_wordlist_pieces(&mut self, st: &mut CompgenState) -> Result<(), Fail> {
        let Some(list) = st.wordlist.take() else { return Ok(()) };
        let ifs: KBytes = match self.env.get(b"IFS") {
            Some(v) => bytes_in(&v.value, &self.live)?,
            None => bytes_in(b" \t\n", &self.live)?,
        };
        let mut toks = KVec::new_in(&self.live);
        let mut cur = KBytes::new_in(&self.live);
        // Snapshot-pinned: `IFS` bytes inside a substitution do not split (`$(echo a b)` is
        // one token); quote characters do not group. Track `$(`, `${`, `$((` and backticks.
        let mut stack: KVec<u8> = KVec::new_in(&self.live);
        let mut i = 0usize;
        while i < list.len() {
            let b = list[i];
            if b == b'\\' && i + 1 < list.len() {
                cur.try_push(b)?;
                cur.try_push(list[i + 1])?;
                i += 2;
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
            if stack.is_empty() && ifs.contains(&b) {
                if !cur.is_empty() {
                    toks.try_push(core::mem::replace(&mut cur, KBytes::new_in(&self.live)))?;
                }
                i += 1;
                continue;
            }
            cur.try_push(b)?;
            i += 1;
        }
        if !cur.is_empty() {
            toks.try_push(cur)?;
        }
        let mut pieces = KVec::new_in(&self.live);
        for tok in toks.iter() {
            self.charge_work(1 + (tok.len() / BYTE_CHUNK) as u64)?;
            self.compgen_brace_expand(tok, &mut pieces)?;
        }
        st.pieces = Some(pieces);
        Ok(())
    }

    /// First expandable brace group: matching close brace, at least one top-level comma.
    #[inline(never)]
    fn compgen_brace_group(&mut self, s: &[u8]) -> Result<Option<(usize, usize, KVec<usize>)>, Fail> {
        let mut i = 0usize;
        while i < s.len() {
            match s[i] {
                b'\\' => i += 2,
                b'{' => {
                    let mut depth = 1usize;
                    let mut commas = KVec::new_in(&self.live);
                    let mut j = i + 1;
                    let mut close = None;
                    while j < s.len() {
                        match s[j] {
                            b'\\' => j += 1,
                            b'{' => depth += 1,
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    close = Some(j);
                                    break;
                                }
                            }
                            b',' if depth == 1 => commas.try_push(j)?,
                            _ => {}
                        }
                        j += 1;
                    }
                    if let Some(c) = close {
                        if !commas.is_empty() {
                            return Ok(Some((i, c, commas)));
                        }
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
        work.try_push(bytes_in(tok, &self.live)?)?;
        let mut idx = 0usize;
        while idx < work.len() {
            let piece = bytes_in(&work[idx], &self.live)?;
            let Some((open, close, commas)) = self.compgen_brace_group(&piece)? else {
                idx += 1;
                continue;
            };
            let mut repl = KVec::new_in(&self.live);
            let mut prev = open + 1;
            for (n, &c) in commas.iter().enumerate() {
                let mut p = KBytes::new_in(&self.live);
                if n == 0 {
                    p.try_extend_from_slice(&piece[..open])?;
                }
                p.try_extend_from_slice(&piece[prev..c])?;
                repl.try_push(p)?;
                prev = c + 1;
            }
            let mut last = KBytes::new_in(&self.live);
            last.try_extend_from_slice(&piece[prev..close])?;
            last.try_extend_from_slice(&piece[close + 1..])?;
            repl.try_push(last)?;
            work.remove(idx);
            for (j, p) in repl.iter().enumerate() {
                work.try_insert(idx + j, bytes_in(p, &self.live)?)?;
            }
        }
        for p in work.iter() {
            out.try_push(bytes_in(p, &self.live)?)?;
        }
        Ok(())
    }

    /// Pre-parses `-C` text so its diagnostics keep the reference `compgen: -C:` shape.
    #[inline(never)]
    fn compgen_parse_check(&mut self, text: &[u8]) -> Result<Option<(i64, i64, KBytes)>, Fail> {
        let max_hd = limits::index_of("maxHeredocSize").and_then(|i| self.shell.lim.vals.get(i).copied()).unwrap_or(u64::MAX);
        let (work_cell, work_cap) = (self.work.clone(), self.shell.lim.vals[I_WORK_UNITS]);
        let mut charge = |u: u64| -> Result<(), ()> {
            let next = work_cell.get().checked_add(u).ok_or(())?;
            if next > work_cap { return Err(()); }
            work_cell.set(next);
            Ok(())
        };
        match Ast::parse(text, max_hd, &self.live, &mut charge) {
            Ok(_) => Ok(None),
            Err(super::super::syntax::Error::Memory(e)) => Err(Fail::Mem(e)),
            Err(super::super::syntax::Error::Work) => Err(Fail::Work),
            Err(super::super::syntax::Error::Lexer { line, message }) => Ok(Some((i64::from(line), 1, bytes_in(&message, &self.live)?))),
            Err(super::super::syntax::Error::Parser { line, col, message }) => {
                Ok(Some((i64::from(line), i64::from(col), bytes_in(&message, &self.live)?)))
            }
        }
    }

    #[inline(never)]
    fn compgen_save_comp(&mut self) -> Result<SavedComp, Fail> {
        let arr = |this: &Self, name: &[u8]| -> Result<Option<ShellArray>, Fail> {
            match this.arrays.arrays.get(name) {
                Some(a) => Ok(Some(a.try_clone_in(&this.live)?)),
                None => Ok(None),
            }
        };
        Ok(SavedComp {
            cword: self.env.get(b"COMP_CWORD").cloned(),
            point: self.env.get(b"COMP_POINT").cloned(),
            line: self.env.get(b"COMP_LINE").cloned(),
            words_env: self.env.get(b"COMP_WORDS").cloned(),
            words_arr: arr(self, b"COMP_WORDS")?,
            reply_env: self.env.get(b"COMPREPLY").cloned(),
            reply_arr: arr(self, b"COMPREPLY")?,
        })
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
    fn compgen_restore_comp(&mut self, saved: SavedComp) -> Result<(), Fail> {
        for (name, val) in [
            (&b"COMP_CWORD"[..], saved.cword),
            (b"COMP_POINT", saved.point),
            (b"COMP_LINE", saved.line),
            (b"COMP_WORDS", saved.words_env),
            (b"COMPREPLY", saved.reply_env),
        ] {
            match (self.env.position(name), val) {
                (Some(p), Some(v)) => {
                    self.env.replace_at(p, v);
                }
                (Some(p), None) => {
                    self.env.remove_at(p);
                }
                (None, Some(v)) => {
                    self.env.insert(name, v)?;
                }
                (None, None) => {}
            }
        }
        for (name, arr) in [(b"COMP_WORDS".as_slice(), saved.words_arr), (b"COMPREPLY".as_slice(), saved.reply_arr)] {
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
    fn compgen_collect_reply(&mut self, st: &mut CompgenState) -> Result<(), Fail> {
        let mut vals: Option<KVec<KBytes>> = None;
        if let Some(arr) = self.arrays.arrays.get(b"COMPREPLY".as_slice()) {
            match arr {
                ShellArray::Indexed(v) if !v.is_empty() => {
                    let mut out = KVec::new_in(&self.live);
                    for (_, val) in v.iter() {
                        out.try_push(bytes_in(val, &self.live)?)?;
                    }
                    vals = Some(out);
                }
                ShellArray::Assoc(v) => {
                    let mut out = KVec::new_in(&self.live);
                    for (_, val) in v.iter() {
                        out.try_push(bytes_in(val, &self.live)?)?;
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
        if let Some(v) = self.env.get(b"COMPREPLY").map(|v| v.value.as_slice()) {
            let val = bytes_in(v, &self.live)?;
            self.compgen_push_cand(st, &val)?;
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
                    self.compgen_collect_reply(&mut c.state)?;
                }
                if let Some(saved) = c.saved.take() {
                    self.compgen_restore_comp(saved)?;
                }
                if c.discard {
                    return Ok(None);
                }
                let mut st = core::mem::replace(&mut c.state, CompgenState::new(&self.live));
                Ok(Self::compgen_step_of(self.compgen_advance(&mut st)?))
            }
            MODE_W => {
                let prog = c.prog.clone().ok_or(Fail::Unsupported("compgen: word program"))?;
                let wid = c.word.ok_or(Fail::Unsupported("compgen: word id"))?;
                let mut slot = c.slot.take();
                let mut fields = KVec::new_in(&self.live);
                if self.compgen_piece_run(&prog, wid, &mut slot, &mut fields)? {
                    for f in fields.iter() {
                        if c.state.word.as_ref().is_none_or(|w| f.starts_with(w)) {
                            self.compgen_push_cand(&mut c.state, f)?;
                        }
                    }
                    c.state.piece_idx += 1;
                    let mut st = core::mem::replace(&mut c.state, CompgenState::new(&self.live));
                    return Ok(Self::compgen_step_of(self.compgen_advance(&mut st)?));
                }
                c.slot = slot;
                Ok(Self::compgen_step_of(self.compgen_suspend_w(c)?))
            }
            MODE_C => {
                if let Some(fd) = c.saved_fd1.take() {
                    self.fds.std[1] = fd;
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
                        self.compgen_push_cand(&mut c.state, &line)?;
                        start = i + 1;
                    }
                }
                if start < data.len() {
                    let line = bytes_in(&data[start..], &self.live)?;
                    self.compgen_push_cand(&mut c.state, &line)?;
                }
                if c.discard {
                    self.compgen_finish(&mut c.state, true)?;
                    return Ok(None);
                }
                let mut st = core::mem::replace(&mut c.state, CompgenState::new(&self.live));
                Ok(Self::compgen_step_of(self.compgen_advance(&mut st)?))
            }
            _ => Ok(None),
        }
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
