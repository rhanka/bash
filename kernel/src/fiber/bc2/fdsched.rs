//! Shared FD scheduling for the candidate engine: resumable host-write flushing,
//! host-mount redirection open/read, descriptor dup/move/close and LIFO FD unwinds.
use super::*;
use crate::fiber::fdtab::{FdEntry, FdUndo, OpenFile, StdinMode};
use crate::fs::Code;
use crate::util::{bytes_in, parse_u64};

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

    fn bc_close_fd(&mut self, fd: u32) -> Result<(), Fail> {
        let undo = self.vm.bc.run.undo.get_or_insert_with(|| FdUndo::new_in(&self.live, None));
        self.fds.close(fd, false, undo)?;
        if fd == 0 {
            if undo.prior_stdin.is_none() { undo.prior_stdin = Some((self.fds.input, None)); }
            (self.fds.input, self.vm.bc.run.fd0, self.vm.bc.run.fd0_dup) = (StdinMode::Descriptor, true, false);
        }
        Ok(())
    }

    pub(super) fn bc_redirect_dup(&mut self, fd: u32, is_in: bool, target: &[u8]) -> Result<Option<Step>, Fail> {
        if target == b"-" { self.bc_close_fd(fd)?; return Ok(None); }
        let (digits, is_move) = match target.strip_suffix(b"-") { Some(d) if !d.is_empty() => (d, true), _ => (target, false) };
        let src = parse_u64(digits).filter(|&v| v < u32::MAX as u64).map(|v| v as u32);
        let entry = src.and_then(|s| self.fds.get(s).cloned()).filter(|e| if is_in { e.is_readable() } else { e.is_writable() });
        let (Some(src), Some(entry)) = (src, entry) else {
            let mut out = bytes_in(b"bash: ", &self.live)?;
            out.try_extend_from_slice(digits)?; out.try_extend_from_slice(b": Bad file descriptor\n")?;
            let w = self.write_out(Chan::Stderr, &out); self.bc_restore_fds(); w?;
            (self.vm.bc.run.abort, self.vm.bc.run.redir_err) = (true, true);
            return Ok(None);
        };
        self.fds.check_cap(fd, is_move && src >= 3 && src != fd, false, self.shell.lim.vals[array::I_FILE_DESC])?;
        if fd == 0 && src == 0 && self.fds.grouped() { return Ok(None); }
        self.bc_install_fd_dup(fd, entry, fd == 0 && src >= 3)?;
        if is_move && src != fd { self.bc_close_fd(src)?; }
        Ok(None)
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

    pub(super) fn bc_compound_stdin_mode(&mut self) {
        if !self.vm.bc.run.fd0 { return; }
        let saved = match &self.fds.std[0] { FdEntry::Input(f) if self.vm.bc.run.fd0_dup => Some(f.group_pos.replace(f.pos.get())), _ => None };
        if let Some(Some((_, cur))) = self.vm.bc.run.undo.as_mut().map(|u| &mut u.prior_stdin) { *cur = saved; }
        self.fds.input = if saved.is_some() { StdinMode::Group } else { StdinMode::Stream };
    }

    pub(super) fn bc_pop_cundo(&mut self, to: usize) {
        while self.vm.bc.run.cundo.len() > to { if let Some(Some(u)) = self.vm.bc.run.cundo.pop() { self.fds.restore(u); } }
    }
}
