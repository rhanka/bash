//! Candidate bridge to the shared redirection services: device, host-mount and descriptor
//! redirections. A host exchange parks the opaque setup; the reply resumes it on the same PC.
use super::fdtab::FdUndo;
use super::host_read::{HostRead, HostReadKind};
use super::redir::{Fail2, RedirPolicy, RedirSetup};
use super::redir_ops::diag_msg;
use super::*;

pub(in crate::fiber) struct BcRedir(KBox<RedirSetup>);

pub(in crate::fiber) enum BcRedirStep {
    // The command keeps the undo and flags reporting a touched fd 0 and dup from fd >= 3.
    Done(FdUndo, bool, bool),
    Park(BcRedir, Step),
    // The diagnostic is written and the command's descriptors are restored.
    Abort,
}

impl Fiber {
    // Modes 0-2 and 6-9 carry a resolved path; 10-12 duplicate (`>&`, `<&`, `>&` on both streams).
    pub(in crate::fiber) fn bc_redir_op(&mut self, undo: Option<FdUndo>, mode: u32, fd: u32, target: KBytes, path: Option<KBytes>) -> Result<BcRedirStep, Fail> {
        let mut st = KBox::try_new_in(RedirSetup::new(Span::default(), RedirPolicy::Scoped, &self.fds, &self.live), &self.live).map_err(|(_, e)| e)?;
        if let Some(undo) = undo { st.undo = undo; }
        let ast = Ast::new_in(&self.live);
        let res = match path {
            None => self.apply_dup(&ast, &mut st, mode == 11, mode == 12, fd, target),
            Some(path) if mode == 2 || mode == 9 => {
                st.operand = Some(target);
                if mode == 9 { self.apply_rw_file(&ast, &mut st, path, fd) } else { self.bc_dev_in(&ast, &mut st, path, fd) }
            }
            Some(path) => {
                let (both, append) = (mode == 7 || mode == 8, mode == 1 || mode == 8);
                let noclobber = self.opts.noclobber && (mode == 0 || mode == 7);
                self.apply_out_file(&ast, &mut st, path, target, fd, both, append, noclobber)
            }
        };
        self.bc_redir_end(st, res)
    }

    fn bc_dev_in(&mut self, ast: &Ast, st: &mut RedirSetup, path: KBytes, fd: u32) -> Result<Option<bool>, Fail2> {
        if self.try_dev_input(ast, st, &path, fd)? { return Ok(Some(true)); }
        if self.shell.root.resolve_host_mount(&path).is_some() {
            self.vm.host_read = Some(HostRead::new(self, path, fd, HostReadKind::Input));
            return self.advance_redir_read(ast, st);
        }
        let data = self.read_redirect(&path, st.operand.as_deref().unwrap_or_default(), fd)?;
        self.install_input(ast, st, fd, &data, false, false)?;
        Ok(Some(true))
    }

    // Continues a parked setup with the reply the shared driver stored for it.
    pub(in crate::fiber) fn bc_redir_resume(&mut self, st: BcRedir) -> Result<BcRedirStep, Fail> {
        let (mut st, ast) = (st.0, Ast::new_in(&self.live));
        let res = if st.reading {
            st.reading = false;
            self.advance_redir_read(&ast, &mut st)
        } else if let Some((path, fd, both)) = st.checking.take() {
            let operand = st.operand.take().map_or_else(|| KBytes::new_in(&self.live), |o| o);
            if matches!(self.vm.read_reply.take().and_then(|r| r.stat), Some(Ok((false, _)))) {
                Err(diag_msg(&operand, b": cannot overwrite existing file\n", &self.live).map_or_else(Fail2::Fatal, Fail2::Message))
            } else {
                self.apply_out_file(&ast, &mut st, path, operand, fd, both, false, false)
            }
        } else if let Some((path, fd, both, append, rw)) = st.opening.take() {
            match self.vm.redirect_reply.take().unwrap_or(Ok(())) {
                Ok(()) if rw => self.install_rw(&ast, &mut st, path, KChunks::new_in(&self.live), fd, false, true).map(|()| Some(true)).map_err(Fail2::from),
                Ok(()) => self.install_output(&ast, &mut st, path, fd, both, append, true).map(|()| Some(true)).map_err(Fail2::from),
                Err(code) => Err(self.open_fail(&st, &path, if rw && code == Code::ReadOnly { Code::NotFound } else { code }, fd)),
            }
        } else {
            Err(Fail2::Fatal(Fail::Unsupported("invalid shell chunk")))
        };
        self.bc_redir_end(st, res)
    }

    fn bc_redir_end(&mut self, mut st: KBox<RedirSetup>, res: Result<Option<bool>, Fail2>) -> Result<BcRedirStep, Fail> {
        match res {
            Ok(Some(_)) => {
                if st.fd0_touched {
                    if st.undo.prior_stdin.is_none() { st.undo.prior_stdin = Some((self.fds.input, None)); }
                    self.fds.input = if st.fd0_dup { StdinMode::Dup } else { StdinMode::Descriptor };
                }
                let RedirSetup { undo, fd0_touched, fd0_dup, .. } = KBox::into_inner(st);
                Ok(BcRedirStep::Done(undo, fd0_touched, fd0_dup))
            }
            Ok(None) => {
                let Some(req) = self.vm.host_req.take() else { self.fds.restore(KBox::into_inner(st).undo); return Err(Fail::Unsupported("invalid shell chunk")) };
                let pending = if st.reading || st.checking.is_some() { Pending::RedirRead } else { Pending::Redirect };
                Ok(BcRedirStep::Park(BcRedir(st), self.host(pending, req)))
            }
            Err(Fail2::Fatal(f)) => { self.fds.restore(KBox::into_inner(st).undo); Err(f) }
            Err(Fail2::Message(msg)) => {
                let w = self.write_out(Chan::Stderr, &msg);
                self.fds.restore(KBox::into_inner(st).undo);
                w?;
                Ok(BcRedirStep::Abort)
            }
        }
    }

    // Queued host-mount writes leave one per tick before the next instruction, like the shipped frame loop.
    #[inline(never)]
    pub(in crate::fiber) fn bc_flush(&mut self) -> Result<Option<Step>, Fail> {
        while self.vm.io.has_pending_writes() {
            if self.bc_spent() { return Ok(Some(Step::OutOfFuel)); }
            let saved = (self.fuel.replace(0), self.fuel_credit.replace(1));
            let r = self.flush_host_writes();
            (self.fuel.set(saved.0), self.fuel_credit.set(saved.1));
            match r? {
                Some(Step::OutOfFuel) => self.charge_work(1)?,
                step => return Ok(step),
            }
        }
        Ok(None)
    }
}
