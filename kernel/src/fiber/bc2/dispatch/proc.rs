//! Process substitution `<(...)` and `>(...)` files under `/dev/fd` and the `$(< file)` shorthand.
use super::*;

// Incremental read of a `/dev/fd/<n>` file before running a deferred `>(...)` consumer.
pub(super) struct ProcRead { fd: u32, body_pc: u32, end_pc: u32, status: i32, size: u64, off: u64, stated: bool, buf: KChunks }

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

    // Opens a `>(...)` output `/dev/fd/<n>` file and queues its consumer for command completion.
    pub(super) fn bc_proc_open_out(&mut self, body_pc: u32, end_pc: u32) -> Result<KBytes, Fail> {
        let fd = self.bc_proc_open()?;
        let path = fd_path(fd);
        let res = (|| -> Result<KBytes, Fail> {
            let file = OpenFile::new_in(bytes_in(&path, &self.live)?, KChunks::new_in(&self.live), false, false, false, false, &self.live)?;
            self.fds.register_proc(fd, FdEntry::Output(file))?;
            self.vm.bc.run.out_procs.try_push((fd, body_pc, end_pc))?;
            let out = bytes_in(&path, &self.live)?;
            self.vm.bc.run.procs |= 1u64 << fd;
            Ok(out)
        })();
        if res.is_err() { self.bc_proc_unlink(fd); }
        res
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

    // Releases one `/dev/fd/<n>` entry and removes the namespace directory with the last one.
    pub(super) fn bc_proc_unlink(&mut self, fd: u32) {
        self.fds.unregister_proc(fd);
        let _ = self.shell.root.op(Op::Remove { path: &fd_path(fd), recursive: false, force: true });
        if self.vm.proc_fds == 1u64 << fd {
            let _ = self.shell.root.op(Op::Remove { path: b"/dev/fd", recursive: false, force: true });
        }
        self.vm.proc_fds &= !(1u64 << fd);
        self.fd_enter();
    }

    // Drains the next deferred `>(...)` consumer in LIFO order, reading its file one chunk per tick.
    // Returns `Ok(true)` while reading or running a consumer; `Ok(false)` once all fds are released.
    pub(super) fn bc_proc_drain(&mut self, status: i32) -> Result<bool, Fail> {
        let mut pr = match self.vm.bc.run.proc_read.take() {
            Some(pr) => pr,
            None => {
                let Some((fd, body_pc, end_pc)) = self.vm.bc.run.out_procs.pop() else {
                    self.bc_proc_end();
                    return Ok(false);
                };
                self.fds.unregister_proc(fd);
                KBox::try_new_in(ProcRead { fd, body_pc, end_pc, status, size: 0, off: 0, stated: false, buf: KChunks::new_in(&self.live) }, &self.live).map_err(|(_, e)| e)?
            }
        };
        let path = fd_path(pr.fd);
        if !pr.stated {
            if self.bc_spent() { self.vm.bc.run.proc_read = Some(pr); return Ok(true); }
            self.charge_work(1)?;
            pr.size = match self.shell.root.op(Op::Stat(&path)) {
                Ok(Ok_::Info(st)) => st.size.min(u32::MAX as u64),
                _ => 0,
            };
            pr.stated = true;
        }
        while pr.off < pr.size {
            if self.bc_spent() { self.vm.bc.run.proc_read = Some(pr); return Ok(true); }
            let len = (pr.size - pr.off).min(BYTE_CHUNK as u64) as u32;
            let data = match self.shell.root.op(Op::ReadFile { path: &path, offset: pr.off, len }) {
                Ok(Ok_::Data(d)) if !d.is_empty() => d,
                _ => break,
            };
            let next = pr.off + data.len() as u64;
            if next / BYTE_CHUNK as u64 > pr.off / BYTE_CHUNK as u64 { self.charge_work(1)?; }
            pr.buf.try_append(&data)?;
            pr.off = next;
        }
        let ProcRead { fd, body_pc, end_pc, status, buf, .. } = KBox::into_inner(pr);
        self.last_exit = status;
        let r = &mut self.vm.bc.run;
        let mut parent = core::mem::replace(r, Run::new(&self.live));
        parent.saved_line = self.current_line;
        let r = &mut self.vm.bc.run;
        (r.parent, r.pc, r.proc, r.cons_end) = (Some(KBox::try_new_in(parent, &self.live).map_err(|(_, e)| e)?), body_pc, Some((fd, status, true)), end_pc);
        r.pipes.try_push(Pipe { input: Some(buf), stage: None })?;
        Ok(true)
    }

    // At the end of the command that took them, its files go, then the namespace with the last one.
    pub(super) fn bc_proc_end(&mut self) {
        self.vm.bc.run.out_procs.clear();
        self.vm.bc.run.proc_read = None;
        let mask = core::mem::take(&mut self.vm.bc.run.procs);
        if mask == 0 { return; }
        for fd in (10..64u32).rev().filter(|fd| mask & (1u64 << fd) != 0) {
            self.bc_proc_unlink(fd);
        }
    }

    // Each enclosing capture holds its parent; `>(...)` consumers do not count toward nesting depth.
    pub(super) fn bc_subst_depth(&self, proc: bool) -> Result<(), Fail> {
        let (mut depth, mut cur, mut up, cap) = (0u64, &self.vm.bc.run, self.vm.bc.run.parent.as_deref(), self.shell.lim.vals[I_SUBST_DEPTH]);
        while let Some(p) = up {
            if !cur.proc.is_some_and(|(_, _, out)| out) { depth += 1; }
            (cur, up) = (p, p.parent.as_deref());
        }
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
