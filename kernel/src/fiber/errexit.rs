//! `PIPESTATUS`, `errexit`, compound-body error containment & unwind matrix (§5.8).
use super::super::super::expand::number;
use super::super::*;
use super::XtraceState;

pub(in super::super::super) struct OptState {
    pub(in super::super) errexit_safe: bool, pub(in super::super) pipe_vals: KVec<u32>, pub(in super::super) pipe_starts: KVec<u32>,
    pub(in super::super) xtrace_req: Option<KBox<XtraceState>>, pub(in super::super) bare_ps4: Option<KBytes>, pub(in super::super) bare_lines: KVec<KBytes>,
}
impl OptState {
    pub(in super::super) fn new(live: &Budget) -> Self {
        Self { errexit_safe: false, pipe_vals: KVec::new_in(live), pipe_starts: KVec::new_in(live), xtrace_req: None, bare_ps4: None, bare_lines: KVec::new_in(live) }
    }
}
impl Fiber {
    /// Dynamic `in_cond` for function calls from the enclosing pipeline/stage frame (§5.8.1).
    pub(in super::super) fn cur_in_cond(&self) -> bool {
        for f in self.vm.frames.iter().rev() {
            match f {
                Frame::PipelineEnd { in_cond, negated, .. } => return *in_cond || *negated,
                Frame::StageEnd(e) => return e.in_cond, Frame::SubstEnd(_) | Frame::Nested { .. } => return false, _ => {}
            }
        }
        false
    }

    pub(in super::super) fn start_pipe(&mut self, ast: &Ast, pipe: super::super::syntax::Pipeline) -> Result<u8, Fail> {
        self.vm.opt.errexit_safe = false;
        self.traps.clear_err_fired();
        if pipe.commands.len() > 1 { self.vm.opt.pipe_starts.try_push(self.vm.opt.pipe_vals.len() as u32)?; return Ok(2); }
        let is_simple = ast.cmd_lists.get(pipe.commands.start as usize)
            .and_then(|c| ast.commands.get(c.0 as usize)).is_some_and(|c| matches!(c, Command::Simple(_)));
        Ok(u8::from(is_simple))
    }

    #[inline(never)]
    pub(crate) fn materialize_pipestatus(&mut self) -> Result<(), Fail> {
        let Some(code) = self.arrays.pipestatus.take() else { return Ok(()); };
        if let Some(pos) = self.env.position(b"PIPESTATUS") { self.env.remove_at(pos); }
        let mut elems = KVec::with_capacity_in(1, &self.live)?;
        elems.try_push((0u64, bytes_in(number(i64::from(code)).bytes(), &self.live)?))?;
        self.arrays.arrays.try_insert(bytes_in(b"PIPESTATUS", &self.live)?, ShellArray::Indexed(elems))?;
        self.arrays.pipestatus_dirty = true;
        Ok(())
    }

    #[inline(never)]
    fn clear_pipestatus_materialized(&mut self) {
        if let Some(pos) = self.env.position(b"PIPESTATUS") { self.env.remove_at(pos); }
        self.arrays.arrays.remove(b"PIPESTATUS".as_slice());
        self.arrays.pipestatus_dirty = false;
    }

    #[inline(never)]
    pub(in super::super) fn record_stage_exit(&mut self, code: i32, abort: bool) -> Result<(), Fail> {
        let Some(&start) = self.vm.opt.pipe_starts.last() else { return Ok(()); };
        if abort { let _ = self.vm.opt.pipe_starts.pop(); self.vm.opt.pipe_vals.truncate(start as usize); return Ok(()); }
        if self.vm.opt.pipe_vals.len().saturating_sub(start as usize) as u64 >= self.shell.lim.vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
        Ok(self.vm.opt.pipe_vals.try_push(code as u32)?)
    }

    #[inline(never)]
    fn finish_multi_pipeline(&mut self, start: usize) -> Result<(), Fail> {
        let len = self.vm.opt.pipe_vals.len().saturating_sub(start);
        if len as u64 > self.shell.lim.vals[I_ARRAY_ELEMENTS] { self.vm.opt.pipe_vals.truncate(start); return Err(Fail::Elements); }
        self.arrays.pipestatus = None;
        if let Some(pos) = self.env.position(b"PIPESTATUS") { self.env.remove_at(pos); }
        let mut elems = KVec::with_capacity_in(len, &self.live)?;
        let mut pipe_exit = 0i32;
        for idx in 0..len {
            let s = self.vm.opt.pipe_vals.get(start.saturating_add(idx)).copied().unwrap_or(0) as i32;
            if self.opts.pipefail { if s != 0 { pipe_exit = s; } } else { pipe_exit = s; }
            elems.try_push((idx as u64, bytes_in(number(i64::from(s)).bytes(), &self.live)?))?;
        }
        self.vm.opt.pipe_vals.truncate(start);
        self.arrays.arrays.try_insert(bytes_in(b"PIPESTATUS", &self.live)?, ShellArray::Indexed(elems))?;
        self.arrays.pipestatus_dirty = true; self.last_exit = pipe_exit; Ok(())
    }
    pub(in super::super) fn finish_pipeline_end(&mut self, pipe_kind: u8, negated: bool, in_cond: bool, is_last: bool) -> Result<bool, Fail> {
        if pipe_kind == 2 { if let Some(start) = self.vm.opt.pipe_starts.pop() { self.finish_multi_pipeline(start as usize)?; } }
        else if pipe_kind == 1 {
            if self.shell.lim.vals[I_ARRAY_ELEMENTS] == 0 { return Err(Fail::Elements); }
            if self.arrays.pipestatus_dirty { self.clear_pipestatus_materialized(); }
            self.arrays.pipestatus = Some(self.last_exit);
        }
        if negated { self.last_exit = i32::from(self.last_exit == 0); self.vm.opt.errexit_safe = true; }
        if is_last && !in_cond && self.last_exit != 0 && !self.vm.opt.errexit_safe {
            if self.traps.can_fire_err(self.vm.call_depth) {
                self.fire_trap(true, self.opts.errexit)?;
                return Ok(true);
            }
            if self.opts.errexit { return self.trigger_errexit().map(|()| true); }
        }
        Ok(false)
    }

    #[inline(never)]
    pub(in super::super) fn trigger_errexit(&mut self) -> Result<(), Fail> {
        self.vm.opt.errexit_safe = false;
        if matches!(self.unwind_scope_exit_to(true)?, Flow::Exit) { self.vm.exit_script = true; }
        Ok(())
    }
    #[inline(never)]
    pub(in super::super) fn has_isolation_frame(&self) -> bool {
        self.vm.frames.iter().any(|f| matches!(f, Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_) | Frame::Nested { .. }))
    }
    fn is_body_boundary(frame: &Frame) -> bool {
        match frame {
            Frame::BodyCatch | Frame::Loop { phase: LoopPhase::AfterBody, .. } => true,
            Frame::ForLoop(fl) => fl.ran_body, Frame::CStyleFor(cf) => cf.phase == CForPhase::AfterBody, _ => false,
        }
    }

    #[inline(never)]
    pub(in super::super) fn handle_vm_fail(&mut self, fail: Fail) -> Result<(), Fail> {
        let catch = self.has_isolation_frame() || self.traps.can_fire_exit();
        match fail {
            Fail::Nounset(name) => self.handle_containable(Some(name), None, 1),
            Fail::PosixFatal { exit, msg } => self.handle_containable(None, Some(msg), exit),
            Fail::Readonly(var) if catch => {
                self.write_error(&var, b"readonly variable")?; self.finish_scope_fail(1)
            }
            Fail::ParamExit(msg) if catch => {
                self.write_parts(Chan::Stderr, &[b"bash: ", &msg, b"\n"])?; self.finish_scope_fail(1)
            }
            Fail::LexerFatal { line, msg } if catch => {
                let l = number(i64::from(line));
                self.diag(&[b"line ", l.bytes(), b": ", &msg], 2)?; self.finish_scope_fail(2)
            }
            Fail::DeferredSyntax(msg) if catch => {
                self.diag(&[b"syntax error: Parse error at 1:1: ", &msg], 2)?; self.finish_scope_fail(2)
            }
            other => Err(other),
        }
    }

    fn finish_scope_fail(&mut self, code: i32) -> Result<(), Fail> {
        self.last_exit = code;
        if matches!(self.unwind_scope_exit()?, Flow::Exit) { self.vm.exit_script = true; } else { self.vm.switched = true; }
        Ok(())
    }

    #[inline(never)]
    fn handle_containable(&mut self, nounset: Option<KBytes>, posix_msg: Option<KBytes>, exit: i32) -> Result<(), Fail> {
        let mut kind = 0u8; // 0: scope-fatal, 1: compound body, 2: ProgEnd (eval/source)
        for f in self.vm.frames.iter().rev() {
            if Self::is_body_boundary(f) { kind = 1; break; }
            if matches!(f, Frame::ProgEnd(_)) { kind = 2; break; }
            if matches!(f, Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_) | Frame::Nested { .. }) { break; }
        }
        if kind == 1 {
            if let Some(name) = nounset { self.write_parts(Chan::Stderr, &[&name, b": unbound variable\n"])?; }
            else { self.write_out(Chan::Stderr, b"posix fatal error\n")?; }
            self.last_exit = 1;
            let mut undo = KVec::new_in(&self.live);
            while let Some(frame) = self.vm.frames.pop() { if Self::is_body_boundary(&frame) { break; } Self::keep_undo(frame, &mut undo)?; }
            while let Some(frame) = undo.pop() { self.vm.frames.try_push(frame)?; }
            self.vm.switched = true; return Ok(());
        }
        if let Some(name) = nounset { self.write_error(&name, b"unbound variable")?; self.last_exit = 1; }
        else if let Some(msg) = posix_msg { self.write_out(Chan::Stderr, &msg)?; self.last_exit = exit; }
        if kind == 2 {
            let mut undo = KVec::new_in(&self.live);
            while let Some(frame) = self.vm.frames.pop() {
                if matches!(frame, Frame::ProgEnd(_)) { self.vm.frames.try_push(frame)?; break; }
                Self::keep_undo(frame, &mut undo)?;
            }
            while let Some(frame) = undo.pop() { self.vm.frames.try_push(frame)?; }
            self.vm.switched = true; return Ok(());
        }
        if matches!(self.unwind_scope_exit()?, Flow::Exit) { self.vm.exit_script = true; } else { self.vm.switched = true; }
        Ok(())
    }
}
