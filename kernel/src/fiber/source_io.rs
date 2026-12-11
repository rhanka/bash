//! `source` / `.` PATH resolution and overflow-safe VFS & host-mount reads (§4.4, §5.9.2).
use super::array::I_SOURCE_DEPTH;
use super::host_read::{HostRead, HostReadKind, HostReadStep};
use super::*;
use crate::fs::{Ok_, Op};

pub(super) struct SourceLoad {
    display_name: KBytes,
    extra_args: KVec<KBytes>,
    candidates: KVec<KBytes>,
    idx: usize,
    reading_host: bool,
    script: bool,
}

impl Fiber {
    #[inline(never)]
    pub(super) fn exec_source(&mut self, mut args: KVec<KBytes>) -> Result<Flow, Fail> {
        let start = usize::from(args.first().is_some_and(|a| a.as_slice() == b"--"));
        let Some(slot) = args.as_mut_slice().get_mut(start) else {
            self.diag(&[b"source: filename argument required"], 2)?;
            return Ok(Flow::Next);
        };
        let cap = self.shell.lim.vals[I_SOURCE_DEPTH];
        if self.vm.source_depth >= cap { return Err(Fail::SourceDepth(cap)); }
        let display_name = core::mem::replace(slot, KBytes::new_in(&self.live));
        let mut extra_args = KVec::new_in(&self.live);
        if let Some(rest) = args.as_mut_slice().get_mut(start.saturating_add(1)..) {
            extra_args.try_reserve_exact(rest.len())?;
            for a in rest { extra_args.try_push(core::mem::replace(a, KBytes::new_in(&self.live)))?; }
        }
        let explicit_slash = display_name.contains(&b'/');
        let mut candidates = KVec::new_in(&self.live);
        if explicit_slash {
            candidates.try_push(self.resolve_path(&self.cwd, &display_name)?)?;
        } else {
            if let Some(path_val) = self.env.get(b"PATH").map(|e| e.value.clone()) {
                for seg in path_val.split(|&b| b == b':') {
                    let dir = if seg.is_empty() { bytes_in(&self.cwd, &self.scratch)? } else { self.resolve_path(&self.cwd, seg)? };
                    candidates.try_push(self.resolve_path(&dir, &display_name)?)?;
                }
            }
            candidates.try_push(self.resolve_path(&self.cwd, &display_name)?)?;
        }
        let st = SourceLoad { display_name, extra_args, candidates, idx: 0, reading_host: false, script: false };
        self.vm.frames.try_push(Frame::SourceLoad(KBox::try_new_in(st, &self.live).map_err(|(_, e)| Fail::Mem(e))?))?;
        Ok(Flow::Next)
    }

    pub(super) fn exec_script(&mut self, display_name: KBytes, path: KBytes, extra_args: KVec<KBytes>) -> Result<Flow, Fail> {
        let cap = self.shell.lim.vals[I_SOURCE_DEPTH];
        if self.vm.source_depth >= cap {
            return Err(self.program_limit(&display_name, I_SOURCE_DEPTH)?);
        }
        let mut candidates = KVec::new_in(&self.live);
        candidates.try_push(path)?;
        let st = SourceLoad { display_name, extra_args, candidates, idx: 0, reading_host: false, script: true };
        self.vm.frames.try_push(Frame::SourceLoad(KBox::try_new_in(st, &self.live).map_err(|(_, e)| e)?))?;
        Ok(Flow::Next)
    }

    #[inline(never)]
    pub(super) fn step_source_load(&mut self, mut st: KBox<SourceLoad>) -> Result<Option<Step>, Fail> {
        loop {
            if st.reading_host {
                let read = match self.step_host_read() {
                    Err(Fail::SourceBytes(_)) => return Err(self.source_byte_fail(&st)?),
                    other => other?,
                };
                match read {
                    HostReadStep::Pending(req) => {
                        self.vm.frames.try_push(Frame::SourceLoad(st))?;
                        return Ok(Some(self.host(if self.vm.frames.last().is_some_and(|f| matches!(f, Frame::SourceLoad(s) if s.script)) { Pending::ScriptRead } else { Pending::SourceRead }, req)));
                    }
                    HostReadStep::Done => {
                        let Some(hr) = self.vm.host_read.take() else { return Ok(None); };
                        let mut data = KBytes::with_capacity_in(usize::try_from(hr.buf.len()).map_err(|_| Fail::Input)?, &self.live)?;
                        for chunk in hr.buf.chunks() { data.try_extend_from_slice(chunk)?; }
                        drop(hr);
                        self.enter_loaded_source(st, data)?;
                        return Ok(None);
                    }
                    HostReadStep::Err(code) => {
                        self.vm.host_read = None; st.reading_host = false; st.idx = st.idx.saturating_add(1);
                        if st.idx >= st.candidates.len() { return self.source_open_err(&st, code); }
                        continue;
                    }
                }
            }
            if !self.tick() { self.vm.frames.try_push(Frame::SourceLoad(st))?; return Ok(Some(Step::OutOfFuel)); }
            let Some(path) = st.candidates.get(st.idx) else { return self.source_open_err(&st, Code::NotFound); };
            if self.shell.root.resolve_host_mount(path).is_some() {
                if self.shell.granted(G_HOST_FS) {
                    self.vm.host_read = Some(HostRead::new(self, bytes_in(path, &self.live)?, 0, if st.script { HostReadKind::Script } else { HostReadKind::Source }));
                    st.reading_host = true;
                } else {
                    st.idx = st.idx.saturating_add(1);
                }
                continue;
            }
            let read = match self.read_vfs_source(path, st.script) {
                Err(Fail::SourceBytes(_)) => return Err(self.source_byte_fail(&st)?),
                other => other?,
            };
            match read {
                Ok(data) => {
                    self.enter_loaded_source(st, data)?;
                    return Ok(None);
                }
                Err(code) => {
                    st.idx = st.idx.saturating_add(1);
                    if st.idx >= st.candidates.len() {
                        return self.source_open_err(&st, code);
                    }
                }
            }
        }
    }

    fn enter_loaded_source(&mut self, st: KBox<SourceLoad>, data: KBytes) -> Result<(), Fail> {
        let SourceLoad { display_name, extra_args, candidates, idx, script, .. } = KBox::into_inner(st);
        let label = if script { candidates.get(idx).map_or(display_name.as_slice(), KBytes::as_slice) } else { &display_name };
        let label = bytes_in(label, &self.scratch)?;
        if script { self.enter_child_program(data, &label, display_name, extra_args) }
        else { self.parse_and_enter(data, &label, Some(display_name), Some(extra_args)) }
    }

    pub(super) fn source_byte_fail(&self, st: &SourceLoad) -> Result<Fail, Fail> {
        self.program_limit(if st.script { &st.display_name } else { b"source" }, self.program_byte_limit(st.script))
    }

    fn source_open_err(&mut self, st: &SourceLoad, code: Code) -> Result<Option<Step>, Fail> {
        let denied = st.script && !matches!(code, Code::NotFound | Code::NotDirectory);
        let msg: &[u8] = if denied { b": Permission denied" } else { b": No such file or directory" };
        self.diag(&[&st.display_name, msg], if denied { 126 } else if st.script { 127 } else { 1 })?;
        if st.script && matches!(self.vm.frames.last(), Some(Frame::ExecEnd)) {
            self.vm.frames.pop();
            if matches!(self.exec_resolution_failure(true)?, Flow::Exit) { self.vm.exit_script = true; }
        }
        Ok(None)
    }

    fn read_vfs_source(&mut self, path: &[u8], script: bool) -> Result<Result<KBytes, Code>, Fail> {
        let cap = self.shell.lim.vals[self.program_byte_limit(script)];
        let mut out = KBytes::new_in(&self.live);
        loop {
            let offset = out.len() as u64;
            let len = (cap - offset).saturating_add(1).min(65_536) as u32;
            match self.shell.root.op(Op::ReadFile { path, offset, len }) {
                Ok(Ok_::Data(d)) => {
                    if offset.saturating_add(d.len() as u64) > cap { return Err(Fail::SourceBytes(cap)); }
                    self.charge_work(1 + d.len() as u64 / BYTE_CHUNK as u64)?;
                    out.try_extend_from_slice(&d)?;
                    if d.len() < len as usize { break; }
                }
                Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                Err(code) => return Ok(Err(code)),
                _ => return Ok(Err(Code::Io)),
            }
        }
        Ok(Ok(out))
    }
}
