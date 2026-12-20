//! Process substitution `<(...)` files under `/dev/fd` and the `$(< file)` shorthand.
use super::*;

fn fd_path(fd: u32) -> [u8; 10] {
    let mut path = *b"/dev/fd/00";
    path[8] += (fd / 10) as u8;
    path[9] += (fd % 10) as u8;
    path
}

impl Fiber {
    // Reserves the highest free `/dev/fd/<n>` (`63` down to `10`) as an empty file before the body runs.
    pub(super) fn bc_proc_open(&mut self) -> Result<u32, Fail> {
        let cap = 54u64.min(self.shell.lim.vals[array::I_FILE_DESC].saturating_sub(10));
        let free = (10..=63u32).rev().find(|fd| self.vm.proc_fds & (1u64 << fd) == 0 && !self.fds.has_user(*fd));
        let Some(fd) = free.filter(|_| u64::from(self.vm.proc_fds.count_ones()) < cap) else { return Err(Fail::ProcSubstCap(cap)); };
        self.vm.proc_fds |= 1u64 << fd;
        self.fd_enter();
        let root = &self.shell.root;
        let _ = root.op(Op::Mkdir { path: b"/dev/fd", recursive: true, mode: None });
        let _ = root.op(Op::WriteFile { path: &fd_path(fd), data: b"", offset: None, truncate: true, mode: None, mtime_ms: None });
        Ok(fd)
    }

    // The captured output fills the file and an input descriptor; the word receives the path.
    pub(super) fn bc_proc_fill(&mut self, fd: u32, out: &[u8]) -> Result<KBytes, Fail> {
        let path = fd_path(fd);
        self.bc_step(|f| {
            f.charge_work(out.len() as u64 / BYTE_CHUNK as u64)?;
            let _ = f.shell.root.op(Op::WriteFile { path: &path, data: out, offset: None, truncate: true, mode: None, mtime_ms: None });
            let mut input = KChunks::new_in(&f.live);
            input.try_append(out)?;
            f.fds.register_proc(fd, FdEntry::Input(OpenFile::input_in(input, false, &f.live)?))
        })?;
        Ok(bytes_in(&path, &self.live)?)
    }

    // At the end of the command that took them, its files go, then the namespace with the last one.
    pub(super) fn bc_proc_end(&mut self) {
        let mask = core::mem::take(&mut self.vm.bc.run.procs);
        if mask == 0 { return; }
        for fd in (10..64u32).rev().filter(|fd| mask & (1u64 << fd) != 0) {
            self.fds.unregister_proc(fd);
            let _ = self.shell.root.op(Op::Remove { path: &fd_path(fd), recursive: false, force: true });
            if self.vm.proc_fds == 1u64 << fd {
                let _ = self.shell.root.op(Op::Remove { path: b"/dev/fd", recursive: false, force: true });
            }
            self.vm.proc_fds &= !(1u64 << fd);
            self.fd_enter();
        }
    }

    // Each enclosing capture holds its parent: the depth is that chain, at most three.
    pub(super) fn bc_subst_depth(&self, proc: bool) -> Result<(), Fail> {
        let (mut depth, mut up, cap) = (0u64, self.vm.bc.run.parent.as_deref(), self.shell.lim.vals[I_SUBST_DEPTH]);
        while let Some(p) = up { (depth, up) = (depth + 1, p.parent.as_deref()); }
        if depth >= cap { Err(Fail::SubstDepth { proc, cap }) } else { Ok(()) }
    }

    // `$(< file)` reads a VFS file in one step; a missing or unreadable file is silent, status 1.
    pub(super) fn bc_shorthand(&mut self, name: &[u8]) -> Result<KBytes, Fail> {
        self.bc_subst_depth(false)?;
        let (mut out, status) = self.bc_step(|f| {
            f.charge_work(1 + ((f.cwd.len() + name.len()) / BYTE_CHUNK) as u64)?;
            let root = &f.shell.root;
            let path = root.resolve(&f.cwd, name).ok();
            let size = path.as_deref().and_then(|p| match root.op(Op::Stat(p)) {
                Ok(Ok_::Info(st)) if st.kind == FsKind::File => Some(st.size),
                _ => None,
            });
            let (Some(path), Some(size)) = (path, size) else { return Ok((KBytes::new_in(&f.live), 1)) };
            if size > f.shell.lim.vals[crate::limits::I_INPUT_BYTES] { return Err(Fail::Input); }
            if size > f.shell.lim.vals[I_STRING_LENGTH].saturating_mul(4) { return Err(Fail::StringLength); }
            f.charge_work(1 + size / BYTE_CHUNK as u64)?;
            Ok(match root.op(Op::ReadFile { path: &path, offset: 0, len: size as u32 }) {
                Ok(Ok_::Data(data)) => (bytes_in(&data, &f.live)?, 0),
                _ => (KBytes::new_in(&f.live), 1),
            })
        })?;
        out.truncate(out.iter().rposition(|&b| b != b'\n').map_or(0, |p| p + 1));
        if syntax::utf16_len(&out) > self.shell.lim.vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
        (self.last_exit, self.vm.bc.run.subst) = (status, true);
        Ok(out)
    }
}
