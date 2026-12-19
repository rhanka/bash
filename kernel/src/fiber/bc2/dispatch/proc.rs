//! Process substitution `<(...)` files under `/dev/fd`.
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

}
