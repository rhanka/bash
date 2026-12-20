//! `compgen` hooks for `bc2`: function lookup, `-F` call frames, `-C` child chunks,
//! and `-W` word expansions with substitutions. Reuses `vm::compgen` services.
use super::*;
use crate::fiber::fdtab::FdEntry;
use crate::util::bytes_in;

pub(super) enum CompReq {
    Func { body: u32, name: KBytes, args: KVec<KBytes>, collect: KBox<vm::CompgenCollect> },
    Cmd { cmd: KBytes, collect: KBox<vm::CompgenCollect> },
    Word { text: KBytes, collect: KBox<vm::CompgenCollect> },
}

pub(super) struct CompSaved {
    pool: Pool, front: compile::Front, checking: Option<Check>, chunk: Option<Chunk>,
    fns: KVec<(u32, u32, u32)>, fn_spans: KVec<(u32, u32, u32)>, run: dispatch::Run,
    collect: KBox<vm::CompgenCollect>, pipe: Option<(usize, FdEntry)>,
    pub(super) word_mode: bool, noglob: bool, line: u32,
}

impl Fiber {
    pub(in crate::fiber) fn bc_compgen_fns(&mut self, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let mut names = KVec::new_in(&self.live);
        let m = &self.vm.bc;
        for &(a, b, _) in m.fns.iter() {
            if let Some(n) = m.pool.slice(a as usize, b as usize) { names.try_push(bytes_in(n, &self.live)?)?; }
        }
        for n in names.iter() { self.compgen_push_charged(out, n)?; }
        Ok(())
    }

    pub(in crate::fiber) fn bc_comp_start_f(
        &mut self, body: u32, name: KBytes, args: KVec<KBytes>, collect: vm::CompgenCollect,
    ) -> Result<(), Fail> {
        let collect = KBox::try_new_in(collect, &self.live).map_err(|(_, e)| e)?;
        self.vm.bc.comp_req = Some(CompReq::Func { body, name, args, collect });
        Ok(())
    }

    pub(in crate::fiber) fn bc_comp_start_c(&mut self, cmd: KBytes, collect: vm::CompgenCollect) -> Result<(), Fail> {
        let collect = KBox::try_new_in(collect, &self.live).map_err(|(_, e)| e)?;
        self.vm.bc.comp_req = Some(CompReq::Cmd { cmd, collect });
        Ok(())
    }

    pub(in crate::fiber) fn bc_comp_start_w(&mut self, text: KBytes, collect: vm::CompgenCollect) -> Result<(), Fail> {
        let _ = self.vm.subst_req.take();
        let collect = KBox::try_new_in(collect, &self.live).map_err(|(_, e)| e)?;
        self.vm.bc.comp_req = Some(CompReq::Word { text, collect });
        Ok(())
    }

    pub(super) fn bc_comp_dispatch(&mut self) -> Result<bool, Fail> {
        let Some(req) = self.vm.bc.comp_req.take() else { return Ok(false); };
        match req {
            CompReq::Func { body, name, args, collect } => {
                let last = self.vm.bc.run.take_last();
                if let Err(e) = self.bc_enter(body, &name, args, last) {
                    let _ = self.compgen_restore_comp(&collect);
                    return Err(e);
                }
                self.vm.bc.run.set_call_comp(collect);
            }
            CompReq::Cmd { cmd, collect } => {
                let idx = self.vm.pipes.len();
                self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
                let saved_fd1 = core::mem::replace(&mut self.fds.std[1], FdEntry::Pipe(idx));
                self.bc_push_comp_child(cmd, collect, Some((idx, saved_fd1)), false)?;
            }
            CompReq::Word { text, collect } => self.bc_push_comp_child(text, collect, None, true)?,
        }
        Ok(true)
    }

    fn bc_push_comp_child(
        &mut self, src: KBytes, collect: KBox<vm::CompgenCollect>, pipe: Option<(usize, FdEntry)>, word_mode: bool,
    ) -> Result<(), Fail> {
        let (live, noglob, line) = (&self.live, self.opts.noglob, self.current_line);
        if word_mode { self.opts.noglob = true; }
        let mut pool = Pool::new(live);
        pool.src = src;
        let mut front = compile::Front::new(live);
        if word_mode { front.word_only = 1; }
        let mut run = dispatch::Run::new(live);
        if word_mode { run.set_comp_word_flags(); }
        let m = &mut self.vm.bc;
        let saved = CompSaved {
            pool: core::mem::replace(&mut m.pool, pool),
            front: core::mem::replace(&mut m.front, front),
            checking: m.checking.take(), chunk: m.chunk.take(),
            fns: core::mem::replace(&mut m.fns, KVec::new_in(live)),
            fn_spans: core::mem::replace(&mut m.fn_spans, KVec::new_in(live)),
            run: core::mem::replace(&mut m.run, run),
            collect, pipe, word_mode, noglob, line,
        };
        m.writing = Some(Emitter::new(live));
        m.comp_stack.try_push(saved)?;
        Ok(())
    }

    pub(super) fn bc_comp_resume(&mut self, mut c: KBox<vm::CompgenCollect>) -> Result<(), Fail> {
        self.compgen_collect_reply(&mut c)?;
        self.compgen_restore_comp(&c)?;
        self.compgen_advance(&mut c)?;
        Ok(())
    }

    pub(super) fn bc_comp_unwind(&mut self, c: &vm::CompgenCollect) { let _ = self.compgen_restore_comp(c); }

    pub(super) fn bc_comp_drop_child(&mut self) -> bool {
        let Some(saved) = self.vm.bc.comp_stack.pop() else { return false; };
        let CompSaved { pool, front, checking, chunk, fns, fn_spans, run, mut collect, pipe, noglob, line, .. } = saved;
        let m = &mut self.vm.bc;
        (m.pool, m.front, m.checking, m.chunk, m.fns, m.fn_spans, m.run) = (pool, front, checking, chunk, fns, fn_spans, run);
        (self.opts.noglob, self.current_line) = (noglob, line);
        if let Some((idx, saved_fd1)) = pipe {
            self.vm.bc.comp_exit = true;
            self.fds.std[1] = saved_fd1;
            if self.compgen_drain_pipe(&mut collect, idx).is_ok() { let _ = self.compgen_finish(&mut collect, true); }
        }
        let _ = self.compgen_restore_comp(&collect);
        true
    }

    pub(super) fn bc_comp_finish_child(&mut self, word_done: bool) -> Result<(), Fail> {
        let Some(saved) = self.vm.bc.comp_stack.pop() else { return Ok(()); };
        let CompSaved { pool, front, checking, chunk, fns, fn_spans, run, mut collect, pipe, word_mode, noglob, line } = saved;
        let m = &mut self.vm.bc;
        let child_vals = if word_done && word_mode { m.run.take_values(&self.live) } else { KVec::new_in(&self.live) };
        (m.pool, m.front, m.checking, m.chunk, m.fns, m.fn_spans, m.run) = (pool, front, checking, chunk, fns, fn_spans, run);
        (self.opts.noglob, self.current_line) = (noglob, line);
        if let Some((idx, saved_fd1)) = pipe {
            self.fds.std[1] = saved_fd1;
            self.compgen_drain_pipe(&mut collect, idx)?;
        } else if word_mode {
            self.compgen_finish_bc_word(&mut collect, &child_vals)?;
        }
        self.compgen_advance(&mut collect)?;
        Ok(())
    }

    pub(super) fn bc_comp_in_word(&self) -> bool { self.vm.bc.comp_stack.last().is_some_and(|s| s.word_mode) }
}
