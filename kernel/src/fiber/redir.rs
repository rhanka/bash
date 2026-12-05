//! Redirections (L4-3): targets expand after the command words (`ambiguous redirect`, `failglob`,
//! substitutions), then each redirection applies in order. Undo frames go below the command's
//! continuation frame so they run once it ends. Any form not listed here fails closed.
use super::*;
use crate::fs::{BatchOk, Ok_, Op};

/// `targets` slots naming the shell's own stdout and stderr (for `2>&1` without a pipe).
pub(crate) const OUT_SLOT: usize = usize::MAX;
pub(crate) const ERR_SLOT: usize = usize::MAX - 1;

pub(super) struct RedirSetup {
    redirs: Span,
    idx: usize,
    ev: Option<KBox<WordEval>>,
    /// An output file whose host-mount open is in flight: path and redirected fds.
    opening: Option<(KBytes, [bool; 2])>,
    /// An input file whose host-mount read is in flight.
    reading: Option<KBytes>,
    /// A `noclobber` host stat in flight: path and redirected fds.
    checking: Option<(KBytes, [bool; 2])>,
    /// The expanded target word, as diagnostics print it.
    operand: Option<KBytes>,
}

impl RedirSetup {
    pub(super) fn new(redirs: Span) -> Self {
        Self { redirs, idx: 0, ev: None, opening: None, reading: None, checking: None, operand: None }
    }
}

enum Fail2 {
    Fatal(Fail),
    Message(KBytes),
}

impl From<Fail> for Fail2 {
    fn from(f: Fail) -> Self {
        Self::Fatal(f)
    }
}

impl From<MemError> for Fail2 {
    fn from(e: MemError) -> Self {
        Self::Fatal(e.into())
    }
}

impl Fiber {
    /// Inserts an undo frame below the continuation (the top frame).
    fn push_undo(&mut self, frame: Frame) -> Result<(), Fail> {
        let at = self.vm.frames.len().saturating_sub(1);
        Ok(self.vm.frames.try_insert(at, frame)?)
    }

    pub(super) fn step_redirs(&mut self, ast: &Ast, mut st: KBox<RedirSetup>) -> Result<Option<Step>, Fail> {
        loop {
            match self.redir_one(ast, &mut st) {
                Ok(Some(true)) => st.idx += 1,
                Ok(Some(false)) => return Ok(None),
                Ok(None) => {
                    let req = self.vm.subst_req.take();
                    let host = self.vm.host_req.take();
                    let reading = st.reading.is_some() || st.checking.is_some();
                    self.vm.frames.try_push(Frame::RedirSetup(st))?;
                    if let Some(part) = req {
                        self.start_subst(ast, part, 2)?;
                        return Ok(None);
                    }
                    let Some(req) = host else { return Ok(Some(Step::OutOfFuel)) };
                    let pending = match () {
                        _ if self.vm.glob_miss.is_some() => Pending::Glob,
                        _ if reading => Pending::RedirRead,
                        _ => Pending::Redirect,
                    };
                    return Ok(Some(self.host(pending, req)));
                }
                Err(Fail2::Fatal(f)) => return Err(f),
                Err(Fail2::Message(msg)) => {
                    self.vm.frames.pop();
                    self.write_out(Chan::Stderr, &msg)?;
                    self.last_exit = 1;
                    return Ok(None);
                }
            }
        }
    }

    /// Applies redirection `st.idx`: `Some(true)` done, `Some(false)` no more, `None` suspended.
    fn redir_one(&mut self, ast: &Ast, st: &mut RedirSetup) -> Result<Option<bool>, Fail2> {
        if let Some(path) = st.reading.take() {
            match self.vm.read_reply.take().unwrap_or(Err(Code::Io)) {
                Ok(data) if data.len() as u64 > self.shell.lim.vals[crate::limits::I_INPUT_BYTES] => return Err(Fail::Input.into()),
                Ok(data) => self.redirect_stdin(&data, false)?,
                Err(code) => return Err(Fail2::Message(open_error(st.operand.as_deref().unwrap_or(&path), code, &self.live)?)),
            }
            return Ok(Some(true));
        }
        if let Some((path, fds)) = st.checking.take() {
            // Only a missing target or a directory may be opened; any other failure counts as
            // existing, so the check fails closed.
            if !matches!(self.vm.read_reply.take(), Some(Err(Code::NotFound | Code::IsDirectory))) {
                return Err(Fail2::Message(clobber_error(st.operand.as_deref().unwrap_or(&path), &self.live)?));
            }
            return self.open_out(st, path, fds, true);
        }
        if let Some((path, fds)) = st.opening.take() {
            match self.vm.redirect_reply.take().unwrap_or(Ok(())) {
                Ok(()) => self.redirect_out(path, fds)?,
                Err(code) => return Err(Fail2::Message(open_error(st.operand.as_deref().unwrap_or(&path), code, &self.live)?)),
            }
            return Ok(Some(true));
        }
        let Some(&r) = ast.redirs[st.redirs.range()].get(st.idx) else { return Ok(Some(false)) };
        let fd = r.fd.unwrap_or(if matches!(r.op, RedirOp::In | RedirOp::HereStr | RedirOp::DupIn) { 0 } else { 1 });
        if r.fd_var.is_some() || fd > 2 {
            return Err(self.unsupported());
        }
        let word = match r.target {
            RedirTarget::HereDoc { content, quoted, .. } if fd == 0 => {
                let text = if quoted {
                    let mut text = KBytes::new_in(&self.live);
                    for &part in &ast.parts[ast.words[content.0 as usize].parts.range()] {
                        if let WordPart::Literal(s) = part {
                            text.try_extend_from_slice(ast.bytes(s))?;
                        }
                    }
                    text
                } else {
                    let job = self.word_job(ast, &mut st.ev, |f| f.start_scalar(ast, Src::Word(content), false, false))?;
                    let Some(mut ev) = job else { return Ok(None) };
                    ev.take_scalar(self)
                };
                self.redirect_stdin(&text, false)?;
                return Ok(Some(true));
            }
            RedirTarget::Word(w) => w,
            RedirTarget::HereDoc { .. } => return Err(self.unsupported()),
        };
        match r.op {
            RedirOp::HereStr if fd == 0 => {
                let job = self.word_job(ast, &mut st.ev, |f| f.start_scalar(ast, Src::Word(word), false, false))?;
                let Some(mut ev) = job else { return Ok(None) };
                let text = ev.take_scalar(self);
                self.redirect_stdin(&text, true)?;
            }
            RedirOp::DupOut | RedirOp::DupIn if fd > 0 => {
                let to = self.eval_scalar(ast, Src::Word(word), false, false)?;
                let to = match to.as_slice() {
                    b"1" => self.vm.targets[0].unwrap_or(OUT_SLOT),
                    b"2" => self.vm.targets[1].unwrap_or(ERR_SLOT),
                    _ => return Err(self.unsupported()),
                };
                self.push_undo(Frame::Targets(self.vm.targets))?;
                self.vm.targets[fd as usize - 1] = Some(to);
            }
            RedirOp::In if fd == 0 => {
                let Some((path, operand)) = self.redirect_path(ast, word, &mut st.ev)? else { return Ok(None) };
                st.operand = Some(operand);
                let operand = st.operand.as_deref().unwrap_or_default();
                if let Some((mount, rest)) = self.shell.root.resolve_host_mount(&path) {
                    let len = self.shell.lim.vals[crate::limits::I_INPUT_BYTES].saturating_add(1).min(u32::MAX as u64) as u32;
                    let mut ops = KVec::new_in(&self.live);
                    ops.try_push(BatchOp::ReadFile { path: bytes_in(rest, &self.live)?, offset: 0, len })?;
                    match self.host_fs_batch(mount, ops) {
                        Ok(req) => self.vm.host_req = Some(req),
                        Err(code) => return Err(Fail2::Message(open_error(operand, code, &self.live)?)),
                    }
                    st.reading = Some(path);
                    return Ok(None);
                }
                let data = self.read_redirect(&path, operand)?;
                self.redirect_stdin(&data, false)?;
            }
            RedirOp::Out | RedirOp::Clobber | RedirOp::Append | RedirOp::AndOut | RedirOp::AndAppend if fd > 0 => {
                let Some((path, operand)) = self.redirect_path(ast, word, &mut st.ev)? else { return Ok(None) };
                st.operand = Some(operand);
                let operand = st.operand.as_deref().unwrap_or_default();
                let both = matches!(r.op, RedirOp::AndOut | RedirOp::AndAppend);
                let fds = [both || fd == 1, both || fd == 2];
                if path.as_slice() == b"/dev/null" {
                    self.redirect_out(KBytes::new_in(&self.live), fds)?;
                    return Ok(Some(true));
                }
                if self.opts.noclobber && matches!(r.op, RedirOp::Out | RedirOp::AndOut) {
                    // Any existing non-directory counts; a host-mount target is probed by a stat.
                    if let Some((mount, rest)) = self.shell.root.resolve_host_mount(&path) {
                        let mut ops = KVec::new_in(&self.live);
                        ops.try_push(BatchOp::Stat(bytes_in(rest, &self.live)?))?;
                        if let Ok(req) = self.host_fs_batch(mount, ops) {
                            self.vm.host_req = Some(req);
                            st.checking = Some((path, fds));
                            return Ok(None);
                        }
                    } else if matches!(self.shell.root.op(Op::Stat(&path)), Ok(Ok_::Info(i)) if i.kind != Kind::Dir) {
                        return Err(Fail2::Message(clobber_error(operand, &self.live)?));
                    }
                }
                let truncate = !matches!(r.op, RedirOp::Append | RedirOp::AndAppend);
                return self.open_out(st, path, fds, truncate);
            }
            _ => return Err(self.unsupported()),
        }
        Ok(Some(true))
    }

    /// Opens an output target (VFS now, or a host-mount open in flight).
    fn open_out(&mut self, st: &mut RedirSetup, path: KBytes, fds: [bool; 2], truncate: bool) -> Result<Option<bool>, Fail2> {
        match io::write_redirect(self, &path, b"", truncate) {
            Ok(None) => self.redirect_out(path, fds)?,
            Ok(Some(req)) => {
                st.opening = Some((path, fds));
                self.vm.host_req = Some(req);
                return Ok(None);
            }
            Err(code) => return Err(Fail2::Message(open_error(st.operand.as_deref().unwrap_or(&path), code, &self.live)?)),
        }
        Ok(Some(true))
    }

    /// Stores the data (or error) of a host-mount input redirection.
    pub(crate) fn complete_read(&mut self, o: Outcome<'_>) {
        let reply = match o {
            Outcome::Fs(batch) => match batch.at(0) {
                Some(Ok(BatchOk::Data(d))) => bytes_in(d, &self.live).map_err(|_| Code::Io),
                Some(Ok(BatchOk::Info(st))) if matches!(st.kind, HostKind::Directory) => Err(Code::IsDirectory),
                Some(Ok(BatchOk::Info(_))) => Ok(KBytes::new_in(&self.live)),
                Some(Err((code, _))) => Err(code),
                _ => Err(Code::Io),
            },
            _ => Err(Code::Permission),
        };
        self.vm.read_reply = Some(reply);
    }

    fn unsupported(&self) -> Fail2 {
        match bytes_in(b"bash: redirection: not supported\n", &self.live) {
            Ok(msg) => Fail2::Message(msg),
            Err(e) => Fail2::Fatal(e.into()),
        }
    }

    /// Expands a target to one absolute path; several words or matches are ambiguous.
    fn redirect_path(&mut self, ast: &Ast, word: WordId, slot: &mut Option<KBox<WordEval>>) -> Result<Option<(KBytes, KBytes)>, Fail2> {
        let target = match self.expand_redirect_target(ast, word, slot) {
            Ok(Some(t)) => t,
            Ok(None) => return Ok(None),
            Err(Fail::Failglob(val)) => {
                let mut msg = bytes_in(b"bash: no match: ", &self.live)?;
                msg.try_extend_from_slice(&val)?;
                msg.try_push(b'\n')?;
                return Err(Fail2::Message(msg));
            }
            Err(Fail::AmbiguousRedirect(raw)) => {
                let mut msg = bytes_in(b"bash: ", &self.live)?;
                msg.try_extend_from_slice(&raw)?;
                msg.try_extend_from_slice(b": ambiguous redirect\n")?;
                return Err(Fail2::Message(msg));
            }
            Err(f) => return Err(f.into()),
        };
        // A target fits the pilot word cap.
        if target.len() > 1024 {
            return Err(Fail::TargetLength.into());
        }
        let cwd = if target.starts_with(b"/") { b"/".as_slice() } else { &self.cwd };
        self.charge_work((cwd.len() + target.len()) as u64 / BYTE_CHUNK as u64 + 1)?;
        match self.shell.root.resolve(cwd, &target) {
            Ok(path) if !target.contains(&0) => Ok(Some((path, target))),
            Ok(_) | Err(_) => Err(Fail2::Message(open_error(&target, Code::NotFound, &self.live)?)),
        }
    }

    /// `expand_redirect_target`: the single word a redirect target expands to. Several words
    /// (`Fail::AmbiguousRedirect` with the source text) or several glob matches (with the value)
    /// are ambiguous; no match is `Fail::Failglob` under `failglob`, else the unescaped value.
    pub(super) fn expand_redirect_target(&mut self, ast: &Ast, word: WordId, slot: &mut Option<KBox<WordEval>>) -> Result<Option<KBytes>, Fail> {
        if slot.is_none() {
            self.vm.glob_cache.clear();
            if crate::fiber::brace::word_has_brace(ast, word) {
                return Err(Fail::AmbiguousRedirect(raw_word(ast, word, &self.live)?));
            }
        }
        let job = self.word_job(ast, slot, |f| f.start_fields(ast, Src::Word(word)))?;
        let Some(ev) = job else { return Ok(None) };
        let mut vals = KVec::new_in(&self.live);
        let noglob = core::mem::replace(&mut self.opts.noglob, true);
        let r = self.finish_fields(ast, &ev.segs, &mut vals, false);
        self.opts.noglob = noglob;
        r?;
        let (Some(val), 1) = (vals.pop(), vals.len() + 1) else {
            return Err(Fail::AmbiguousRedirect(raw_word(ast, word, &self.live)?));
        };
        let parts = &ast.parts[ast.words[word.0 as usize].parts.range()];
        let quoted = ev.segs.iter().any(|s| s.kind == crate::fiber::param::Kind::Quoted)
            || parts.iter().any(|p| matches!(p, WordPart::ProcessSubst { .. }));
        if noglob || quoted || !crate::fiber::glob_walk::has_glob(&val, self.shopt.extglob) {
            return Ok(Some(val));
        }
        let mut found = KVec::new_in(&self.live);
        let mark = self.vm.glob_ops;
        if let Err(f) = self.glob_walk(&val, &mut found) {
            if matches!(f, Fail::GlobHost) {
                self.vm.glob_ops = mark;
                *slot = Some(KBox::try_new_in(ev, &self.live).map_err(|(_, e)| e)?);
                return Ok(None);
            }
            return Err(f);
        }
        match found.len() {
            1 => Ok(found.pop()),
            0 if self.shopt.failglob => Err(Fail::Failglob(val)),
            0 => {
                let mut out = KBytes::new_in(&self.live);
                crate::fiber::glob_walk::unescape(&val, &mut out)?;
                Ok(Some(out))
            }
            _ => Err(Fail::AmbiguousRedirect(val)),
        }
    }

    fn redirect_stdin(&mut self, data: &[u8], newline: bool) -> Result<(), Fail> {
        let mut input = KChunks::new_in(&self.live);
        input.try_append(data)?;
        if newline {
            input.try_append(b"\n")?;
        }
        let prior = core::mem::replace(&mut self.stdin, input);
        self.push_undo(Frame::RestoreStdin(prior))
    }

    /// Captures fds into a pipe flushed to `path` once the command ends (`""`: discarded).
    fn redirect_out(&mut self, path: KBytes, fds: [bool; 2]) -> Result<(), Fail> {
        let prior = self.vm.targets;
        let pipe = self.vm.pipes.len();
        self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
        for (slot, on) in self.vm.targets.iter_mut().zip(fds) {
            if on {
                *slot = Some(pipe);
            }
        }
        self.push_undo(Frame::RedirectWrite { path, prior, written: 0 })
    }

    fn read_redirect(&mut self, path: &[u8], operand: &[u8]) -> Result<KBytes, Fail2> {
        if path == b"/dev/null" {
            return Ok(KBytes::new_in(&self.live));
        }
        let root = &self.shell.root;
        let size = match root.op(crate::fs::Op::Stat(path)) {
            Ok(crate::fs::Ok_::Info(st)) if st.kind == Kind::File => st.size,
            Ok(_) => return Err(Fail2::Message(open_error(operand, Code::IsDirectory, &self.live)?)),
            Err(code) => return Err(Fail2::Message(open_error(operand, code, &self.live)?)),
        };
        if size > self.shell.lim.vals[crate::limits::I_INPUT_BYTES] {
            return Err(Fail::Input.into());
        }
        self.charge_work(1 + size / BYTE_CHUNK as u64)?;
        match root.op(crate::fs::Op::ReadFile { path, offset: 0, len: size as u32 }) {
            Ok(crate::fs::Ok_::Data(d)) => Ok(bytes_in(&d, &self.live)?),
            _ => Err(Fail2::Message(open_error(operand, Code::Io, &self.live)?)),
        }
    }
}

fn clobber_error(path: &[u8], b: &Budget) -> Result<KBytes, Fail> {
    let mut msg = bytes_in(b"bash: ", b)?;
    msg.try_extend_from_slice(path)?;
    msg.try_extend_from_slice(b": cannot overwrite existing file\n")?;
    Ok(msg)
}

fn open_error(path: &[u8], code: Code, b: &Budget) -> Result<KBytes, Fail> {
    let message: &[u8] = match code {
        Code::IsDirectory => b": Is a directory\n",
        Code::NotDirectory => b": Not a directory\n",
        Code::NotFound => b": No such file or directory\n",
        _ => b": cannot write file\n",
    };
    let mut out = bytes_in(b"bash: ", b)?;
    out.try_extend_from_slice(path)?;
    out.try_extend_from_slice(message)?;
    Ok(out)
}

/// Source-like text of a word for diagnostics (`$x`, `/r/f*`, `"a b"`).
fn raw_word(ast: &Ast, word: WordId, b: &Budget) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(b);
    let mut stack = KVec::new_in(b);
    stack.try_push((ast.words[word.0 as usize].parts, 0usize, false))?;
    while let Some((span, i, dq)) = stack.pop() {
        let Some(&part) = ast.parts[span.range()].get(i) else {
            if dq {
                out.try_push(b'"')?;
            }
            continue;
        };
        stack.try_push((span, i + 1, dq))?;
        match part {
            WordPart::Literal(s) | WordPart::Glob { pattern: s } => out.try_extend_from_slice(ast.bytes(s))?,
            WordPart::SingleQuoted(s) | WordPart::AnsiCQuoted(s) => {
                out.try_push(b'\'')?;
                out.try_extend_from_slice(ast.bytes(s))?;
                out.try_push(b'\'')?;
            }
            WordPart::Escaped(s) => {
                out.try_push(b'\\')?;
                out.try_extend_from_slice(ast.bytes(s))?;
            }
            WordPart::DoubleQuoted(inner) => {
                out.try_push(b'"')?;
                stack.try_push((inner, 0, true))?;
            }
            WordPart::ParamExpand(i) => {
                let pe = ast.param_expands[i as usize];
                let name = ast.bytes(pe.parameter);
                let plain = pe.op.is_none() && (identifier(name) || name.len() == 1);
                out.try_extend_from_slice(if plain { b"$" } else { b"${" })?;
                out.try_extend_from_slice(name)?;
                if !plain {
                    out.try_push(b'}')?;
                }
            }
            WordPart::TildeExpand { user } => {
                out.try_push(b'~')?;
                if let Some(u) = user {
                    out.try_extend_from_slice(ast.bytes(u))?;
                }
            }
            WordPart::BraceExpand(span) => crate::fiber::brace::reconstruct_brace_literal(ast, span, b, &mut out)?,
            WordPart::CommandSubst { .. } => out.try_extend_from_slice(b"$(...)")?,
            WordPart::ProcessSubst { output, .. } => out.try_extend_from_slice(if output { b">(...)" } else { b"<(...)" })?,
            WordPart::ArithExpand { raw, .. } => {
                out.try_extend_from_slice(b"$((")?;
                out.try_extend_from_slice(ast.bytes(raw))?;
                out.try_extend_from_slice(b"))")?;
            }
        }
    }
    Ok(out)
}
