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
    explicit_slash: bool,
    script_mode: u8,
}

impl Fiber {
    /// Tightest byte cap and matching `Fail` for `source` reads (`min(input, string, source)`, §4.4).
    pub(crate) fn source_read_cap(&self) -> (u64, Fail) {
        let lim = self.shell.lim.vals;
        let (in_b, str_b, src_b) = (lim[I_INPUT_BYTES], lim[I_STRING_LENGTH], lim[I_SOURCE_BYTES]);
        if src_b < in_b && src_b < str_b { (src_b, Fail::SourceBytes(src_b)) }
        else if str_b < in_b { (str_b, Fail::StringLength) }
        else { (in_b, Fail::Input) }
    }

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
        let st = SourceLoad {
            display_name, extra_args, candidates, idx: 0, reading_host: false, explicit_slash, script_mode: 0,
        };
        self.vm.frames.try_push(Frame::SourceLoad(KBox::try_new_in(st, &self.live).map_err(|(_, e)| Fail::Mem(e))?))?;
        Ok(Flow::Next)
    }

    pub(super) fn push_script_load(&mut self, file: &[u8], script_mode: u8) -> Result<(), Fail> {
        let display_name = bytes_in(file, &self.live)?;
        let mut candidates = KVec::new_in(&self.live);
        candidates.try_push(self.resolve_path(&self.cwd, file)?)?;
        let st = SourceLoad {
            display_name,
            extra_args: KVec::new_in(&self.live),
            candidates,
            idx: 0,
            reading_host: false,
            explicit_slash: true,
            script_mode,
        };
        self.vm.frames.try_push(Frame::SourceLoad(KBox::try_new_in(st, &self.live).map_err(|(_, e)| Fail::Mem(e))?))?;
        Ok(())
    }

    #[inline(never)]
    fn finish_source_load(&mut self, st: KBox<SourceLoad>, data: KBytes) -> Result<(), Fail> {
        if st.script_mode != 0 {
            if let Some(Frame::Nested { source, .. }) = self.vm.frames.as_mut_slice().last_mut() {
                *source = Some(data);
            }
            return Ok(());
        }
        let SourceLoad { display_name, extra_args, .. } = KBox::into_inner(st);
        let label = bytes_in(&display_name, &self.scratch)?;
        self.parse_and_enter(data, &label, Some(display_name), Some(extra_args))
    }

    #[inline(never)]
    pub(super) fn step_source_load(&mut self, mut st: KBox<SourceLoad>) -> Result<Option<Step>, Fail> {
        loop {
            if st.reading_host {
                match self.step_host_read()? {
                    HostReadStep::Pending(req) => {
                        self.vm.frames.try_push(Frame::SourceLoad(st))?;
                        return Ok(Some(self.host(Pending::RedirRead, req)));
                    }
                    HostReadStep::Done => {
                        let Some(hr) = self.vm.host_read.take() else { return Ok(None); };
                        let mut data = KBytes::with_capacity_in(usize::try_from(hr.buf.len()).map_err(|_| Fail::Input)?, &self.live)?;
                        for chunk in hr.buf.chunks() { data.try_extend_from_slice(chunk)?; }
                        drop(hr);
                        self.finish_source_load(st, data)?;
                        return Ok(None);
                    }
                    HostReadStep::Err(code) => {
                        self.vm.host_read = None; st.reading_host = false; st.idx = st.idx.saturating_add(1);
                        if st.idx >= st.candidates.len() { return self.source_open_err(&st.display_name, st.explicit_slash && code == Code::IsDirectory, st.script_mode); }
                        continue;
                    }
                }
            }
            if !self.tick() { self.vm.frames.try_push(Frame::SourceLoad(st))?; return Ok(Some(Step::OutOfFuel)); }
            let Some(path) = st.candidates.get(st.idx) else { return self.source_open_err(&st.display_name, false, st.script_mode); };
            let path = bytes_in(path, &self.live)?;
            if self.shell.root.resolve_host_mount(&path).is_some() {
                if self.shell.granted(G_HOST_FS) {
                    self.vm.host_read = Some(HostRead::new(self, path, 0, HostReadKind::Source));
                    st.reading_host = true;
                } else {
                    st.idx = st.idx.saturating_add(1);
                    if st.idx >= st.candidates.len() { return self.source_open_err(&st.display_name, false, st.script_mode); }
                }
                continue;
            }
            match self.read_vfs_source(&path)? {
                Ok(data) => {
                    self.finish_source_load(st, data)?;
                    return Ok(None);
                }
                Err(is_dir) => {
                    st.idx = st.idx.saturating_add(1);
                    if st.idx >= st.candidates.len() {
                        return self.source_open_err(&st.display_name, st.explicit_slash && is_dir, st.script_mode);
                    }
                }
            }
        }
    }

    fn source_open_err(&mut self, name: &[u8], is_dir: bool, script_mode: u8) -> Result<Option<Step>, Fail> {
        if script_mode != 0 {
            if script_mode == 2 {
                let len = 4 + name.len() + b": No such file or directory\n".len();
                if !self.out_len_ok(len as u64) {
                    return Err(Fail::Output);
                }
                for part in [b"sh: ".as_slice(), name, b": No such file or directory\n"] {
                    self.write_out(Chan::Stderr, part)?;
                }
                self.last_exit = 127;
            } else {
                self.command_error(name, b"No such file or directory", 127)?;
            }
            self.retarget_marker(N_UNENTERED)?;
            return Ok(None);
        }
        let msg: &[u8] = if is_dir { b": is a directory" } else { b": No such file or directory" };
        self.diag(&[name, msg], 1)?;
        Ok(None)
    }

    fn read_vfs_source(&mut self, path: &[u8]) -> Result<Result<KBytes, bool>, Fail> {
        let info = match self.shell.root.op(Op::Stat(path)) {
            Ok(Ok_::Info(i)) if i.kind == Kind::File => i,
            Ok(Ok_::Info(_)) => return Ok(Err(true)),
            _ => return Ok(Err(false)),
        };
        let (cap, cap_fail) = self.source_read_cap();
        if info.size > cap { return Err(cap_fail); }
        let mut out = KBytes::with_capacity_in(usize::try_from(info.size).map_err(|_| Fail::Input)?, &self.live)?;
        let mut off = 0u64;
        loop {
            match self.shell.root.op(Op::ReadFile { path, offset: off, len: 65_536 }) {
                Ok(Ok_::Data(d)) => {
                    if d.is_empty() { break; }
                    off = off.checked_add(d.len() as u64).ok_or(Fail::Input)?;
                    if off > cap { return Err(self.source_read_cap().1); }
                    self.charge_work(1 + d.len() as u64 / BYTE_CHUNK as u64)?;
                    out.try_extend_from_slice(&d)?;
                    if d.len() < 65_536 { break; }
                }
                _ => return Ok(Err(false)),
            }
        }
        Ok(Ok(out))
    }
}
