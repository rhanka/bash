//! Alias compile-error containment, frame restore/unwind and coverage dispatch mark (SZ-BC2 S7b).
use super::*;
use super::alias::ALIAS_TAIL_KEY;
use super::alias_unit::{AliasFrame, KeptUnit};
use super::code::{Emitter, JUMP, MARK, M_CHECK, M_C_POP, M_PIPE_END, M_PIPE_ONE, M_SAFE, M_STAGE_END, M_STMT, NOT};
use super::compile::{End, Front};
impl Fiber {
    /// Checks if an active alias chunk hit a syntax/lexer error during `prepare_chunk`.
    /// Returns `Ok(true)` if handled (caller continues executing), `Ok(false)` if fatal/unhandled.
    pub(super) fn bc_alias_compile_err(&mut self, err: End, is_lex: bool) -> Result<bool, Fail> {
        let Some(top) = self.vm.bc.aliases.last() else { return Ok(false); };
        let depth_name = bytes_in(&top.depth_name, &self.live)?;
        self.alias_depth_check(&depth_name)?;
        if is_lex {
            let mut frame = self.vm.bc.aliases.pop().ok_or(code::Fault::Invalid)?;
            let name = core::mem::replace(&mut frame.fallback_name, KBytes::new_in(&self.live));
            let args = core::mem::replace(&mut frame.fallback_args, KVec::new_in(&self.live));
            self.bc_restore_alias(frame, false);
            self.bc_resume_unexpanded(name, args)?;
            return Ok(true);
        }
        let mut bare = KBytes::new_in(&self.live);
        bare.try_extend_from_slice(b"Parse error at ")?;
        match err {
            End::Syntax(l, c, msg) => {
                for p in [super::super::expand::number(i64::from(l)).bytes(), b":", super::super::expand::number(i64::from(c)).bytes(), b": ", msg] {
                    bare.try_extend_from_slice(p)?;
                }
            }
            End::Unexpected(l, c, s, e) => {
                let raw = self.vm.bc.pool.slice(s as usize, e as usize).unwrap_or(b"?");
                for p in [super::super::expand::number(i64::from(l)).bytes(), b":", super::super::expand::number(i64::from(c)).bytes(), b": syntax error near unexpected token `", &raw[..raw.len().min(8)], b"'"] {
                    bare.try_extend_from_slice(p)?;
                }
            }
            End::Unsupported => return Ok(false),
        }
        let frame = self.vm.bc.aliases.pop().ok_or(code::Fault::Invalid)?;
        let cov_pre = frame.cov_pre;
        self.bc_restore_alias(frame, false);
        if self.shell.coverage { self.coverage.truncate(cov_pre.min(self.coverage.len())); }
        let in_sub = self.vm.bc.run.pipes.last().and_then(|p| p.stage.as_deref()).is_some_and(|s| s.shell);
        let in_fn = !self.vm.bc.run.calls.is_empty();
        if in_sub || in_fn {
            bare.try_push(b'\n')?;
            self.write_out(Chan::Stderr, &bare)?;
            self.last_exit = 1;
            if in_sub { self.bc_stage_unwind_pub(); } else { self.bc_leave()?; }
            return Ok(true);
        }
        Err(Fail::SyntaxFatal(bare))
    }

    /// Re-runs the command word unexpanded after a lexer error in its alias value.
    fn bc_resume_unexpanded(&mut self, name: KBytes, args: KVec<KBytes>) -> Result<(), Fail> {
        if let Some((f, swap)) = self.bc_fn_entry_loc(&name) {
            let last = self.vm.bc.run.last.take();
            return self.bc_enter(f.2, f.3, swap, &name, args, last);
        }
        self.vm.bc.run.ret = name.as_slice() == b"return" && !self.vm.bc.run.calls.is_empty() && dispatch::func::ret_ok(&args);
        if !is_wrapper(&name) { self.bc_builtin_hit(&name)?; }
        self.bc_start_lookup(name, args)
    }

    /// Restores the caller frame after an alias finishes or fails, keeping its unit if any live
    /// function points into it.
    fn bc_restore_alias(&mut self, frame: AliasFrame, keep_if_fns: bool) {
        self.alias_cov_finish();
        drop(self.vm.alias_active.pop());
        self.vm.source_depth = self.vm.source_depth.saturating_sub(1);
        let m = &mut self.vm.bc;
        let old_unit = m.cur_unit;
        let old_pool = core::mem::replace(&mut m.pool, frame.pool);
        let old_chunk = core::mem::replace(&mut m.chunk, Some(frame.chunk));
        let old_spans = core::mem::replace(&mut m.fn_spans, frame.fn_spans);
        m.cur_unit = frame.unit;
        m.own_end = frame.own_end;
        m.run = frame.run;
        m.front = Front::new(&self.live);
        m.writing = Some(Emitter::new(&self.live));
        m.checking = None;
        self.current_line = frame.line;
        if keep_if_fns && m.fns.iter().any(|e| e.3 == old_unit) {
            if let Some(chunk) = old_chunk { let _ = m.kept_units.try_push(KeptUnit { id: old_unit, pool: old_pool, chunk, fn_spans: old_spans }); }
        }
    }

    /// Pops one completed alias frame on `RETURN EXIT`. Returns `true` if one was popped.
    pub(super) fn bc_alias_pop(&mut self) -> bool {
        let Some(frame) = self.vm.bc.aliases.pop() else { return false; };
        let prop_ret = self.vm.bc.run.ret;
        self.bc_restore_alias(frame, true);
        self.vm.bc.run.phase = dispatch::Phase::Waiting;
        self.vm.bc.run.last = self.last_arg.clone();
        if prop_ret && !self.vm.bc.run.calls.is_empty() { self.vm.bc.run.ret = true; }
        true
    }

    /// Unwinds alias frames down to `target_len` (stage/subshell exit or fatal unwind).
    pub(super) fn bc_alias_unwind(&mut self, target_len: usize) {
        while self.vm.bc.aliases.len() > target_len {
            let Some(frame) = self.vm.bc.aliases.pop() else { break; };
            self.bc_restore_alias(frame, true);
        }
    }

    /// Suppresses duplicate `SimpleCommand` for single-shape alias splices.
    pub(super) fn bc_alias_pre_cmd(&mut self) -> bool {
        let Some(top) = self.vm.bc.aliases.last_mut() else { return false; };
        core::mem::take(&mut top.skip_sc)
    }

    /// Identifies the invocation immediately before the alias unit's epilogue.
    pub(super) fn bc_alias_dispatch_key(&self, next: u32) -> Option<u32> {
        let bc = &self.vm.bc;
        if !self.shell.coverage || !bc.run.calls.is_empty() || bc.run.parent.is_some() { return None; }
        let top = bc.aliases.last()?;
        if !top.target_last || (top.single && top.disp_done) { return None; }
        let chunk = bc.chunk.as_deref()?;
        let end = chunk.at(next).ok()?;
        let mut tail = match (end.op, end.a) {
            (MARK, M_PIPE_ONE) => chunk.at(end.next).ok()?,
            (MARK, M_STAGE_END) => {
                // `finish_stage` jumps over the stage-entry code. Only the
                // last stage's jump lands directly on the pipeline end.
                let skip = chunk.at(end.next).ok()?;
                if skip.op != JUMP || skip.a <= skip.next { return None; }
                let end = chunk.at(skip.a).ok()?;
                if (end.op, end.a) != (MARK, M_PIPE_END) { return None; }
                chunk.at(end.next).ok()?
            }
            _ => return None,
        };
        if tail.op == NOT {
            // `end_pipe` jumps over condition entry to the condition exit mark.
            let skip = chunk.at(tail.next).ok()?;
            if skip.op != JUMP || skip.a <= skip.next { return None; }
            let pop = chunk.at(skip.a).ok()?;
            if (pop.op, pop.a) != (MARK, M_C_POP) { return None; }
            tail = chunk.at(pop.next).ok()?;
        }
        if tail.op == JUMP {
            // The last command of an AND/OR list skips the short-circuit mark.
            let safe = chunk.at(tail.next).ok()?;
            if (safe.op, safe.a, safe.next) != (MARK, M_SAFE, tail.a) { return None; }
            tail = chunk.at(tail.a).ok()?;
        }
        if (tail.op, tail.a) != (MARK, M_CHECK) { return None; }
        let stmt = chunk.at(tail.next).ok()?;
        if (stmt.op, stmt.a) != (MARK, M_STMT) { return None; }
        let ret = chunk.at(stmt.next).ok()?;
        ((ret.op, ret.a) == (RETURN, EXIT)).then_some(ALIAS_TAIL_KEY)
    }

    /// Records the coverage dispatch endpoint for pending alias reorder records.
    pub(super) fn bc_alias_mark_dispatch(&mut self, key: Option<u32>) {
        let (Some(key), Some(top)) = (key, self.vm.bc.aliases.last_mut()) else { return; };
        let prog = top.cov_prog;
        let at = self.coverage.len();
        let stack = self.vm.alias_cov_stack.as_mut_slice();
        let mut idx = stack.len();
        while idx > 0 {
            idx -= 1;
            if stack[idx].prog == prog && stack[idx].target_key == key && stack[idx].dispatch_at == 0 {
                top.disp_done = true;
                stack[idx].dispatch_at = at;
                while idx > 0 {
                    idx -= 1;
                    if !stack[idx].chained { break; }
                    if stack[idx].dispatch_at == 0 { stack[idx].dispatch_at = at; }
                }
                return;
            }
        }
    }
}
