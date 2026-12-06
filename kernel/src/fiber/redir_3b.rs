//! L5-3b redirection extensions: `{var}` fd variable binding, `<>` `ReadWrite`, and host-read dispatch.
use super::fdtab::{FdEntry, OpenFile};
use super::host_read::{HostRead, HostReadKind, HostReadStep};
use super::redir::{open_error, Fail2, RedirSetup};
use super::redir_ops::diag_msg;
use super::*;
use crate::fs::Op;

impl Fiber {
    #[inline(never)]
    pub(super) fn open_fail(&self, st: &RedirSetup, path: &[u8], code: Code, fd: u32) -> Fail2 {
        match open_error(st.operand.as_deref().unwrap_or(path), code, fd, &self.live) {
            Ok(msg) => Fail2::Message(msg),
            Err(f) => Fail2::Fatal(f),
        }
    }

    pub(super) fn fail_fd_var_readonly(&mut self, st: RedirSetup, var: KBytes) -> Result<Option<Step>, Fail> {
        if self.vm.frames.iter().any(|f| matches!(f, Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_))) {
            let w = self.diag(&[&var, b": readonly variable"], 1);
            self.restore_redir_setup(st);
            w?;
            self.unwind_scope_exit()?;
            return Ok(None);
        }
        self.restore_redir_setup(st);
        Err(Fail::Readonly(var))
    }

    pub(super) fn check_fd_var_writable(&self, name: &[u8]) -> Result<(), Fail> {
        if self.is_readonly(name) { return Err(Fail::Readonly(bytes_in(name, &self.live)?)); }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn resolve_redir_fd(&self, ast: &Ast, r: Redir, persistent: bool, cap: u64) -> Result<u32, Fail2> {
        if let Some(vs) = r.fd_var {
            self.check_fd_var_writable(ast.bytes(vs))?;
            Ok(self.fds.alloc_var_fd(false, cap)?)
        } else {
            let fd = r.fd.unwrap_or(if matches!(r.op, RedirOp::In | RedirOp::ReadWrite | RedirOp::HereStr | RedirOp::DupIn) { 0 } else { 1 });
            self.fds.check_cap(fd, false, persistent, cap)?;
            Ok(fd)
        }
    }

    #[inline(never)]
    pub(super) fn bind_fd_var(&mut self, var: &[u8], fd: u32, st: &mut RedirSetup) -> Result<(), Fail> {
        let pos = self.env.position(var);
        let save = st.var_env.position(var).is_none();
        if save && pos.is_some() { self.precharge_undo(&mut st.var_credit)?; }
        let mut d = Diagnostic::new();
        d.push_u64(u64::from(fd));
        let exported = pos.and_then(|p| self.env.entry(p)).is_some_and(|(_, e)| e.exported)
            || self.opts.allexport
            || self.arrays.has_attr(var, VarAttrs::EXPORTED);
        let value = self.env.own_value(bytes_in(d.bytes(), &self.live)?, exported)?;
        let (key, prev) = if let Some(p) = pos {
            let prev = self.env.replace_at(p, value);
            (self.env.entry(p).expect("env slot").0, Some(prev))
        } else {
            (self.env.insert(var, value)?, None)
        };
        if save { st.var_env.insert_shared(key, prev)?; }
        self.fds.advance_var_fd(fd);
        st.var_touched = true;
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn install_rw(&mut self, ast: &Ast, st: &mut RedirSetup, path: KBytes, buf: KChunks, fd: u32, device: bool, host_mount: bool) -> Result<(), Fail> {
        if host_mount { let _ = self.fds.mark_shared_output(&path); }
        let rw = OpenFile::new_in(path, buf, false, host_mount, true, device, &self.live)?;
        self.set_fd_entry(ast, st, fd, FdEntry::ReadWrite(rw))?;
        if fd == 0 { st.fd0_touched = true; }
        Ok(())
    }

    /// Advances an in-flight standalone-`Stat`-first host-mount read for `<` or `<>` (§4.4 `B3`).
    #[inline(never)]
    pub(super) fn advance_redir_read(&mut self, ast: &Ast, st: &mut RedirSetup) -> Result<Option<bool>, Fail2> {
        let step = self.step_host_read()?;
        if let HostReadStep::Pending(req) = step {
            self.vm.host_req = Some(req);
            st.reading = true;
            return Ok(None);
        }
        let HostRead { path, fd, kind, buf, .. } = self.vm.host_read.take().expect("host read");
        match step {
            HostReadStep::Done => {
                if kind == HostReadKind::ReadWrite { self.install_rw(ast, st, path, buf, fd, false, true)?; }
                else { self.install_input_chunks(ast, st, fd, buf, false)?; }
                Ok(Some(true))
            }
            HostReadStep::Err(mut code) => {
                if code == Code::NotFound && kind == HostReadKind::ReadWrite {
                    match io::write_redirect(self, &path, b"", None, false) {
                        Ok(Some(req)) => { st.opening = Some((path, fd, false, false, true)); self.vm.host_req = Some(req); return Ok(None); }
                        Ok(None) => { self.install_rw(ast, st, path, KChunks::new_in(&self.live), fd, false, true)?; return Ok(Some(true)); }
                        Err(c) => code = if c == Code::ReadOnly { Code::NotFound } else { c },
                    }
                } else if code == Code::IsDirectory {
                    code = Code::NotFound;
                }
                Err(self.open_fail(st, &path, code, fd))
            }
            HostReadStep::Pending(_) => unreachable!(),
        }
    }

    pub(super) fn apply_rw_file(&mut self, ast: &Ast, st: &mut RedirSetup, path: KBytes, fd: u32) -> Result<Option<bool>, Fail2> {
        match path.as_slice() {
            b"/dev/full" => return Err(Fail2::Message(diag_msg(b"/dev/full", b": No space left on device\n", &self.live)?)),
            b"/dev/null" | b"/dev/zero" | b"/dev/random" | b"/dev/urandom" => {
                self.install_rw(ast, st, path, KChunks::new_in(&self.live), fd, true, false)?;
                return Ok(Some(true));
            }
            _ => {}
        }
        if self.shell.root.resolve_host_mount(&path).is_some() {
            self.vm.host_read = Some(HostRead::new(self, path, fd, HostReadKind::ReadWrite));
            return self.advance_redir_read(ast, st);
        }
        let chunks = match self.shell.root.op(Op::Stat(&path)) {
            Err(Code::NotFound) => {
                if let Err(code) = self.shell.root.op(Op::WriteFile { path: &path, data: b"", offset: None, truncate: false, mode: None, mtime_ms: None }) {
                    return Err(self.open_fail(st, &path, code, fd));
                }
                KChunks::new_in(&self.live)
            }
            _ => {
                let d = self.read_redirect(&path, st.operand.as_deref().unwrap_or(&path), fd)?;
                let mut c = KChunks::new_in(&self.live);
                c.try_append(&d)?;
                c
            }
        };
        self.install_rw(ast, st, path, chunks, fd, false, false)?;
        Ok(Some(true))
    }
}
