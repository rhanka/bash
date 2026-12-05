//! Command substitution (L4-3): a word evaluation suspends on `$(...)` or `` `...` ``, the
//! body runs on the VM frame stack in a subshell whose stdout is captured, and the word resumes
//! with the output. Nesting lives on the frame stack, never on the Rust stack.
use super::*;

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
    pub(super) fn start_subst(&mut self, ast: &Ast, part: WordPart) -> Result<(), Fail> {
        let WordPart::CommandSubst { body, .. } = part else {
            return Err(Fail::Unsupported("process substitution: not supported"));
        };
        let cap = self.shell.lim.vals[I_SUBST_DEPTH];
        if self.vm.subst_depth >= cap {
            return Err(Fail::SubstDepth { proc: false, cap });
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

}
