//! Standalone-`Stat`-first chunked host-mount read protocol with TOCTOU protection (L5-3b, §4.4 `B3`).
use super::*;
use crate::fs::BatchOk;

const HOST_READ_CHUNK: u64 = 262_144;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HostReadKind { Input, ReadWrite, Shorthand, Source, Script }

/// Compact decoded reply for `Pending::RedirRead` (1-op stat/chunk or 2-op snapshot pair).
pub(super) struct ReadReply {
    pub stat: Option<Result<(bool, u64), Code>>,
    pub data: Option<Result<KBytes, Code>>,
}

pub(super) enum HostReadStep { Pending(HostReq), Done, Err(Code) }

pub(super) struct HostRead {
    pub path: KBytes,
    pub fd: u32,
    pub kind: HostReadKind,
    byte_cap: u64,
    /// `0` = start, `1` = standalone `Stat`, `2` = paired `[Stat, ReadFile(0)]`, `3` = next chunk.
    phase: u8,
    req_len: u32,
    total: u64,
    pub buf: KChunks,
}

impl HostRead {
    pub(super) fn new(fiber: &Fiber, path: KBytes, fd: u32, kind: HostReadKind) -> Self {
        let in_cap = fiber.shell.lim.vals[I_INPUT_BYTES];
        let byte_cap = match kind {
            HostReadKind::Input | HostReadKind::ReadWrite => in_cap,
            HostReadKind::Shorthand => in_cap.min(fiber.shell.lim.vals[I_STRING_LENGTH]),
            HostReadKind::Source | HostReadKind::Script => fiber.shell.lim.vals[fiber.program_byte_limit(kind == HostReadKind::Script)],
        };
        Self { path, fd, kind, byte_cap, phase: 0, req_len: 0, total: 0, buf: KChunks::new_in(&fiber.live) }
    }

    fn program(&self) -> bool { matches!(self.kind, HostReadKind::Source | HostReadKind::Script) }

    fn trusts_size(&self, fiber: &Fiber) -> bool {
        !self.program() || (self.kind == HostReadKind::Source && fiber.program_byte_limit(false) == I_INPUT_BYTES)
    }

    fn next_len(&self) -> u32 {
        self.byte_cap.saturating_sub(self.total).saturating_add(1).min(HOST_READ_CHUNK) as u32
    }

    fn cap_fail(&self, fiber: &Fiber) -> Fail {
        if self.program() {
            Fail::SourceBytes(self.byte_cap)
        } else if self.kind == HostReadKind::Shorthand && fiber.shell.lim.vals[I_STRING_LENGTH] < fiber.shell.lim.vals[I_INPUT_BYTES] {
            Fail::StringLength
        } else {
            Fail::Input
        }
    }
}

impl Fiber {
    /// Decodes a host-mount `Pending::RedirRead` reply (1-op stat/chunk or 2-op snapshot pair).
    #[inline(never)]
    pub(crate) fn complete_read(&mut self, o: Outcome<'_>) -> Result<(), Fail> {
        let (mut stat, mut data) = (None, None);
        match o {
            Outcome::Fs(b) => {
                for i in 0..b.len() {
                    match b.at(i) {
                        Some(Ok(BatchOk::Info(st))) => stat = Some(Ok((matches!(st.kind, HostKind::Directory), st.size))),
                        Some(Ok(BatchOk::Data(d))) => {
                            if let Some(hr) = &self.vm.host_read {
                                if hr.program() && hr.total.saturating_add(d.len() as u64) > hr.byte_cap {
                                    if let Some(Frame::SourceLoad(st)) = self.vm.frames.last() {
                                        return Err(if st.script_mode != 0 { self.source_read_cap().1 } else { self.source_byte_fail(st) });
                                    }
                                }
                            }
                            data = Some(Ok(bytes_in(d, &self.live)?));
                        }
                        Some(Err((c, _))) => if i == 0 && stat.is_none() { stat = Some(Err(c)); } else { data = Some(Err(c)); },
                        _ => data = Some(Err(Code::Io)),
                    }
                }
            }
            Outcome::Denied => stat = Some(Err(Code::Permission)),
            _ => stat = Some(Err(Code::Io)),
        }
        self.vm.read_reply = Some(ReadReply { stat, data });
        Ok(())
    }

    /// Advances `self.vm.host_read` by one host round-trip (§4.4 `B3`).
    #[inline(never)]
    pub(super) fn step_host_read(&mut self) -> Result<HostReadStep, Fail> {
        let mut hr = self.vm.host_read.take().expect("active host read");
        let step = self.step_host_read_inner(&mut hr);
        if step.is_ok() { self.vm.host_read = Some(hr); }
        step
    }

    fn step_host_read_inner(&mut self, hr: &mut HostRead) -> Result<HostReadStep, Fail> {
        let (paired_stat, offset) = if hr.phase == 0 {
            if !hr.trusts_size(self) {
                hr.req_len = hr.next_len();
                hr.phase = 2;
                (true, Some((0, hr.req_len)))
            } else {
                hr.phase = 1;
                (true, None)
            }
        } else {
            let reply = self.vm.read_reply.take().unwrap_or(ReadReply { stat: Some(Err(Code::Io)), data: None });
            if hr.phase <= 2 {
                let (is_dir, size) = match reply.stat {
                    Some(Ok(s)) => s,
                    Some(Err(c)) => return Ok(HostReadStep::Err(c)),
                    None => return Ok(HostReadStep::Err(Code::Io)),
                };
                if is_dir { return Ok(HostReadStep::Err(Code::IsDirectory)); }
                // An untrusted `st.size` is ignored entirely: a streaming or synthetic host file may report
                // any width, and converting it to `usize` would fail on the 32-bit target before the read.
                if hr.trusts_size(self) {
                    if size > hr.byte_cap { return Err(hr.cap_fail(self)); }
                    let loaded = if hr.phase == 2 { reply.data.as_ref().and_then(|r| r.as_ref().ok()).map_or(0, |d| d.len() as u64) } else { 0 };
                    let rem = (usize::try_from(size).map_err(|_| hr.cap_fail(self))? as u64).saturating_sub(loaded);
                    if rem > 0 { self.live.charge(rem)?; self.live.release(rem); }
                }
            }
            if hr.phase == 1 {
                hr.req_len = hr.next_len();
                hr.phase = 2;
                (true, Some((0, hr.req_len)))
            } else {
                let data = match reply.data.or_else(|| reply.stat.and_then(|r| r.err().map(Err))) {
                    Some(Ok(d)) => d,
                    Some(Err(c)) => return Ok(HostReadStep::Err(c)),
                    None => return Ok(HostReadStep::Err(Code::Io)),
                };
                let got = data.len() as u64;
                hr.total = hr.total.checked_add(got).ok_or_else(|| hr.cap_fail(self))?;
                if hr.total > hr.byte_cap { return Err(hr.cap_fail(self)); }
                self.charge_work(1 + got / BYTE_CHUNK as u64)?;
                self.burn_ticks(data.len().div_ceil(BYTE_CHUNK) as u64);
                if !data.is_empty() { hr.buf.try_append(&data)?; }
                if data.is_empty() || got < u64::from(hr.req_len) { return Ok(HostReadStep::Done); }
                hr.req_len = hr.next_len();
                hr.phase = 3;
                (false, Some((hr.total, hr.req_len)))
            }
        };
        let Some((mount, rest)) = self.shell.root.resolve_host_mount(&hr.path) else {
            return Ok(HostReadStep::Err(Code::NotFound));
        };
        let mut ops = KVec::new_in(&self.live);
        if paired_stat { ops.try_push(BatchOp::Stat(bytes_in(rest, &self.live)?))?; }
        if let Some((off, len)) = offset { ops.try_push(BatchOp::ReadFile { path: bytes_in(rest, &self.live)?, offset: off, len })?; }
        Ok(match self.host_fs_batch(mount, ops) { Ok(req) => HostReadStep::Pending(req), Err(c) => HostReadStep::Err(c) })
    }
}
