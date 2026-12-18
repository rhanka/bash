//! L5-3a/L5-3b redirection helpers: dup/move/close, `/dev/*` paths, open-time file setup.
use super::fdtab::{FdEntry, OpenFile};
use super::redir::{open_error, Fail2, RedirPolicy, RedirSetup};
use super::*;
use crate::util::parse_u64;

impl Fiber {
    pub(super) fn apply_dup(&mut self, ast: &Ast, st: &mut RedirSetup, is_in: bool, default_fd: bool, fd: u32, to: KBytes) -> Result<Option<bool>, Fail2> {
        let (persistent, cap, is_var) = (st.policy == RedirPolicy::Persistent, self.shell.lim.vals[super::array::I_FILE_DESC], st.cur_var.is_some());
        if to.as_slice() == b"-" {
            let target = if let Some(vs) = st.cur_var {
                let Some(val) = self.scalar(ast.bytes(vs))? else { return Ok(Some(true)) };
                if val.is_empty() { return Ok(Some(true)); }
                let Some(n) = parse_u64(&val).filter(|&v| v < u32::MAX as u64).map(|v| v as u32) else {
                    return Err(Fail2::Message(bad_fd_error(&val, &self.live)?));
                };
                st.var_touched = true;
                n
            } else { fd };
            self.fds.close_tagged(target, persistent, is_var, &mut st.undo)?;
            if target == 0 { st.fd0_touched = true; }
            return Ok(Some(true));
        }
        if let Some(vs) = st.cur_var { self.check_fd_var_writable(ast.bytes(vs))?; }
        let (digits, is_move) = match to.strip_suffix(b"-") { Some(d) if !d.is_empty() => (d, true), _ => (to.as_slice(), false) };
        if !digits.is_empty() && digits.iter().all(u8::is_ascii_digit) {
            let Some(src) = parse_u64(digits).filter(|&v| v < u32::MAX as u64).map(|v| v as u32) else {
                return Err(Fail2::Message(bad_fd_error(digits, &self.live)?));
            };
            let Some(entry) = self.fds.get(src).cloned().filter(|e| if is_in { e.is_readable() } else { e.is_writable() }) else {
                return Err(Fail2::Message(bad_fd_error(digits, &self.live)?));
            };
            let target = if is_var { self.fds.alloc_var_fd(is_move && src >= 3, cap)? } else {
                self.fds.check_cap(fd, is_move && src >= 3 && src != fd, persistent, cap)?;
                fd
            };
            if target == 0 && src == 0 && self.fds.grouped() { return Ok(Some(true)); }
            self.set_fd_entry(ast, st, target, entry)?;
            if target == 0 { st.fd0_dup = src >= 3; }
            if is_move && src != target { self.fds.close(src, persistent, &mut st.undo)?; }
            if target == 0 || (is_move && src == 0) { st.fd0_touched = true; }
            return Ok(Some(true));
        }
        if is_in { return Err(Fail2::Message(ambiguous_error(&to, &self.live)?)); }
        let target = if is_var { self.fds.alloc_var_fd(false, cap)? } else { fd };
        let path = self.resolve_redir_target(&to)?;
        self.apply_out_file(ast, st, path, to, target, default_fd, false, self.opts.noclobber)
    }

    pub(super) fn try_dev_input(&mut self, ast: &Ast, st: &mut RedirSetup, path: &[u8], fd: u32) -> Result<bool, Fail2> {
        match path {
            b"/dev/null" => self.set_fd_entry(ast, st, fd, FdEntry::Null)?,
            b"/dev/zero" | b"/dev/random" | b"/dev/urandom" => self.install_input(ast, st, fd, b"", false, true)?,
            b"/dev/stdin" if fd == 0 && self.fds.grouped() => return Ok(true),
            b"/dev/stdin" => {
                let e = self.fds.get(0).cloned().filter(FdEntry::is_readable)
                    .ok_or_else(|| bad_fd_error(b"0", &self.live).map_or_else(Fail2::Fatal, Fail2::Message))?;
                self.set_fd_entry(ast, st, fd, e)?;
            }
            _ => return Ok(false),
        }
        if fd == 0 { st.fd0_touched = true; }
        Ok(true)
    }

    pub(super) fn try_dev_output(&mut self, ast: &Ast, st: &mut RedirSetup, path: &[u8], fd: u32, both: bool) -> Result<bool, Fail2> {
        match path {
            b"/dev/null" => self.set_out_entry(ast, st, fd, both, FdEntry::Null)?,
            b"/dev/stdout" | b"/dev/stderr" => {
                let src = if path == b"/dev/stdout" { 1 } else { 2 };
                let e = self.fds.get(src).cloned().filter(FdEntry::is_writable)
                    .ok_or_else(|| bad_fd_error(if src == 1 { b"1" } else { b"2" }, &self.live).map_or_else(Fail2::Fatal, Fail2::Message))?;
                self.set_out_entry(ast, st, fd, both, e)?;
            }
            b"/dev/full" => return Err(Fail2::Message(diag_msg(b"/dev/full", b": No space left on device\n", &self.live)?)),
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn check_out_cap(&self, fd: u32, both: bool, persistent: bool) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[super::array::I_FILE_DESC];
        if !both { return self.fds.check_cap(fd, false, persistent, cap); }
        let adds = if persistent { usize::from((self.fds.persistent_std & 2) == 0) + usize::from((self.fds.persistent_std & 4) == 0) } else { 0 };
        if (self.fds.open_count() + adds) as u64 > cap { Err(Fail::FdLimit(cap)) } else { Ok(()) }
    }

    #[inline(never)]
    pub(super) fn set_fd_entry(&mut self, ast: &Ast, st: &mut RedirSetup, fd: u32, entry: FdEntry) -> Result<(), Fail> {
        let persistent = st.policy == RedirPolicy::Persistent;
        if fd == 0 { st.fd0_dup = false; }
        self.fds.set_tagged(fd, entry, persistent, st.cur_var.is_some(), &mut st.undo)?;
        if let Some(vs) = st.cur_var { self.bind_fd_var(ast.bytes(vs), fd, st)?; }
        Ok(())
    }

    pub(super) fn set_out_entry(&mut self, ast: &Ast, st: &mut RedirSetup, fd: u32, both: bool, entry: FdEntry) -> Result<(), Fail> {
        let persistent = st.policy == RedirPolicy::Persistent;
        if both {
            self.fds.set(1, entry.clone(), persistent, &mut st.undo)?;
            self.fds.set(2, entry, persistent, &mut st.undo)?;
        } else {
            self.set_fd_entry(ast, st, fd, entry)?;
            if fd == 0 { st.fd0_touched = true; }
        }
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn install_output(&mut self, ast: &Ast, st: &mut RedirSetup, path: KBytes, fd: u32, both: bool, append: bool, host_mount: bool) -> Result<(), Fail> {
        let persistent = st.policy == RedirPolicy::Persistent;
        let explicit = host_mount && (persistent || self.fds.mark_shared_output(&path));
        let out = OpenFile::new_in(path, KChunks::new_in(&self.live), append, host_mount, explicit, false, &self.live)?;
        self.set_out_entry(ast, st, fd, both, FdEntry::Output(out))
    }

    pub(super) fn install_input_chunks(&mut self, ast: &Ast, st: &mut RedirSetup, fd: u32, chunks: KChunks, device: bool) -> Result<(), Fail> {
        let entry = FdEntry::Input(OpenFile::input_in(chunks, device, &self.live)?);
        self.set_fd_entry(ast, st, fd, entry)?;
        if fd == 0 { st.fd0_touched = true; }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn install_input(&mut self, ast: &Ast, st: &mut RedirSetup, fd: u32, data: &[u8], newline: bool, device: bool) -> Result<(), Fail> {
        // A here-doc body is a byte stream: a generated lone surrogate takes its byte form here.
        let encoded = self.encode_surrogates(data)?;
        let data = match &encoded { Some(bytes) => bytes.as_slice(), None => data };
        let mut chunks = KChunks::new_in(&self.live);
        chunks.try_append(data)?;
        if newline { chunks.try_append(b"\n")?; }
        self.install_input_chunks(ast, st, fd, chunks, device)
    }

    #[inline(never)]
    pub(super) fn resolve_redir_target(&mut self, target: &[u8]) -> Result<KBytes, Fail2> {
        if target.len() > 1024 { return Err(Fail::TargetLength.into()); }
        if target.contains(&0) {
            let mut clean = KBytes::with_capacity_in(target.len(), &self.live)?;
            for &b in target { if b != 0 { clean.try_push(b)?; } }
            return Err(Fail2::Message(open_error(&clean, Code::NotFound, 0, &self.live)?));
        }
        let cwd = if target.starts_with(b"/") { b"/".as_slice() } else { &self.cwd };
        self.charge_work((cwd.len() + target.len()) as u64 / BYTE_CHUNK as u64 + 1)?;
        self.shell.root.resolve(cwd, target)
            .map_err(|_| open_error(target, Code::NotFound, 0, &self.live).map_or_else(Fail2::Fatal, Fail2::Message))
    }
}

pub(super) fn strip_leading_tabs(src: &[u8], b: &Budget) -> Result<KBytes, Fail> {
    let (mut out, mut start) = (KBytes::with_capacity_in(src.len(), b)?, true);
    for &c in src { if start && c == b'\t' { continue; } start = c == b'\n'; out.try_push(c)?; }
    Ok(out)
}
pub(super) fn bad_fd_error(fd: &[u8], b: &Budget) -> Result<KBytes, Fail> { diag_msg(fd, b": Bad file descriptor\n", b) }
pub(super) fn ambiguous_error(w: &[u8], b: &Budget) -> Result<KBytes, Fail> { diag_msg(w, b": ambiguous redirect\n", b) }
#[inline(never)]
pub(super) fn diag_msg(head: &[u8], tail: &[u8], b: &Budget) -> Result<KBytes, Fail> {
    let mut out = bytes_in(b"bash: ", b)?; out.try_extend_from_slice(head)?; out.try_extend_from_slice(tail)?; Ok(out)
}
