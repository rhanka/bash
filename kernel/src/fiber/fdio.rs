//! Fd-backed output routing, host-mount write flushing, and command stdin leasing (L5-3a/L5-3b).
use super::fdtab::{FdEntry, OpenFile};
use super::{Chan, Fail, Fiber, BYTE_CHUNK};
use crate::fs::Op;
use crate::mem::{Budget, KBytes, KChunks, KRc, KVec};
use crate::util::bytes_in;

pub(super) struct HostWrite { pub out: KRc<OpenFile>, pub offset: Option<u64>, pub data: KBytes, pub is_err: bool }
pub(super) struct StdinLease { prior: KChunks, pos: Option<(KRc<OpenFile>, u64)> }

impl StdinLease {
    pub(super) fn release(self, remaining: u64) -> KChunks {
        if let Some((f, loaded)) = self.pos {
            f.pos.set(f.pos.get().saturating_add(loaded.saturating_sub(remaining)));
        }
        self.prior
    }
}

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

/// A parked command's I/O bookkeeping (L9a-2 §3.1): the command name its diagnostics name and
/// the write-error flags, held while a nested command owns them, then restored once.
pub(super) struct ParkedIo {
    cmd: ActiveCmd,
    out_err: bool,
    err_err: bool,
}

impl FdIo {
    pub(super) fn park(&mut self) -> ParkedIo {
        ParkedIo {
            cmd: core::mem::replace(&mut self.active_cmd, ActiveCmd::None),
            out_err: core::mem::take(&mut self.stdout_write_err),
            err_err: core::mem::take(&mut self.stderr_write_err),
        }
    }

    pub(super) fn unpark(&mut self, io: ParkedIo) {
        self.active_cmd = io.cmd;
        self.stdout_write_err |= io.out_err;
        self.stderr_write_err |= io.err_err;
    }
}

impl Fiber {
    /// Codec bytes need no text conversion in files or downstream commands.
    /// Direct stdout and shell captures retain their usual channel semantics.
    pub(crate) fn write_binary(&mut self, channel: Chan, data: &[u8]) -> Result<(), Fail> {
        match self.fds.std[1] {
            FdEntry::Output(_) | FdEntry::ReadWrite(_) | FdEntry::Pipeline(_) =>
                self.write_fd_slow(Chan::Stdout, data, true),
            _ => self.write_out(channel, data),
        }
    }

    /// Slow path of `write_out`: handles pipes, files, `<>` read-write, `/dev/null`, and closed/input fds.
    #[inline(never)]
    pub(super) fn write_fd_slow(&mut self, channel: Chan, data: &[u8], raw: bool) -> Result<(), Fail> {
        let is_err = channel == Chan::Stderr;
        let idx = usize::from(is_err) + 1;
        if matches!(self.fds.std[idx], FdEntry::Closed | FdEntry::Input(_) | FdEntry::Stdin) {
            if !data.is_empty() {
                if is_err { self.vm.io.stderr_write_err = true; }
                else if !self.vm.io.stdout_write_err {
                    self.vm.io.stdout_write_err = true;
                    let cmd = bytes_in(self.vm.io.active_cmd.as_bytes(), &self.scratch)?;
                    let _ = self.write_error(&cmd, b"write error: Bad file descriptor");
                }
            }
            return Ok(());
        }
        // Host byte output keeps its bytes unchanged, except a chunk holding the sentinel pattern:
        // borne as UTF-8 Latin-1 scalars there, so no byte store can hold a raw pattern that a
        // generated lone surrogate would also produce (see `recover_latin1`).
        let mut recovered = KBytes::new_in(&self.live);
        let data = if channel == Chan::StdoutBytes && super::contains_surrogate_sentinel(data) {
            recovered = self.recover_latin1(data)?;
            recovered.as_slice()
        } else {
            data
        };
        if !self.out_len_ok(data.len() as u64) { return Err(Fail::Output); }
        self.out_total += data.len() as u64;
        // Convert text while its origin is known. At stage end, a pipe may
        // already contain both generated text and arbitrary binary data.
        let encoded = if !raw && matches!(self.fds.std[idx],
            FdEntry::Pipeline(_) | FdEntry::Output(_) | FdEntry::ReadWrite(_))
        {
            self.encode_surrogates(data)?
        } else { None };
        let data = match &encoded { Some(bytes) => bytes.as_slice(), None => data };
        match &self.fds.std[idx] {
            FdEntry::Stdout => {
                self.stdout.try_append(data)?;
                self.stdout_bytes |= channel == Chan::StdoutBytes;
            }
            FdEntry::Stderr => self.stderr.try_append(data)?,
            &FdEntry::Pipe(pipe) | &FdEntry::Pipeline(pipe) => self.vm.pipes.as_mut_slice()[pipe].try_append(data)?,
            FdEntry::Null => {}
            FdEntry::Output(out) | FdEntry::ReadWrite(out) => {
                let is_rw = matches!(self.fds.std[idx], FdEntry::ReadWrite(_));
                if data.is_empty() || out.device || (is_err && self.vm.io.stderr_write_err) || (!is_err && self.vm.io.stdout_write_err) { return Ok(()); }
                let out = out.clone();
                self.charge_work(1 + ((out.path.len() + data.len()) as u64) / BYTE_CHUNK as u64)?;
                self.burn_ticks(data.len().div_ceil(BYTE_CHUNK) as u64);
                let pos = out.pos.get();
                if is_rw { out.buf.borrow_mut().try_write_at(pos, data)?; }
                let offset = if !is_rw && (out.append || (out.host_mount && !out.explicit_offset.get())) { None } else { Some(pos) };
                if out.host_mount {
                    if !out.append { out.pos.set(pos.saturating_add(data.len() as u64)); }
                    self.queue_host_write(out, offset, data, is_err)?;
                } else {
                    match self.shell.root.op(Op::WriteFile { path: &out.path, data, offset, truncate: false, mode: None, mtime_ms: None }) {
                        Ok(_) => if !out.append { out.pos.set(pos.saturating_add(data.len() as u64)); },
                        Err(_) if is_err => self.vm.io.stderr_write_err = true,
                        Err(code) => { self.vm.io.stdout_write_err = true; self.redirect_error(&out.path, code)?; }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn queue_host_write(&mut self, out: KRc<OpenFile>, offset: Option<u64>, data: &[u8], is_err: bool) -> Result<(), Fail> {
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
            FdEntry::Input(f) | FdEntry::ReadWrite(f) => {
                let shared = self.fds.grouped();
                if !f.device {
                    let data = f.buf.borrow();
                    let (mut at, total, mut scratch) = (if shared { f.group_pos.get() } else { f.pos.get() }, data.len(), [0u8; BYTE_CHUNK]);
                    while at < total {
                        let n = data.read_at(at, &mut scratch);
                        if n == 0 { break; }
                        self.charge_work(1)?; buf.try_append(&scratch[..n])?; at += n as u64;
                    }
                }
                // A group-level dup gives commands a copy. Shell read still
                // advances the open file directly through the descriptor table.
                if shared { None } else { Some((f, buf.len())) }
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
            self.stdin = lease.release(self.stdin.len());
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
