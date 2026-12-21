//! Runtime parsing and `ProgEnd` frames for `eval` and `source`/`.` (L5-6, §4.3, §5.9).
use super::array::I_SOURCE_DEPTH;
use super::expand::number;
use super::*;

pub(super) struct SavedSourceParams {
    pub(super) prior_params: KVec<KBytes>,
    pub(super) prior_tail: KVec<KBytes>,
}

pub(super) enum ProgKind {
    Eval,
    Script,
    Source { prior_source: Option<KRc<KBytes>>, saved_pos: Option<SavedSourceParams> },
    Trap { flags: u8, saved_exit: i32 },
}

pub(super) struct ProgEnd {
    pub(super) prior: KRc<Program>,
    pub(super) kind: ProgKind,
}

fn is_blank_bytes(bytes: &[u8]) -> bool {
    if bytes.is_ascii() { bytes.iter().all(|&b| matches!(b, b'\t'..=b'\r' | b' ')) } else { Fiber::is_blank_unicode(bytes) }
}

impl Fiber {
    /// `eval [arg ...]` (§5.9.1, §5.9.3): validates options, caps, depth and parses onto `Vm.frames`.
    #[inline(never)]
    pub(super) fn exec_eval(&mut self, args: &[KBytes]) -> Result<Flow, Fail> {
        let mut start = 0usize;
        if let Some(first) = args.first() {
            if first.as_slice() == b"--" {
                start = 1;
            } else if first.len() >= 2 && first.first() == Some(&b'-') {
                self.diag(&[b"eval: ", first.get(..2).unwrap_or(b"-?"), b": invalid option"], 2)?;
                self.write_out(Chan::Stderr, b"eval: usage: eval [arg ...]\n")?;
                return Ok(Flow::Next);
            }
        }
        let ops = args.get(start..).unwrap_or(&[]);
        if ops.is_empty() { self.last_exit = 0; return Ok(Flow::Next); }
        let (mut total, mut all_blank) = (0u64, true);
        for (i, a) in ops.iter().enumerate() {
            if i > 0 { total = total.checked_add(1).ok_or(Fail::StringLength)?; }
            total = total.checked_add(a.len() as u64).ok_or(Fail::StringLength)?;
            if all_blank && !is_blank_bytes(a) { all_blank = false; }
        }
        let index = self.program_byte_limit(true);
        if total > self.shell.lim.vals[index] { return Err(self.program_limit(b"eval", index)); }
        if all_blank { self.last_exit = 0; return Ok(Flow::Next); }
        let cap = self.shell.lim.vals[I_SOURCE_DEPTH];
        if self.vm.source_depth >= cap { return Err(Fail::EvalDepth { trap: false, cap }); }
        let cap_usize = usize::try_from(total).map_err(|_| Fail::StringLength)?;
        let mut joined = KBytes::with_capacity_in(cap_usize, &self.live)?;
        for (i, a) in ops.iter().enumerate() {
            if i > 0 { joined.try_push(b' ')?; }
            joined.try_extend_from_slice(a)?;
        }
        self.parse_and_enter(joined, b"eval", None, None)?;
        Ok(Flow::Next)
    }

    pub(super) fn program_byte_limit(&self, script: bool) -> usize {
        let lim = self.shell.lim.vals;
        let index = if lim[I_STRING_LENGTH] <= lim[I_SOURCE_BYTES] { I_STRING_LENGTH } else { I_SOURCE_BYTES };
        if !script && lim[I_INPUT_BYTES] < lim[index] { I_INPUT_BYTES } else { index }
    }

    pub(super) fn program_limit(&self, name: &[u8], index: usize) -> Fail {
        if index == I_INPUT_BYTES { return Fail::Input; }
        match bytes_in(name, &self.scratch) {
            Ok(name) => Fail::ProgramLimit { name, index },
            Err(error) => Fail::Mem(error),
        }
    }

    #[inline(never)]
    pub(super) fn enter_child_program(
        &mut self, data: KBytes, label: &[u8], invoked: KBytes, args: KVec<KBytes>,
    ) -> Result<(), Fail> {
        let mut env = Env::new_in(&self.live);
        for (name, value) in self.env.iter().filter(|(_, v)| v.exported) {
            env.insert_shared(name, value.clone())?;
        }
        let level = env.get(b"SHLVL").map_or(0, |value| parse_int(&value.value));
        env.set(b"SHLVL", number(level.saturating_add(1)).bytes(), true)?;
        env.set(b"PWD", &self.cwd, true)?;
        env.set(b"0", &invoked, false)?;
        let source = KRc::try_new_in(invoked, &self.live).map_err(|(_, e)| e)?;
        self.vm.frames.try_reserve(1)?;
        let state = self.save_state()?;
        self.charge_work(self.comp_cost())?;
        let mut comps = KVec::new_in(&self.live);
        let mut comp_default = KBytes::new_in(&self.live);
        self.save_comps(&mut comps, &mut comp_default)?;
        let parent = SubshellEnd { env: core::mem::replace(&mut self.env, env), state, comps, comp_default, parent_in_loop: false };
        let end = ScriptEnd {
            parent,
            source: self.vm.cur_source.replace(source),
            call_depth: core::mem::take(&mut self.vm.call_depth),
            source_frames: core::mem::take(&mut self.vm.source_frames),
            source_tail: core::mem::replace(&mut self.vm.source_tail, KVec::new_in(&self.live)),
        };
        let end = KBox::try_new_in(end, &self.live).map_err(|(state, error)| {
            self.restore_script_state(state);
            error
        })?;
        self.vm.frames.try_push(Frame::ScriptEnd(end))?;
        self.vm.source_depth += 1;
        self.arrays = ArrayStore::new_in(&self.live);
        self.opts = ShellOpts { posix: self.env.get(b"POSIXLY_CORRECT").is_some(), ..ShellOpts::default() };
        self.shopt = ShoptOpts::default();
        self.vm.comps = KVec::new_in(&self.live);
        self.vm.comp_default = KBytes::new_in(&self.live);
        self.vm.functions = KMap::new_in(&self.live);
        self.traps = Traps::new_in(&self.live);
        self.last_arg = None;
        self.params = args;
        self.last_exit = 0;
        self.sync_positional_env(0, true)?;
        self.sync_bashopts()?;
        self.sync_shellopts()?;
        self.update_status()?;
        self.parse_and_enter(data, label, None, None)
    }

    pub(super) fn restore_script(&mut self, frame: KBox<ScriptEnd>) {
        self.vm.source_depth = self.vm.source_depth.saturating_sub(1);
        self.restore_script_state(KBox::into_inner(frame));
    }

    fn restore_script_state(&mut self, state: ScriptEnd) {
        self.env = state.parent.env;
        self.vm.comps = state.parent.comps;
        self.vm.comp_default = state.parent.comp_default;
        self.vm.cur_source = state.source;
        self.vm.call_depth = state.call_depth;
        self.vm.source_frames = state.source_frames;
        self.vm.source_tail = state.source_tail;
        self.restore_state(state.parent.state);
    }

    /// Pre-charges work, normalizes, parses on L5-5's explicit-stack parser, and pushes `ProgEnd`.
    #[inline]
    pub(in super::super) fn parse_and_enter(
        &mut self, source: KBytes, label: &[u8], source_name: Option<KBytes>, extra_args: Option<KVec<KBytes>>,
    ) -> Result<(), Fail> {
        self.parse_and_enter_kind(source, label, source_name, extra_args, 0, 0)
    }

    #[inline(never)]
    pub(super) fn parse_and_enter_kind(
        &mut self, mut source: KBytes, label: &[u8], source_name: Option<KBytes>,
        extra_args: Option<KVec<KBytes>>, trap_flags: u8, trap_exit: i32,
    ) -> Result<(), Fail> {
        let nested_script = trap_flags == u8::MAX;
        let err_code = if nested_script { 2 } else { 1 };
        self.charge_work(1 + (source.len() as u64) / (BYTE_CHUNK as u64))?;
        if is_blank_bytes(&source) { self.last_exit = 0; return Ok(()); }
        let fast = source.is_ascii()
            && !source.contains(&b'\n')
            && source.first().is_some_and(|&b| !matches!(b, b'\t'..=b'\r' | b' '));
        if !fast { source = syntax::normalize(&source, &self.live)?; }
        let units = utf16_len(&source);
        if units > 1_000_000 {
            let n = number(units as i64);
            return self.diag(&[label, b": Parse error at 1:1: Input too large: ", n.bytes(), b" bytes exceeds limit of 1000000"], 2);
        } #[cfg(feature = "bc2")] { return self.bc_parse_and_enter_kind(&source, label, nested_script, err_code); } #[cfg(not(feature = "bc2"))] {
        let max_hd = limits::index_of("maxHeredocSize").and_then(|i| self.shell.lim.vals.get(i).copied()).unwrap_or(u64::MAX);
        let (work_cell, work_cap) = (self.work.clone(), self.shell.lim.vals[I_WORK_UNITS]);
        let mut charge = |u: u64| -> Result<(), ()> {
            let next = work_cell.get().checked_add(u).ok_or(())?;
            if next > work_cap { return Err(()); }
            work_cell.set(next);
            Ok(())
        };
        let ast = match Ast::parse(&source, max_hd, &self.live, &mut charge) {
            Ok(ast) => ast,
            Err(syntax::Error::Memory(e)) => return Err(Fail::Mem(e)),
            Err(syntax::Error::Work) => return Err(Fail::Work),
            Err(syntax::Error::Lexer { line, message }) => {
                if nested_script {
                    let l = number(i64::from(line));
                    return self.diag(&[b"line ", l.bytes(), b": ", &message], 2);
                }
                return Err(Fail::LexerFatal { line, msg: message });
            }
            Err(syntax::Error::Parser { line, col, message }) => {
                let (l, c) = (number(i64::from(line)), number(i64::from(col)));
                return self.diag(&[label, b": Parse error at ", l.bytes(), b":", c.bytes(), b": ", &message], err_code);
            }
        };
        if ast.root.is_empty() { self.last_exit = 0; return Ok(()); }
        let root = ast.root;
        let src_rc = source_name.map(|n| KRc::try_new_in(n, &self.live).map_err(|(_, e)| Fail::Mem(e))).transpose()?;
        let prog_source = src_rc.clone().or_else(|| if nested_script { None } else { self.vm.cur_source.clone() });
        let prog = KRc::try_new_in(Program { source, ast, source_name: prog_source }, &self.live).map_err(|(_, e)| Fail::Mem(e))?;
        self.vm.frames.try_reserve(2)?;
        let prior = self.vm.cur.clone().ok_or(Fail::Mem(MemError::Ceiling))?;
        let script = matches!(self.vm.frames.last(), Some(Frame::ScriptEnd(_)));
        let kind = if trap_flags != 0 && !nested_script {
            ProgKind::Trap { flags: trap_flags, saved_exit: trap_exit }
        } else if let Some(source) = src_rc {
            let saved_pos = match extra_args {
                Some(args) if !args.is_empty() => Some(self.enter_source_params(args)?),
                _ => None,
            };
            let prior_source = self.vm.cur_source.replace(source);
            self.vm.source_frames += 1;
            ProgKind::Source { prior_source, saved_pos }
        } else if script { ProgKind::Script } else { ProgKind::Eval };
        let pe = KBox::try_new_in(ProgEnd { prior, kind }, &self.live).map_err(|(frame, error)| {
            if let ProgKind::Source { prior_source, saved_pos } = frame.kind {
                let _ = reserve_scope(|| self.leave_source(prior_source, saved_pos));
            }
            Fail::Mem(error)
        })?;
        let in_cond = trap_flags == 0 && self.cur_in_cond();
        self.switch_program(prog);
        if !matches!(pe.kind, ProgKind::Script) { self.vm.source_depth += 1; }
        self.vm.frames.try_push(Frame::ProgEnd(pe))?;
        self.vm.frames.try_push(Frame::StmtList { list: root, index: 0, top: nested_script, in_cond })?;
        Ok(()) }
    }

    #[inline(never)]
    pub(super) fn end_program(&mut self, frame: KBox<ProgEnd>, check_budget: bool) -> Result<(), Fail> {
        let ProgEnd { prior, kind } = KBox::into_inner(frame);
        self.switch_program(prior);
        if !matches!(kind, ProgKind::Script) { self.vm.source_depth = self.vm.source_depth.saturating_sub(1); }
        match kind {
            ProgKind::Eval | ProgKind::Script => {}
            ProgKind::Source { prior_source, saved_pos } => {
                let res = self.leave_source(prior_source, saved_pos);
                if check_budget { res?; }
            }
            ProgKind::Trap { flags, saved_exit } => {
                let f = if check_budget { flags } else { flags | trap_exec::TRAP_UNWIND };
                let res = self.finish_trap_prog(f, saved_exit);
                if check_budget { res?; }
            }
        }
        Ok(())
    }

    fn leave_source(&mut self, prior_source: Option<KRc<KBytes>>, saved_pos: Option<SavedSourceParams>) -> Result<(), Fail> {
        self.vm.source_frames = self.vm.source_frames.saturating_sub(1);
        self.vm.cur_source = prior_source;
        match saved_pos {
            Some(saved) => self.exit_source_params(saved),
            None => Ok(()),
        }
    }
}

#[cfg(feature = "bc2")]
impl Fiber {
    fn bc_parse_and_enter_kind(&mut self, source: &[u8], label: &[u8], nested_script: bool, err_code: i32) -> Result<(), Fail> {
        let (live, shell) = (self.live.clone(), self.shell.clone());
        let cwd = bytes_in(&self.cwd, &live)?;
        match super::super::bc2::bc_parse_check(source, &live, &shell, &cwd, &mut |u| self.charge_work(u))? {
            super::super::bc2::ParseCheck::Blank => { self.last_exit = 0; Ok(()) }
            super::super::bc2::ParseCheck::Lexer { line, msg } => {
                if nested_script { let l = number(i64::from(line)); self.diag(&[b"line ", l.bytes(), b": ", msg], 2) }
                else { Err(Fail::LexerFatal { line, msg: bytes_in(msg, &live)? }) }
            }
            super::super::bc2::ParseCheck::Parser { line, col, msg } => {
                let (l, c) = (number(i64::from(line)), number(i64::from(col)));
                self.diag(&[label, b": Parse error at ", l.bytes(), b":", c.bytes(), b": ", &msg], err_code)
            }
            super::super::bc2::ParseCheck::Ok | super::super::bc2::ParseCheck::Unsupported => {
                Err(Fail::Unsupported("bc2: parse_and_enter"))
            }
        }
    }
}
