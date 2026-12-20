//! `EXIT`/`ERR` trap execution, `errexit`, and fatal-error exits (`bc2`).
use super::*;
use super::trap::{ERR_FIRED, RUN_ERR, RUN_EXIT, SIG_ERR, SIG_EXIT};
use crate::fiber::array::I_SOURCE_DEPTH;
use crate::fiber::expand::number;

pub(super) use traps_pre::{decode_dquote, is_reset, TrapPre};

pub(super) const TF_ERR: u8 = 1; pub(super) const TF_ERREXIT: u8 = 2; pub(super) const TF_UNWIND: u8 = 4;
pub(super) const TF_STAGE: u8 = 8; pub(super) const TF_TOP: u8 = 16; pub(super) const TF_CAP: u8 = 32;

pub(super) struct TrapFrame {
    pub(super) flags: u8, pub(super) saved_exit: i32, pub(super) pool: Pool, pub(super) chunk: Option<KRc<Chunk>>,
    pub(super) fns: KVec<(u32, u32, u32, u32)>, pub(super) fn_spans: KVec<(u32, u32, u32)>, pub(super) run: dispatch::Run,
    pub(super) aliases: KVec<alias_unit::AliasFrame>, pub(super) kept_units: KVec<alias_unit::KeptUnit>,
    pub(super) cur_unit: u32, pub(super) own_end: u32, pub(super) unit_seq: u32, pub(super) alias_seq: u32,
    pub(super) saved_line: u32, pub(super) saved_err_safe: bool, pub(super) prev_source_depth: u64, pub(super) saved_front: compile::Front,
}

impl Fiber {
    pub(super) fn bc_in_fn_trap(&self) -> bool {
        for tf in self.vm.bc.traps.iter().rev() {
            if !tf.run.calls.is_empty() { return true; }
            if tf.flags & (TF_TOP | TF_STAGE | TF_CAP) != 0 { break; }
        }
        false
    }

    /// Runs `ERR` trap and/or `errexit` at `M_CHECK` when `!in_cond && last_exit != 0 && !err_safe`.
    pub(super) fn bc_check(&mut self) -> Result<bool, Fail> {
        if self.vm.bc.run.cond_depth != 0 || self.last_exit == 0 || self.vm.bc.run.err_safe { return Ok(false); }
        if self.traps.can_fire_err(self.vm.call_depth) { return self.bc_trap_enter(true, self.opts.errexit, 0); }
        if self.opts.errexit { self.bc_trigger_errexit(); return Ok(true); }
        Ok(false)
    }
    pub(super) fn bc_trigger_errexit(&mut self) { self.vm.bc.run.err_safe = false; self.vm.exit_script = true; }

    /// Enters an `EXIT` or `ERR` trap handler chunk on top of `self.vm.bc.traps`.
    pub(super) fn bc_trap_enter(&mut self, is_err: bool, errexit: bool, kind: u8) -> Result<bool, Fail> {
        let cap = self.shell.lim.vals[I_SOURCE_DEPTH];
        if self.vm.source_depth >= cap { return Err(Fail::EvalDepth { trap: true, cap }); }
        let (sig, bit) = if is_err { (SIG_ERR, RUN_ERR | ERR_FIRED) } else { (SIG_EXIT, RUN_EXIT) };
        let Some(src) = self.traps.take_fire(sig, bit, &self.live)? else { return Ok(false); };
        let saved_exit = self.last_exit;
        self.update_status()?;
        let mut pool = Pool::new(&self.live);
        pool.src = src;
        let m = &mut self.vm.bc;
        let tf = TrapFrame {
            flags: kind | if is_err { TF_ERR } else { 0 } | if errexit { TF_ERREXIT } else { 0 },
            saved_exit,
            pool: core::mem::replace(&mut m.pool, pool),
            chunk: m.chunk.take(),
            fns: core::mem::replace(&mut m.fns, KVec::new_in(&self.live)),
            fn_spans: core::mem::replace(&mut m.fn_spans, KVec::new_in(&self.live)),
            run: core::mem::replace(&mut m.run, dispatch::Run::new(&self.live)),
            aliases: core::mem::replace(&mut m.aliases, KVec::new_in(&self.live)),
            kept_units: core::mem::replace(&mut m.kept_units, KVec::new_in(&self.live)),
            cur_unit: core::mem::take(&mut m.cur_unit),
            own_end: core::mem::replace(&mut m.own_end, u32::MAX),
            unit_seq: core::mem::take(&mut m.unit_seq),
            alias_seq: core::mem::take(&mut m.alias_seq),
            saved_line: self.current_line,
            saved_err_safe: core::mem::take(&mut m.run.err_safe),
            prev_source_depth: self.vm.source_depth,
            saved_front: core::mem::replace(&mut m.front, compile::Front::new(&self.live)),
        };
        m.writing = Some(Emitter::new(&self.live));
        m.front.trap_depth = 1;
        m.checking = None;
        m.traps.try_push(tf)?;
        self.vm.source_depth += 1;
        Ok(true)
    }

    /// Swaps `(pool, chunk, fns, fn_spans)` with `traps[idx]` when crossing into/out of an outer function.
    pub(super) fn bc_trap_swap(&mut self, idx: usize) {
        let m = &mut self.vm.bc;
        let Some(tf) = m.traps.get_mut(idx) else { return };
        core::mem::swap(&mut m.pool, &mut tf.pool);
        core::mem::swap(&mut m.chunk, &mut tf.chunk);
        core::mem::swap(&mut m.fns, &mut tf.fns);
        core::mem::swap(&mut m.fn_spans, &mut tf.fn_spans);
        core::mem::swap(&mut m.aliases, &mut tf.aliases);
        core::mem::swap(&mut m.kept_units, &mut tf.kept_units);
        core::mem::swap(&mut m.cur_unit, &mut tf.cur_unit);
        core::mem::swap(&mut m.own_end, &mut tf.own_end);
        core::mem::swap(&mut m.unit_seq, &mut tf.unit_seq);
        core::mem::swap(&mut m.alias_seq, &mut tf.alias_seq);
    }

    /// Completes the active trap chunk, restoring the outer chunk/run.
    /// Returns `true` if `run_vm` should continue executing, `false` if the script is done.
    pub(super) fn bc_trap_finish(&mut self, unwind: bool, ret_outer: bool) -> Result<bool, Fail> {
        self.bc_end_io();
        self.bc_alias_unwind(0);
        self.bc_unwind_fds(0, 0);
        self.bc_clear_redir_io();
        let Some(tf) = self.vm.bc.traps.pop() else { return Ok(false); };
        let m = &mut self.vm.bc;
        (m.pool, m.chunk, m.fns, m.fn_spans, m.run, m.front) = (tf.pool, tf.chunk, tf.fns, tf.fn_spans, tf.run, tf.saved_front);
        (m.aliases, m.kept_units, m.cur_unit, m.own_end, m.unit_seq, m.alias_seq) =
            (tf.aliases, tf.kept_units, tf.cur_unit, tf.own_end, tf.unit_seq, tf.alias_seq);
        (m.writing, m.checking) = (Some(Emitter::new(&self.live)), None);
        (self.current_line, self.vm.source_depth, self.vm.bc.run.err_safe) = (tf.saved_line, tf.prev_source_depth, tf.saved_err_safe);
        if tf.flags & TF_ERR != 0 { self.traps.clear_bit(RUN_ERR); }
        let uw = unwind || tf.flags & TF_UNWIND != 0;
        if ret_outer {
            self.vm.exit_script = false;
            if !self.vm.bc.run.calls.is_empty() { self.bc_leave()?; }
            return Ok(true);
        }
        if !uw {
            self.last_exit = tf.saved_exit;
            let _ = self.update_status();
            if tf.flags & (TF_STAGE | TF_CAP) != 0 { self.vm.exit_script = true; return Ok(true); }
            if tf.flags & TF_ERREXIT != 0 { self.bc_trigger_errexit(); return Ok(true); }
            return Ok(tf.flags & TF_TOP == 0);
        }
        if tf.flags & TF_TOP != 0 && self.vm.bc.traps.is_empty() { self.vm.exit_script = false; return Ok(false); }
        self.vm.exit_script = true;
        Ok(true)
    }

    pub(super) fn bc_trap_diag(&mut self, line: u32, col: u32, msg: &[u8]) -> Result<(), Fail> {
        let max_hd = limits::index_of("maxHeredocSize").and_then(|i| self.shell.lim.vals.get(i).copied()).unwrap_or(u64::MAX);
        let (work_cell, work_cap) = (self.work.clone(), self.shell.lim.vals[I_WORK_UNITS]);
        let mut charge = |u: u64| -> Result<(), ()> {
            let next = work_cell.get().checked_add(u).ok_or(())?;
            if next > work_cap { return Err(()); }
            work_cell.set(next);
            Ok(())
        };
        let parsed = syntax::Ast::parse(&self.vm.bc.pool.src, max_hd, &self.live, &mut charge);
        let catch = self.traps.can_fire_exit() || self.vm.bc.traps.iter().any(|t| {
            t.flags & (TF_STAGE | TF_CAP) != 0 || t.run.parent.is_some() || t.run.pipes.iter().any(|p| p.stage.is_some())
        });
        match parsed {
            Ok(ast) => {
                let def = ast.stmt_lists.get(ast.root.range()).and_then(|list| {
                    list.iter().find_map(|id| ast.stmts.get(id.0 as usize).and_then(|s| s.deferred_error))
                });
                let Some(span) = def else {
                    let (l, c) = (number(i64::from(line)), number(i64::from(col)));
                    return self.diag(&[b"trap: Parse error at ", l.bytes(), b":", c.bytes(), b": ", msg], 1);
                };
                let dmsg = bytes_in(ast.bytes(span), &self.live)?;
                if !catch { self.stdout.clear(); self.out_total = 0; }
                if let Some(tf) = self.vm.bc.traps.last_mut() { tf.flags |= TF_UNWIND | if catch { 0 } else { TF_TOP }; }
                self.diag(&[b"syntax error: Parse error at 1:1: ", &dmsg], 2)
            }
            Err(syntax::Error::Memory(e)) => Err(Fail::Mem(e)),
            Err(syntax::Error::Work) => Err(Fail::Work),
            Err(syntax::Error::Lexer { line, message }) => {
                let l = number(i64::from(line));
                if let Some(tf) = self.vm.bc.traps.last_mut() { tf.flags |= TF_UNWIND | if catch { 0 } else { TF_TOP }; }
                self.diag(&[b"line ", l.bytes(), b": ", &message], 2)
            }
            Err(syntax::Error::Parser { line, col, message }) => {
                let (l, c) = (number(i64::from(line)), number(i64::from(col)));
                self.diag(&[b"trap: Parse error at ", l.bytes(), b":", c.bytes(), b": ", &message], 1)
            }
        }
    }

    /// Finishes a trap during `prepare_chunk`, finalizing the fiber if it was the top-level trap.
    pub(super) fn bc_trap_close(&mut self) -> Result<Option<Step>, Fail> {
        if self.bc_trap_finish(false, false)? || self.bc_pop_script() { return Ok(None); }
        self.finish(self.last_exit, Status::Completed, None, self.vm.early_exit, None);
        Ok(Some(self.done_step()))
    }

    /// Converts script-fatal shell errors into `exit_script = true` when a stage or EXIT trap
    /// can catch them, matching shipped `handle_vm_fail`. Hard limits still abort immediately.
    pub(super) fn bc_catch_fatal(&mut self, fail: Fail) -> Result<(), Fail> {
        let catch = self.traps.can_fire_exit() || self.vm.bc.run.parent.is_some()
            || self.vm.bc.run.pipes.iter().any(|p| p.stage.is_some());
        if !catch { return Err(fail); }
        match fail {
            Fail::Nounset(n) => { self.write_error(&n, b"unbound variable")?; self.last_exit = 1; }
            Fail::Readonly(v) => { self.write_error(&v, b"readonly variable")?; self.last_exit = 1; }
            Fail::ParamExit(msg) => { self.write_out(Chan::Stderr, b"bash: ")?; self.write_out(Chan::Stderr, &msg)?; self.write_out(Chan::Stderr, b"\n")?; self.last_exit = 1; }
            Fail::PosixFatal { exit, msg } => { self.write_out(Chan::Stderr, &msg)?; self.last_exit = exit; }
            other => return Err(other),
        }
        self.vm.exit_script = true;
        Ok(())
    }
}
