//! Shared FD scheduling for the candidate engine: resumable host-write flushing,
//! host-mount redirection open/read, descriptor dup/move/close and LIFO FD unwinds.
use super::*;
use crate::fiber::fdtab::{FdEntry, FdUndo, OpenFile, StdinMode};
use crate::fs::Code;
use crate::util::bytes_in;

pub(super) enum RedirWait {
    HostOpen { path: KBytes, target: KBytes, fd: u32, append: bool },
    HostRead { target: KBytes },
}

impl Fiber {
    // Flushes queued host-mount writes one request per poll, yielding on slice credit.
    #[inline(never)]
    pub(super) fn bc_flush_host_writes(&mut self) -> Result<Option<Step>, Fail> {
        if let Some((path, is_err)) = self.vm.io.host_write_inflight.take() {
            if let Err(code) = self.vm.redirect_reply.take().unwrap_or(Ok(())) { self.bc_host_write_err(&path, is_err, code)?; }
        }
        while self.vm.io.host_write_idx < self.vm.io.host_writes.len() {
            if !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
            let idx = self.vm.io.host_write_idx;
            self.vm.io.host_write_idx += 1;
            let Some(e) = self.vm.io.host_writes.get(idx) else { break };
            let (path, offset, data, is_err) = (bytes_in(&e.out.path, &self.scratch)?, e.offset, bytes_in(&e.data, &self.scratch)?, e.is_err);
            match io::write_redirect(self, &path, &data, offset, false) {
                Ok(Some(req)) => { self.vm.io.host_write_inflight = Some((bytes_in(&path, &self.live)?, is_err)); return Ok(Some(self.host(Pending::Redirect, req))); }
                Ok(None) => {}
                Err(code) => self.bc_host_write_err(&path, is_err, code)?,
            }
        }
        self.vm.io.host_writes.clear(); self.vm.io.host_write_idx = 0;
        if matches!(self.vm.io.active_cmd, fdio::ActiveCmd::None) { self.vm.io.stderr_write_err = false; }
        Ok(None)
    }

    fn bc_host_write_err(&mut self, path: &[u8], is_err: bool, code: Code) -> Result<(), Fail> {
        if is_err { self.vm.io.stderr_write_err = true; if self.last_exit == 0 { self.last_exit = 1; } return Ok(()); }
        if self.vm.io.stderr_write_err { self.last_exit = 1; return Ok(()); }
        self.redirect_error(path, code)
    }
    pub(super) fn bc_redirect_host_open(&mut self, path: KBytes, target: KBytes, fd: u32, append: bool) -> Result<Option<Step>, Fail> {
        match io::write_redirect(self, &path, b"", (!append && fd >= 3).then_some(0), !append) {
            Ok(Some(req)) => { self.vm.bc.run.rwait = Some(KBox::try_new_in(RedirWait::HostOpen { path, target, fd, append }, &self.live).map_err(|(_, e)| e)?); Ok(Some(self.host(Pending::Redirect, req))) }
            Ok(None) => { self.bc_install_host_out(path, fd, append)?; Ok(None) }
            Err(code) => self.bc_open_fail(&target, code, fd),
        }
    }
    fn bc_install_host_out(&mut self, path: KBytes, fd: u32, append: bool) -> Result<(), Fail> {
        let explicit = self.fds.mark_shared_output(&path);
        self.bc_install_fd_dup(fd, FdEntry::Output(OpenFile::new_in(path, KChunks::new_in(&self.live), append, true, explicit, false, &self.live)?), false)
    }
    pub(super) fn bc_redirect_host_read(&mut self, path: KBytes, target: KBytes, fd: u32) -> Result<Option<Step>, Fail> {
        self.bc_start_host_read(path, fd); self.bc_advance_host_read(target)
    }
    fn bc_advance_host_read(&mut self, target: KBytes) -> Result<Option<Step>, Fail> {
        match self.bc_step_host_read()? {
            vm::BcHostRead::Pending(req) => { self.vm.bc.run.rwait = Some(KBox::try_new_in(RedirWait::HostRead { target }, &self.live).map_err(|(_, e)| e)?); Ok(Some(self.host(Pending::RedirRead, req))) }
            vm::BcHostRead::Done(fd, buf) => { self.bc_install_fd_dup(fd, FdEntry::Input(OpenFile::input_in(buf, false, &self.live)?), false)?; Ok(None) }
            vm::BcHostRead::Err(fd, code) => self.bc_open_fail(&target, if code == Code::IsDirectory { Code::NotFound } else { code }, fd),
        }
    }
    pub(super) fn bc_resume_redir_wait(&mut self, wait: KBox<RedirWait>) -> Result<Option<Step>, Fail> {
        match KBox::into_inner(wait) {
            RedirWait::HostOpen { path, target, fd, append } => match self.vm.redirect_reply.take().unwrap_or(Ok(())) {
                Ok(()) => { self.bc_install_host_out(path, fd, append)?; Ok(None) }
                Err(code) => self.bc_open_fail(&target, code, fd),
            },
            RedirWait::HostRead { target } => self.bc_advance_host_read(target),
        }
    }

    pub(super) fn bc_install_fd_dup(&mut self, fd: u32, entry: FdEntry, dup: bool) -> Result<(), Fail> {
        let undo = self.vm.bc.run.undo.get_or_insert_with(|| FdUndo::new_in(&self.live, None));
        self.fds.set(fd, entry, false, undo)?;
        if fd == 0 {
            if undo.prior_stdin.is_none() { undo.prior_stdin = Some((self.fds.input, None)); }
            self.fds.input = if dup { StdinMode::Dup } else { StdinMode::Descriptor };
            (self.vm.bc.run.fd0, self.vm.bc.run.fd0_dup) = (true, dup);
        }
        Ok(())
    }

    pub(super) fn bc_pop_cundo(&mut self, to: usize) {
        while self.vm.bc.run.cundo.len() > to { if let Some(Some(u)) = self.vm.bc.run.cundo.pop() { self.fds.restore(u); } }
    }
}
