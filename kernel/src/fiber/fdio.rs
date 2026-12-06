//! Fd-backed output routing, host-mount write flushing, and command stdin leasing (L5-3a).
use super::fdtab::{FdEntry, OutFile};
use super::{Chan, Fail, Fiber, BYTE_CHUNK};
use crate::fs::Op;
use crate::mem::{Budget, KBytes, KChunks, KRc, KVec};
use crate::util::bytes_in;
use core::cell::Cell;

pub(super) struct HostWrite { pub out: KRc<OutFile>, pub offset: Option<u64>, pub data: KBytes, pub is_err: bool }
pub(super) struct StdinLease { prior: KChunks, pos: Option<(KRc<Cell<u64>>, u64)> }
pub(super) enum ActiveCmd { None, Static(&'static [u8]), Owned(KBytes) }

impl ActiveCmd {
    fn as_bytes(&self) -> &[u8] {
        match self { Self::None => b"echo", Self::Static(s) => s, Self::Owned(b) => b.as_slice() }
    }
}

/// Per-VM redirection I/O scratch state (zero allocation at construction).
pub(super) struct FdIo {
    pub stdin_lease: Option<StdinLease>,
    pub host_writes: KVec<HostWrite>,
    pub host_write_idx: usize,
    pub host_write_inflight: Option<(KBytes, bool)>,
    pub active_cmd: ActiveCmd,
    pub stdout_write_err: bool,
    pub stderr_write_err: bool,
    pub skip_cmd_hit: bool,
}

impl FdIo {
    pub(super) fn new_in(live: &Budget) -> Self {
        Self {
            stdin_lease: None, host_writes: KVec::new_in(live), host_write_idx: 0,
            host_write_inflight: None, active_cmd: ActiveCmd::None,
            stdout_write_err: false, stderr_write_err: false, skip_cmd_hit: false,
        }
    }
    pub(super) fn has_pending_writes(&self) -> bool {
        self.host_write_inflight.is_some() || !self.host_writes.is_empty()
    }
}

impl Fiber {
    /// Slow path of `write_out`: handles pipes, files, `/dev/null`, and closed/input fds.
    #[inline(never)]
    pub(super) fn write_fd_slow(&mut self, channel: Chan, data: &[u8]) -> Result<(), Fail> {
        let is_err = channel == Chan::Stderr;
        match self.fds.std[usize::from(is_err) + 1].clone() {
            FdEntry::Stdout => {
                if !self.out_len_ok(data.len() as u64) { return Err(Fail::Output); }
                self.stdout.try_append(data)?; self.out_total += data.len() as u64;
                self.stdout_bytes |= channel == Chan::StdoutBytes;
            }
            FdEntry::Stderr => {
                if !self.out_len_ok(data.len() as u64) { return Err(Fail::Output); }
                self.stderr.try_append(data)?; self.out_total += data.len() as u64;
            }
            FdEntry::Pipe(pipe) => {
                if !self.out_len_ok(data.len() as u64) { return Err(Fail::Output); }
                self.vm.pipes.as_mut_slice()[pipe].try_append(data)?; self.out_total += data.len() as u64;
            }
            FdEntry::Null => {
                if !self.out_len_ok(data.len() as u64) { return Err(Fail::Output); }
                self.out_total += data.len() as u64;
            }
            FdEntry::Closed | FdEntry::Input { .. } | FdEntry::Stdin => if !data.is_empty() {
                if is_err { self.vm.io.stderr_write_err = true; }
                else if !self.vm.io.stdout_write_err {
                    self.vm.io.stdout_write_err = true;
                    let cmd = bytes_in(self.vm.io.active_cmd.as_bytes(), &self.scratch)?;
                    let _ = self.write_out(Chan::Stderr, b"bash: ");
                    let _ = self.write_out(Chan::Stderr, &cmd);
                    let _ = self.write_out(Chan::Stderr, b": write error: Bad file descriptor\n");
                }
            },
            FdEntry::Output(out) => {
                if !self.out_len_ok(data.len() as u64) { return Err(Fail::Output); }
                self.out_total += data.len() as u64;
                if data.is_empty() || (is_err && self.vm.io.stderr_write_err) || (!is_err && self.vm.io.stdout_write_err) { return Ok(()); }
                self.charge_work(1 + ((out.path.len() + data.len()) as u64) / BYTE_CHUNK as u64)?;
                let offset = if out.append { None } else { Some(out.pos.get()) };
                if out.host_mount {
                    if !out.append { out.pos.set(out.pos.get().saturating_add(data.len() as u64)); }
                    self.queue_host_write(out, offset, data, is_err)?;
                } else {
                    match self.shell.root.op(Op::WriteFile { path: &out.path, data, offset, truncate: false, mode: None, mtime_ms: None }) {
                        Ok(_) => if !out.append { out.pos.set(out.pos.get().saturating_add(data.len() as u64)); },
                        Err(_) if is_err => self.vm.io.stderr_write_err = true,
                        Err(code) => { self.vm.io.stdout_write_err = true; self.redirect_error(&out.path, code)?; }
                    }
                }
            }
        }
        Ok(())
    }

    fn queue_host_write(&mut self, out: KRc<OutFile>, offset: Option<u64>, data: &[u8], is_err: bool) -> Result<(), Fail> {
        if self.vm.io.host_writes.len() > self.vm.io.host_write_idx {
            if let Some(last) = self.vm.io.host_writes.as_mut_slice().last_mut() {
                let same = last.is_err == is_err && KRc::ptr_eq(&last.out, &out) && match (last.offset, offset) {
                    (None, None) => true, (Some(a), Some(b)) => a.saturating_add(last.data.len() as u64) == b, _ => false,
                };
                if same && last.data.len().saturating_add(data.len()) <= 65_536 { last.data.try_extend_from_slice(data)?; return Ok(()); }
            }
        }
        Ok(self.vm.io.host_writes.try_push(HostWrite { out, offset, data: bytes_in(data, &self.live)?, is_err })?)
    }

    #[inline(never)]
    pub(super) fn mount_stdin(&mut self) -> Result<(), Fail> {
        if matches!(self.fds.std[0], FdEntry::Stdin) { return Ok(()); }
        let mut buf = KChunks::new_in(&self.live);
        let pos_info = match self.fds.std[0].clone() {
            FdEntry::Input { data, pos, .. } => {
                let (mut at, total, mut scratch) = (pos.get(), data.len(), [0u8; BYTE_CHUNK]);
                while at < total {
                    let n = data.read_at(at, &mut scratch);
                    if n == 0 { break; }
                    self.charge_work(1)?; buf.try_append(&scratch[..n])?; at += n as u64;
                }
                Some((pos, buf.len()))
            }
            _ => None,
        };
        let prior = core::mem::replace(&mut self.stdin, buf);
        self.vm.io.stdin_lease = Some(StdinLease { prior, pos: pos_info });
        Ok(())
    }

    #[inline(never)]
    pub(super) fn unmount_stdin(&mut self) {
        if let Some(lease) = self.vm.io.stdin_lease.take() {
            if let Some((pos, loaded)) = lease.pos { pos.set(pos.get().saturating_add(loaded.saturating_sub(self.stdin.len()))); }
            self.stdin = lease.prior;
        }
    }

    pub(super) fn start_cmd_io(&mut self, cmd: ActiveCmd) {
        self.vm.io.stdout_write_err = false; self.vm.io.stderr_write_err = false; self.vm.io.active_cmd = cmd;
    }

    pub(super) fn finish_cmd_io(&mut self, code: i32) -> i32 {
        let (o, e) = (core::mem::take(&mut self.vm.io.stdout_write_err), core::mem::take(&mut self.vm.io.stderr_write_err));
        self.vm.io.active_cmd = ActiveCmd::None;
        if o || (e && code == 0) { 1 } else { code }
    }
}
