//! Command substitution (L4-3): a word evaluation suspends on `$(...)` or `` `...` ``, the
//! body runs on the VM frame stack in a subshell whose stdout is captured, and the word resumes
//! with the output. Nesting lives on the frame stack, never on the Rust stack.
use super::super::fdtab::{FdEntry, OpenFile};
use super::*;
use super::array::I_FILE_DESC;
use crate::fs::{Ok_, Op};

pub(super) enum SubstKind {
    /// `$(...)`: the output feeds the waiting word.
    Command,
    /// `<(...)`: the output goes to `/dev/fd/<n>`; `$?` is restored.
    Input(KBytes, i32),
    /// A `>(...)` consumer: `$?` is restored alongside `FdTable`.
    Consumer(i32),
}

impl Fiber {
    /// Starts or resumes a word evaluation. `None` means it waits on a substitution: the request
    /// is in `vm.subst_req` and the evaluation is parked in `slot`.
    pub(super) fn word_job(
        &mut self,
        ast: &Ast,
        slot: &mut Option<KBox<WordEval>>,
        start: impl FnOnce(&mut Self) -> Result<WordEval, Fail>,
    ) -> Result<Option<WordEval>, Fail> {
        let ev = match slot.take() {
            Some(saved) => self.resume_word_ev(saved)?,
            None => start(self)?,
        };
        self.finish_word_ev(ast, slot, ev)
    }

    #[inline(never)]
    fn resume_word_ev(&mut self, saved: KBox<WordEval>) -> Result<WordEval, Fail> {
        let mut ev = KBox::into_inner(saved);
        let out = self.vm.subst_out.take();
        ev.feed(self, out.as_ref().map_or(b"".as_slice(), KBytes::as_slice))?;
        Ok(ev)
    }

    #[inline(never)]
    fn finish_word_ev(&mut self, ast: &Ast, slot: &mut Option<KBox<WordEval>>, mut ev: WordEval) -> Result<Option<WordEval>, Fail> {
        ev.resumable = true;
        ev.yielded = false;
        self.run_tasks(ast, &mut ev)?;
        if ev.pending.is_some() || ev.yielded {
            // Out of fuel: no request is set, so the caller yields and resumes the word.
            self.vm.subst_req = ev.pending.map(|(part, _)| part);
            *slot = Some(KBox::try_new_in(ev, &self.live).map_err(|(_, e)| e)?);
            return Ok(None);
        }
        Ok(Some(ev))
    }

    #[inline(never)]
    pub(super) fn scalar_word_job(&mut self, ast: &Ast, slot: &mut Option<KBox<WordEval>>, word: WordId, assign: bool) -> Result<Option<KBytes>, Fail> {
        let ev = match slot.take() {
            Some(saved) => self.resume_word_ev(saved)?,
            None => self.start_scalar(ast, Src::Word(word), assign, false)?,
        };
        Ok(self.finish_word_ev(ast, slot, ev)?.map(|mut done| done.take_scalar(self)))
    }

    #[inline(never)]
    pub(super) fn fields_word_job(&mut self, ast: &Ast, slot: &mut Option<KBox<WordEval>>, src: Src<'_>) -> Result<Option<WordEval>, Fail> {
        let ev = match slot.take() {
            Some(saved) => self.resume_word_ev(saved)?,
            None => self.start_fields(ast, src)?,
        };
        self.finish_word_ev(ast, slot, ev)
    }

    /// Expands an argument word into fields (with globbing); `false` means it waits on a
    /// substitution, parked in `slot`.
    pub(super) fn fields_job(&mut self, ast: &Ast, word: WordId, slot: &mut Option<KBox<WordEval>>, out: &mut KVec<KBytes>) -> Result<bool, Fail> {
        if slot.is_none() {
            self.hit("bash:expansion:word_glob")?;
            if self.splits_at_entry(ast, word) {
                self.hit("bash:expansion:word_split")?;
            }
        }
        self.fields_src_job(ast, Src::Word(word), slot, out)
    }

    /// `fields_job` over any source (array-literal element parts). Host listings are cached for
    /// one word only: a later word sees the writes made in between.
    pub(super) fn fields_src_job(&mut self, ast: &Ast, src: Src<'_>, slot: &mut Option<KBox<WordEval>>, out: &mut KVec<KBytes>) -> Result<bool, Fail> {
        if slot.is_none() {
            self.vm.glob_cache.clear();
        }
        let job = self.fields_word_job(ast, slot, src)?;
        let Some(ev) = job else { return Ok(false) };
        let (mark, len) = (self.vm.glob_ops, out.len());
        match self.finish_fields(ast, &ev.segs, out, false) {
            // The walk restarts once the listing is cached: undo this attempt.
            Err(Fail::GlobHost) => {
                self.vm.glob_ops = mark;
                out.truncate(len);
                *slot = Some(KBox::try_new_in(ev, &self.live).map_err(|(_, e)| e)?);
                Ok(false)
            }
            r => r.map(|()| true),
        }
    }

    /// Runs a substitution body in a subshell whose stdout goes to a fresh pipe.
    /// `cont` counts the frames, from the top, down to the continuation of the waiting word.
    pub(super) fn start_subst(&mut self, ast: &Ast, part: WordPart, cont: usize) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_SUBST_DEPTH];
        if self.vm.subst_depth >= cap {
            return Err(Fail::SubstDepth { proc: matches!(part, WordPart::ProcessSubst { .. }), cap });
        }
        let (body, kind) = match part {
            WordPart::CommandSubst { body, .. } => (body, SubstKind::Command),
            WordPart::ProcessSubst { body, output } => (body, SubstKind::Input(self.open_proc(body, output, cont)?, self.last_exit)),
            _ => unreachable!("not a substitution"),
        };
        if let SubstKind::Input(path, _) = &kind {
            if matches!(part, WordPart::ProcessSubst { output: true, .. }) {
                self.vm.subst_out = Some(bytes_in(path, &self.live)?);
                return Ok(());
            }
        } else if let Some(word) = file_shorthand(ast, body) {
            return self.read_shorthand(ast, word);
        }
        self.run_captured(body, kind, None)
    }

    /// Runs `body` in a subshell; its stdout goes to a fresh pipe unless it is a consumer.
    pub(super) fn run_captured(&mut self, body: Span, kind: SubstKind, input: Option<KChunks>) -> Result<(), Fail> {
        let env = self.env.try_clone()?;
        let state = self.save_state()?;
        let capture = !matches!(kind, SubstKind::Consumer(..));
        let end = SubstEnd { env, state, kind };
        let end = KBox::try_new_in(end, &self.live).map_err(|(_, e)| e)?;
        if let Some(chunks) = input {
            self.fds.stdin_descriptor = false;
            self.fds.dup_offset = None;
            self.fds.std[0] = super::fdtab::FdEntry::Input(super::fdtab::OpenFile::input_in(chunks, false, &self.live)?);
        }
        if capture {
            let idx = self.vm.pipes.len();
            self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
            self.fds.std[1] = super::fdtab::FdEntry::Pipe(idx);
            self.vm.subst_depth += 1;
        }
        self.vm.frames.try_push(Frame::SubstEnd(end))?;
        self.vm.frames.try_push(Frame::StmtList { list: body, index: 0, top: false, in_cond: false })?;
        Ok(())
    }

    /// Reserves the highest free `/dev/fd/<n>` (`63` down to `10`) and registers its cleanup,
    /// below the continuation, so it runs (and drains a `>(...)` consumer) once the command ends.
    fn open_proc(&mut self, body: Span, output: bool, cont: usize) -> Result<KBytes, Fail> {
        let cap = 54u64.min(self.shell.lim.vals[I_FILE_DESC].saturating_sub(10));
        let free = (10..=63u32).rev().find(|fd| self.vm.proc_fds & (1u64 << fd) == 0 && !self.fds.has_user(*fd));
        let Some(fd) = free.filter(|_| u64::from(self.vm.proc_fds.count_ones()) < cap) else {
            return Err(Fail::ProcSubstCap(cap));
        };
        let mut d = Diagnostic::new();
        d.push(b"/dev/fd/");
        d.push_u64(fd as u64);
        let path = bytes_in(d.bytes(), &self.live)?;
        self.vm.proc_fds |= 1u64 << fd;
        self.fd_enter();
        let _ = self.shell.root.op(Op::Mkdir { path: b"/dev/fd", recursive: true, mode: None });
        let _ = self.shell.root.op(Op::WriteFile { path: &path, data: b"", offset: None, truncate: true, mode: None, mtime_ms: None });
        let at = self.vm.frames.len().saturating_sub(cont);
        let cleanup = Frame::ProcCleanup { fd: fd as u8, path: bytes_in(&path, &self.live)?, body: output.then_some(body) };
        self.vm.frames.try_insert(at, cleanup)?;
        if output {
            let file = OpenFile::new_in(bytes_in(&path, &self.live)?, KChunks::new_in(&self.live),
                false, false, false, false, &self.live)?;
            self.fds.register_proc(fd, FdEntry::Output(file))?;
        }
        Ok(path)
    }

    /// After the command: runs a `>(...)` consumer on what was written, then unlinks the file.
    pub(super) fn proc_cleanup(&mut self, fd: u8, path: KBytes, body: Option<Span>) -> Result<(), Fail> {
        self.fds.unregister_proc(fd.into());
        let Some(body) = body else {
            let _ = self.shell.root.op(Op::Remove { path: &path, recursive: false, force: true });
            if self.vm.proc_fds == 1u64 << fd {
                // The namespace directory goes while it is still mapped.
                let _ = self.shell.root.op(Op::Remove { path: b"/dev/fd", recursive: false, force: true });
            }
            self.vm.proc_fds &= !(1u64 << fd);
            self.fd_enter();
            return Ok(());
        };
        let data = match self.shell.root.op(Op::Stat(&path)) {
            Ok(Ok_::Info(st)) => match self.shell.root.op(Op::ReadFile { path: &path, offset: 0, len: st.size.min(u32::MAX as u64) as u32 }) {
                Ok(Ok_::Data(d)) => d,
                _ => KBytes::new_in(&self.live),
            },
            _ => KBytes::new_in(&self.live),
        };
        self.charge_work(1 + (data.len() / BYTE_CHUNK) as u64)?;
        let mut input = KChunks::new_in(&self.live);
        input.try_append(&data)?;
        self.vm.frames.try_push(Frame::ProcCleanup { fd, path, body: None })?;
        self.run_captured(body, SubstKind::Consumer(self.last_exit), Some(input))
    }

    /// Restores the parent shell and hands the captured output, without trailing newlines, to
    /// the suspended word. `$?` keeps the body's status.
    pub(super) fn end_subst(&mut self, end: KBox<SubstEnd>) -> Result<(), Fail> {
        let SubstEnd { env, state, kind } = KBox::into_inner(end);
        self.env = env;
        self.restore_state(state);
        if let SubstKind::Consumer(status) = kind {
            self.last_exit = status;
            return Ok(());
        }
        // Without a pipe there is no captured output to hand back; the parent is already restored.
        let Some(pipe) = self.vm.pipes.pop() else { return Ok(()) };
        self.vm.subst_depth -= 1;
        if let SubstKind::Input(path, status) = kind {
            let mut written = 0u64;
            for chunk in pipe.chunks() {
                self.charge_work(1 + (chunk.len() / BYTE_CHUNK) as u64)?;
                let op = Op::WriteFile { path: &path, data: chunk, offset: Some(written), truncate: false, mode: None, mtime_ms: None };
                let _ = self.shell.root.op(op);
                written += chunk.len() as u64;
            }
            if let Some(fd) = path.strip_prefix(b"/dev/fd/").and_then(crate::util::parse_u64) {
                let mut input = KChunks::new_in(&self.live);
                for chunk in pipe.chunks() { input.try_append(chunk)?; }
                self.fds.register_proc(fd as u32, FdEntry::Input(OpenFile::input_in(input, false, &self.live)?))?;
            }
            self.last_exit = status;
            self.vm.subst_out = Some(path);
            return Ok(());
        }
        let mut out = KBytes::new_in(&self.live);
        out.try_reserve_exact(pipe.len() as usize)?;
        for chunk in pipe.chunks() {
            self.charge_work(1 + (chunk.len() / BYTE_CHUNK) as u64)?;
            out.try_extend_from_slice(chunk)?;
        }
        self.subst_done(out, self.last_exit)
    }

    fn subst_done(&mut self, mut out: KBytes, status: i32) -> Result<(), Fail> {
        while out.last() == Some(&b'\n') {
            out.pop();
        }
        if utf16_len(&out) > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        self.last_exit = status;
        self.vm.last_subst_exit = Some(status);
        self.vm.subst_out = Some(out);
        Ok(())
    }

    /// `$(<file)`: reads a VFS file directly; a missing or unreadable file is silent, status 1.
    fn read_shorthand(&mut self, ast: &Ast, word: WordId) -> Result<(), Fail> {
        let name = self.eval_scalar(ast, Src::Word(word), false, false)?;
        self.charge_work(1 + ((self.cwd.len() + name.len()) / BYTE_CHUNK) as u64)?;
        let root = &self.shell.root;
        let path = if name.contains(&0) { Err(Code::NotFound) } else { root.resolve(&self.cwd, &name) };
        if let Ok(path) = path.as_deref() {
            if root.resolve_host_mount(path).is_some() {
                // Read through the host: `step_shorthand` runs the standalone-Stat-first chunked protocol.
                self.vm.host_read = Some(HostRead::new(self, bytes_in(path, &self.live)?, 0, HostReadKind::Shorthand));
                return Ok(self.vm.frames.try_push(Frame::ShorthandRead)?);
            }
        }
        let path = path.ok();
        let size = path.as_deref().and_then(|p| match root.op(Op::Stat(p)) {
            Ok(Ok_::Info(st)) if st.kind == Kind::File => Some(st.size),
            _ => None,
        });
        let (Some(path), Some(size)) = (path, size) else {
            return self.subst_done(KBytes::new_in(&self.live), 1);
        };
        if size > self.shell.lim.vals[I_INPUT_BYTES] {
            return Err(Fail::Input);
        }
        if size > self.shell.lim.vals[I_STRING_LENGTH].saturating_mul(4) {
            return Err(Fail::StringLength);
        }
        self.charge_work(1 + size / BYTE_CHUNK as u64)?;
        match root.op(Op::ReadFile { path: &path, offset: 0, len: size as u32 }) {
            Ok(Ok_::Data(data)) => {
                let out = bytes_in(&data, &self.live)?;
                self.subst_done(out, 0)
            }
            _ => self.subst_done(KBytes::new_in(&self.live), 1),
        }
    }
}

impl Fiber {
    /// `$(<file)` on a host mount: runs standalone-`Stat`-first chunked read, then completes substitution.
    #[inline(never)]
    pub(super) fn step_shorthand(&mut self) -> Result<Option<Step>, Fail> {
        match self.step_host_read()? {
            HostReadStep::Pending(req) => {
                self.vm.frames.try_push(Frame::ShorthandRead)?;
                Ok(Some(self.host(Pending::RedirRead, req)))
            }
            HostReadStep::Done => {
                let hr = self.vm.host_read.take().expect("host read");
                let mut out = KBytes::with_capacity_in(hr.buf.len() as usize, &self.live)?;
                for chunk in hr.buf.chunks() {
                    out.try_extend_from_slice(chunk)?;
                }
                self.subst_done(out, 0).map(|()| None)
            }
            HostReadStep::Err(_) => {
                self.vm.host_read = None;
                self.subst_done(KBytes::new_in(&self.live), 1).map(|()| None)
            }
        }
    }
}

/// The target of `$(<file)`: one statement, one pipeline, one bare `<` redirection.
fn file_shorthand(ast: &Ast, body: Span) -> Option<WordId> {
    let [stmt] = &ast.stmt_lists[body.range()] else { return None };
    let stmt = ast.stmts[stmt.0 as usize];
    let pipe = (stmt.pipelines.len() == 1 && !stmt.background).then(|| ast.pipelines[stmt.pipelines.start as usize])?;
    let [cmd] = &ast.cmd_lists[pipe.commands.range()] else { return None };
    let Command::Simple(s) = ast.commands[cmd.0 as usize] else { return None };
    if pipe.negated || pipe.timed || s.name.is_some() || !s.args.is_empty() || !s.assigns.is_empty() {
        return None;
    }
    match ast.redirs[s.redirs.range()] {
        [Redir { fd: None | Some(0), fd_var: None, op: RedirOp::In, target: RedirTarget::Word(w), .. }] => Some(w),
        _ => None,
    }
}
