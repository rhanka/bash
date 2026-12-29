//! Command scheduling with compound redirs, host-write flush, stdin lease, Step-6 `exec` (L5-3a).
use super::fdio::ActiveCmd;
use super::fdtab::{FdEntry, OpenFile};
use super::redir::{RedirPolicy, RedirSetup};
use super::*;
use crate::cmd::{CmdCtx, CmdPoll, CommandSpec};
use crate::util::bytes_in;

/// Identifies exec without a replacement command.
pub(super) fn is_redir_exec(name: Option<&[u8]>, args: &[KBytes]) -> bool {
    name == Some(b"exec") && (args.is_empty() || matches!(args, [a] if a.as_slice() == b"--"))
}

fn compound_cmd_feature(cmd: &Command) -> Option<&'static str> {
    Some(match cmd {
        Command::If { .. } => "bash:cmd:If", Command::For { .. } => "bash:cmd:For",
        Command::CStyleFor { .. } => "bash:cmd:CStyleFor", Command::While { .. } => "bash:cmd:While",
        Command::Until { .. } => "bash:cmd:Until", Command::Case { .. } => "bash:cmd:Case",
        Command::Subshell { .. } => "bash:cmd:Subshell", Command::Group { .. } => "bash:cmd:Group",
        Command::Arithmetic { .. } => "bash:cmd:ArithmeticCommand",
        Command::Conditional { .. } => "bash:cmd:ConditionalCommand",
        _ => return None,
    })
}

impl Fiber {
    /// Schedules any command and its compound-level redirections (§5.10.6).
    #[inline(never)]
    pub(super) fn schedule_cmd(&mut self, program: &Program, cmd: CmdId, in_cond: bool) -> Result<(), Fail> {
        let ast = &program.ast;
        match ast.commands[cmd.0 as usize] {
            Command::Simple(_) => return Ok(self.vm.frames.try_push(Frame::SimpleCmd(cmd))?),
            Command::FunctionDef { name, .. } => {
                let remaining = Self::name_work(ast.bytes(name).len(), self.vm.functions.len(), 2);
                return Ok(self.vm.frames.try_push(Frame::Define { def: cmd, remaining })?);
            }
            Command::Subshell { body, redirs } if !redirs.is_empty() => {
                self.hit("bash:cmd:Subshell")?;
                let parent_in_loop = self.vm.frames.iter().rev()
                    .take_while(|f| !f.is_scope_end())
                    .any(|f| matches!(f, Frame::CStyleFor(_) | Frame::ForLoop(_) | Frame::Loop { .. }));
                self.push_subshell_end(parent_in_loop)?;
                let policy = if body.is_empty() { self.last_exit = 0; RedirPolicy::Bare } else {
                    self.vm.frames.try_push(Frame::BodyCatch)?;
                    self.vm.frames.try_push(Frame::StmtList { list: body, index: 0, top: false, in_cond })?;
                    RedirPolicy::Scoped
                };
                self.push_redir_setup(redirs, policy, false)?;
                return Ok(());
            }
            _ => {}
        }
        let redirs = Self::command_redirs(ast, cmd);
        self.vm.frames.try_push(Frame::ExecCmd { cmd, in_cond })?;
        if !redirs.is_empty() {
            if let Some(feat) = compound_cmd_feature(&ast.commands[cmd.0 as usize]) { self.hit(feat)?; }
            self.push_redir_setup(redirs, RedirPolicy::Scoped, true)?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn push_redir_setup(&mut self, redirs: Span, policy: RedirPolicy, skip_cmd_hit: bool) -> Result<(), Fail> {
        let mut setup = RedirSetup::new(redirs, policy, &self.fds, &self.live);
        setup.skip_cmd_hit = skip_cmd_hit;
        Ok(self.vm.frames.try_push(Frame::RedirSetup(KBox::try_new_in(setup, &self.live).map_err(|(_, e)| e)?))?)
    }

    #[inline(never)]
    pub(super) fn push_bare_redirs(&mut self, redirs: Span) -> Result<(), Fail> {
        if redirs.is_empty() {
            self.last_exit = self.vm.last_subst_exit.unwrap_or(0);
            return Ok(());
        }
        self.push_redir_setup(redirs, RedirPolicy::Bare, false)
    }

    #[inline(always)]
    pub(super) fn invoke_kernel_cmd(&mut self, spec: &'static CommandSpec, args: KVec<KBytes>) -> Result<Flow, Fail> {
        #[cfg(feature = "split-loader")]
        {
            let required = crate::cmd::cmd_module_mask(spec.name);
            let missing = required & !self.modules_ready();
            if missing != 0 {
                if self.vm.launch.is_some() {
                    return Err(Fail::Protocol);
                }
                self.vm.launch = Some(ParkedLaunch { spec, args, required, simple: false });
                return Ok(Flow::Host(Pending::Module, HostReq::Module(missing)));
            }
        }
        self.start_loaded_cmd(spec, args)
    }

    pub(super) fn start_loaded_cmd(&mut self, spec: &'static CommandSpec, args: KVec<KBytes>) -> Result<Flow, Fail> {
        if !matches!(self.fds.std[0], FdEntry::Stdin) { self.mount_stdin()?; }
        self.start_cmd_io(ActiveCmd::Static(spec.name.as_bytes()));
        let xpg_echo = self.shopt.xpg_echo;
        let poll = match (spec.start)(&mut CmdCtx { fiber: self, xpg_echo }, args) {
            Ok(p) => p,
            Err(fail) => {
                if self.vm.io.stdin_lease.is_some() { self.unmount_stdin(); }
                self.finish_cmd_io(1);
                return Err(fail);
            }
        };
        match poll {
            CmdPoll::Done(code) => {
                if self.vm.io.stdin_lease.is_some() { self.unmount_stdin(); }
                self.last_exit = self.finish_cmd_io(code);
                if let Some(owner) = self.vm.timeout_owner.take() {
                    self.expire_timeout(owner);
                }
                Ok(Flow::Next)
            }
            CmdPoll::Yield => Ok(Flow::Yield),
            CmdPoll::Host(req) => Ok(Flow::Host(Pending::Kernel, req)),
            CmdPoll::Request { argv, stdin } => {
                self.park_request(None, argv, stdin)?;
                Ok(Flow::Next)
            }
        }
    }

    #[inline(never)]
    pub(super) fn start_builtin_io(&mut self, name: &[u8]) -> Result<(), Fail> {
        let cmd = if matches!(self.fds.std[1], FdEntry::Stdout) { ActiveCmd::None } else { ActiveCmd::Owned(bytes_in(name, &self.live)?) };
        self.start_cmd_io(cmd);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn run_builtin_io(&mut self, name: &[u8], args: &[KBytes]) -> Result<Option<Flow>, Fail> {
        self.start_builtin_io(name)?;
        match self.try_shell_builtin(name, args) {
            Ok(Some(flow)) => {
                if !matches!(flow, Flow::Host(Pending::Kernel, _) | Flow::Yield) {
                    self.last_exit = self.finish_cmd_io(self.last_exit);
                }
                Ok(Some(flow))
            }
            Ok(None) => { self.finish_cmd_io(0); Ok(None) }
            Err(e) => { self.finish_cmd_io(1); Err(e) }
        }
    }

    #[inline(never)]
    pub(super) fn setup_stage_fds(&mut self, input: Option<KChunks>, next_stage: bool, pipe_both: bool) -> Result<(), Fail> {
        if let Some(chunks) = input {
            self.fds.input = StdinMode::Stream;
            self.fds.std[0] = FdEntry::Input(OpenFile::input_in(chunks, false, &self.live)?);
        }
        if next_stage {
            let i = self.vm.pipes.len();
            self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
            self.fds.std[1] = FdEntry::Pipeline(i);
            if pipe_both { self.fds.std[2] = FdEntry::Pipeline(i); }
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn restore_redir_setup(&mut self, mut st: RedirSetup) {
        self.vm.opt.bare_ps4 = None; self.vm.opt.bare_lines.clear();
        self.fds.restore(st.undo);
        if st.var_touched { self.fds.next_var_fd = st.prior_next_var_fd; }
        reserve_scope(|| {
            st.var_credit.release_all();
            self.restore_undo(st.var_env);
        });
    }

    #[inline(never)]
    pub(super) fn finish_redirs(&mut self, mut st: RedirSetup) -> Result<(), Fail> {
        if st.skip_cmd_hit { self.vm.io.skip_cmd_hit = true; }
        match st.policy {
            RedirPolicy::Persistent => {
                if st.fd0_touched { self.fds.input = StdinMode::Descriptor; }
                self.fds.commit_persistent(st.undo);
            }
            RedirPolicy::Bare => {
                let fd0 = st.fd0_touched;
                if !self.vm.opt.bare_lines.is_empty() {
                    let ps4 = self.vm.opt.bare_ps4.take();
                    let lines = core::mem::replace(&mut self.vm.opt.bare_lines, KVec::new_in(&self.live));
                    if let Some(xst) = self.prepare_xtrace(ps4, lines)? {
                        self.vm.frames.try_push(Frame::BareFdEnd(KBox::try_new_in(st, &self.live).map_err(|(_, e)| e)?))?;
                        self.vm.frames.try_push(Frame::Xtrace(xst))?;
                        return Ok(());
                    }
                }
                self.restore_redir_setup(st);
                self.last_exit = if fd0 { 0 } else { self.vm.last_subst_exit.unwrap_or(0) };
            }
            RedirPolicy::Scoped => {
                if st.fd0_touched {
                    // Simple commands resume immediately after their redirects. A group,
                    // loop or subshell instead schedules commands that inherit its input.
                    let simple = matches!(self.vm.frames.last(), Some(Frame::SimpleResume(..)));
                    let saved = match &self.fds.std[0] {
                        FdEntry::Input(f) if st.fd0_dup => Some(f.group_pos.replace(f.pos.get())),
                        _ => None,
                    };
                    st.undo.prior_stdin = Some((self.fds.input, saved));
                    self.fds.input = match (simple, saved.is_some()) {
                        (true, true) => StdinMode::Dup,
                        (true, false) => StdinMode::Descriptor,
                        (false, true) => StdinMode::Group,
                        (false, false) => StdinMode::Stream,
                    };
                }
                if st.var_touched { self.fds.commit_vars(&mut st.undo); }
                if !st.undo.is_empty() {
                    let u = KBox::try_new_in(st.undo, &self.live).map_err(|(_, e)| e)?;
                    self.push_undo(Frame::FdRestore(u))?;
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn finish_bare_fd(&mut self, st: KBox<RedirSetup>) {
        let fd0 = st.fd0_touched;
        self.restore_redir_setup(KBox::into_inner(st));
        self.last_exit = if fd0 { 0 } else { self.vm.last_subst_exit.unwrap_or(0) };
    }

    #[inline(never)]
    pub(super) fn trace_assign_cmd(&mut self, ast: &Ast, program: &Program, builtin: &[u8], words: &[WordId], s: &mut Simple) -> Result<bool, Fail> {
        if s.name.is_some() {
            return Ok(true);
        }
        let has_subst = |parts: &[WordPart]| {
            parts.iter().any(|&p| match p {
                WordPart::CommandSubst { .. } | WordPart::ProcessSubst { .. } | WordPart::ArithExpand { .. } => true,
                WordPart::ParamExpand(i) => ast.param_expands.get(i as usize).is_some_and(|pe| pe.op.is_some()),
                WordPart::DoubleQuoted(sp) => ast.parts[sp.range()].iter().any(|&q| !matches!(q, WordPart::Literal(_) | WordPart::Escaped(_))),
                _ => false,
            })
        };
        // Flag words first: the legacy predicate count for `export`/`readonly`,
        // the declaration parse (with its kind) otherwise.
        let (consumed, print_mode, err, suppress) = if matches!(builtin, b"export" | b"readonly") {
            let mut n = 0;
            for &w in words {
                let [WordPart::Literal(lit)] = &ast.parts[ast.words[w.0 as usize].parts.range()] else { break };
                let b = ast.bytes(*lit);
                if b.len() < 2 || !matches!(b[0], b'-' | b'+') || b.contains(&b'=') || b == b"--" {
                    n += usize::from(b == b"--");
                    break;
                }
                n += 1;
            }
            (n, false, false, false)
        } else {
            let kind = super::decl::DeclKind::from_name(builtin).unwrap_or(super::decl::DeclKind::Declare);
            let mut flag_words: KVec<&[u8]> = KVec::new_in(&self.scratch);
            for &w in words {
                match &ast.parts[ast.words[w.0 as usize].parts.range()] {
                    [WordPart::Literal(lit)] => flag_words.try_push(ast.bytes(*lit))?,
                    _ => break,
                }
            }
            let (fl, c) = super::decl::parse_flag_words(kind, flag_words.as_slice());
            (c, fl.print_mode() != 0, fl.err.is_some(), fl.suppress_array)
        };
        while s.args.len() < consumed {
            let w = words[s.args.len()];
            let Some(v) = self.scalar_word_job(ast, &mut s.ev, w, true)? else { return Ok(false) };
            s.args.try_push(v)?;
        }
        if !err && print_mode && consumed < words.len() {
            // A `-p`/`-f`/`-F` listing expands its operands as fields in
            // `print_assign_operands`, which then traces the shared expansion.
            s.name = Some(bytes_in(builtin, &self.live)?);
            return Ok(true);
        }
        if err || consumed >= words.len() {
            // No operands, or an invalid option (its diagnostic follows in
            // `exec_assign_builtin`): scalar-expand the rest and trace now.
            while s.args.len() < words.len() {
                let w = words[s.args.len()];
                let parts = &ast.parts[ast.words[w.0 as usize].parts.range()];
                let arg = if let Some((name, app, _)) = split_builtin_array_arg(ast, parts, &self.scratch)?.filter(|_| has_subst(parts)) {
                    let mut b = bytes_in(&name, &self.live)?;
                    b.try_extend_from_slice(if app { b"+=(...)" } else { b"=(...)" })?;
                    b
                } else {
                    let Some(v) = self.scalar_word_job(ast, &mut s.ev, w, true)? else { return Ok(false) };
                    v
                };
                s.args.try_push(arg)?;
            }
            s.name = Some(bytes_in(builtin, &self.live)?);
            return self.trace_simple_cmd(s);
        }
        // Assign operands: expand each word once, in its apply form (fields for
        // plain words, one scalar otherwise, a placeholder for substituted
        // arrays), record the cumulative offsets, then trace. `assign_operands`
        // applies the expansions from `s.args` without expanding again.
        if s.print_base == usize::MAX {
            s.print_base = s.args.len();
            s.arg_idx = consumed;
        }
        while let Some(&w) = words.get(s.arg_idx) {
            if s.op_offsets.len() == s.arg_idx - consumed {
                s.op_offsets.try_push(s.args.len() - s.print_base)?;
            }
            let parts = &ast.parts[ast.words[w.0 as usize].parts.range()];
            let split = if suppress { None } else { split_builtin_array_arg(ast, parts, &self.scratch)? };
            match split {
                Some((name, app, _)) if has_subst(parts) => {
                    let mut b = bytes_in(&name, &self.live)?;
                    b.try_extend_from_slice(if app { b"+=(...)" } else { b"=(...)" })?;
                    s.args.try_push(b)?;
                }
                Some(_) => {
                    let Some(v) = self.scalar_word_job(ast, &mut s.ev, w, true)? else { return Ok(false) };
                    s.args.try_push(v)?;
                }
                None if assign_shaped_word(ast, parts) => {
                    let Some(v) = self.scalar_word_job(ast, &mut s.ev, w, true)? else { return Ok(false) };
                    s.args.try_push(v)?;
                }
                None => {
                    if !self.word_fields_job(ast, program, w, s)? {
                        return Ok(false);
                    }
                }
            }
            s.arg_idx += 1;
        }
        s.arg_idx = consumed;
        s.name = Some(bytes_in(builtin, &self.live)?);
        self.trace_simple_cmd(s)
    }

    pub(super) fn take_assign_arg(&mut self, ast: &Ast, w: WordId, s: &mut Simple) -> Result<Option<KBytes>, Fail> {
        if let Some(a) = s.args.get_mut(s.arg_idx) {
            return Ok(Some(core::mem::replace(a, KBytes::new_in(&self.live))));
        }
        self.scalar_word_job(ast, &mut s.ev, w, true)
    }

    fn report_host_write_err(&mut self, path: &[u8], is_err: bool, code: Code) -> Result<(), Fail> {
        if is_err {
            self.vm.io.stderr_write_err = true;
            if self.last_exit == 0 { self.last_exit = 1; }
            return Ok(());
        }
        if self.vm.io.stderr_write_err { self.last_exit = 1; return Ok(()); }
        self.redirect_error(path, code)
    }

    #[inline(never)]
    pub(super) fn flush_host_writes(&mut self) -> Result<Option<Step>, Fail> {
        if let Some((path, is_err)) = self.vm.io.host_write_inflight.take() {
            if let Err(code) = self.vm.redirect_reply.take().unwrap_or(Ok(())) {
                self.report_host_write_err(&path, is_err, code)?;
            }
        }
        while self.vm.io.host_write_idx < self.vm.io.host_writes.len() {
            if !self.tick() { return Ok(Some(Step::OutOfFuel)); }
            let idx = self.vm.io.host_write_idx;
            self.vm.io.host_write_idx += 1;
            let e = &self.vm.io.host_writes[idx];
            let (path, offset, data, is_err) = (bytes_in(&e.out.path, &self.scratch)?, e.offset, bytes_in(&e.data, &self.scratch)?, e.is_err);
            match io::write_redirect(self, &path, &data, offset, false) {
                Ok(Some(req)) => { self.vm.io.host_write_inflight = Some((bytes_in(&path, &self.live)?, is_err)); return Ok(Some(self.host(Pending::Redirect, req))); }
                Ok(None) => {}
                Err(code) => self.report_host_write_err(&path, is_err, code)?,
            }
        }
        self.vm.io.host_writes.clear(); self.vm.io.host_write_idx = 0;
        if matches!(self.vm.io.active_cmd, ActiveCmd::None) { self.vm.io.stderr_write_err = false; }
        Ok(None)
    }
}
