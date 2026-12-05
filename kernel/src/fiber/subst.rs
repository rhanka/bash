//! Command substitution (L4-3): a word evaluation suspends on `$(...)` or `` `...` ``, the
//! body runs on the VM frame stack in a subshell whose stdout is captured, and the word resumes
//! with the output. Nesting lives on the frame stack, never on the Rust stack.
use super::*;
use crate::fs::{Ok_, Op};

impl Fiber {
    /// Starts or resumes a word evaluation. `None` means it waits on a substitution: the request
    /// is in `vm.subst_req` and the evaluation is parked in `slot`.
    pub(super) fn word_job(
        &mut self,
        ast: &Ast,
        slot: &mut Option<KBox<WordEval>>,
        start: impl FnOnce(&mut Self) -> Result<WordEval, Fail>,
    ) -> Result<Option<WordEval>, Fail> {
        let mut ev = match slot.take() {
            Some(saved) => {
                let mut ev = KBox::into_inner(saved);
                let out = self.vm.subst_out.take();
                ev.feed(self, out.as_ref().map_or(b"".as_slice(), KBytes::as_slice))?;
                ev
            }
            None => start(self)?,
        };
        self.run_tasks(ast, &mut ev)?;
        if let Some((part, _)) = ev.pending {
            self.vm.subst_req = Some(part);
            *slot = Some(KBox::try_new_in(ev, &self.live).map_err(|(_, e)| e)?);
            return Ok(None);
        }
        Ok(Some(ev))
    }

    /// Runs a substitution body in a subshell whose stdout goes to a fresh pipe.
    /// `cont` counts the frames, from the top, down to the continuation of the waiting word.
    pub(super) fn start_subst(&mut self, ast: &Ast, part: WordPart, cont: usize) -> Result<(), Fail> {
        let _ = cont;
        let WordPart::CommandSubst { body, .. } = part else {
            return Err(Fail::Unsupported("process substitution: not supported"));
        };
        let cap = self.shell.lim.vals[I_SUBST_DEPTH];
        if self.vm.subst_depth >= cap {
            return Err(Fail::SubstDepth { proc: false, cap });
        }
        if let Some(word) = file_shorthand(ast, body) {
            return self.read_shorthand(ast, word);
        }
        let env = self.env.try_clone()?;
        let state = self.save_state()?;
        let end = SubstEnd { env, state, targets: self.vm.targets };
        let end = KBox::try_new_in(end, &self.live).map_err(|(_, e)| e)?;
        self.vm.targets[0] = Some(self.vm.pipes.len());
        self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
        self.vm.subst_depth += 1;
        self.vm.frames.try_push(Frame::SubstEnd(end))?;
        self.vm.frames.try_push(Frame::StmtList { list: body, index: 0, top: false, in_cond: false })?;
        Ok(())
    }

    /// Restores the parent shell and hands the captured output, without trailing newlines, to
    /// the suspended word. `$?` keeps the body's status.
    pub(super) fn end_subst(&mut self, end: KBox<SubstEnd>) -> Result<(), Fail> {
        let SubstEnd { env, state, targets } = KBox::into_inner(end);
        let pipe = self.vm.pipes.pop().expect("substitution pipe");
        self.env = env;
        self.restore_state(state);
        self.vm.targets = targets;
        self.vm.subst_depth -= 1;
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

    /// `$(<file)`: reads the file directly; a missing or unreadable file is silent, status 1.
    fn read_shorthand(&mut self, ast: &Ast, word: WordId) -> Result<(), Fail> {
        let name = self.eval_scalar(ast, Src::Word(word), false, false)?;
        self.charge_work(1 + ((self.cwd.len() + name.len()) / BYTE_CHUNK) as u64)?;
        let root = &self.shell.root;
        let path = if name.contains(&0) { Err(Code::NotFound) } else { root.resolve(&self.cwd, &name) };
        let path = path.ok().filter(|p| root.resolve_host_mount(p).is_none());
        let size = path.as_deref().and_then(|p| match root.op(Op::Stat(p)) {
            Ok(Ok_::Info(st)) if st.kind == Kind::File => Some(st.size),
            _ => None,
        });
        let (Some(path), Some(size)) = (path, size) else {
            return self.subst_done(KBytes::new_in(&self.live), 1);
        };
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
        [Redir { fd: None | Some(0), fd_var: None, op: RedirOp::In, target: RedirTarget::Word(w) }] => Some(w),
        _ => None,
    }
}
