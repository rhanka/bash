//! Function definitions, call frames, `return` and loop jumps.
use super::*;
use crate::limits::I_CALL_DEPTH;

// A call keeps the caller's stacks, loop/compound-fd counts, positionals, redirections and last argument.
pub(in crate::fiber::bc2) struct CallFrame {
    ret: u32, unit: u32, values: KVec<KBytes>, marks: KVec<usize>, loops: usize, cundo: usize, stdin_mode: StdinMode,
    params: KVec<KBytes>, undo: Option<FdUndo>, last: Option<KRc<KBytes>>, procs: u64, out_procs: KVec<(u32, u32, u32)>, cond_depth: u32, trap_swap: Option<usize>,
    pub(super) comp: Option<KBox<vm::CompgenCollect>>,
}

impl Fiber {
    // A definition replaces an earlier body of the same name. The table holds one entry per name.
    pub(super) fn bc_define(&mut self, i: &Insn) -> Result<(), Fail> {
        self.bc_count("bash:cmd:FunctionDef")?;
        let unit = self.vm.bc.cur_unit;
        let body = i.next.checked_add(5).ok_or(Invalid)?;
        let name = self.bc_unit_slice(unit, i.a, i.b).ok_or(Invalid)?;
        let pos = self.vm.bc.fns.iter().position(|&(a, b, _, u)| self.bc_unit_slice(u, a, b) == Some(name));
        let m = &mut self.vm.bc;
        match pos {
            Some(k) => *m.fns.get_mut(k).ok_or(Invalid)? = (i.a, i.b, body, unit),
            None => m.fns.try_push((i.a, i.b, body, unit))?,
        }
        self.last_exit = 0;
        Ok(())
    }

    pub(in crate::fiber::bc2) fn bc_fn_entry(&self, name: &[u8]) -> Option<(u32, u32, u32, u32)> {
        self.vm.bc.fns.iter().copied().find(|&(a, b, _, u)| self.bc_unit_slice(u, a, b) == Some(name))
    }

    pub(in crate::fiber::bc2) fn bc_fn_entry_loc(&self, name: &[u8]) -> Option<((u32, u32, u32, u32), Option<usize>)> {
        if let Some(e) = self.bc_fn_entry(name) { return Some((e, None)); }
        for (idx, tf) in self.vm.bc.traps.iter().enumerate().rev() {
            if let Some(e) = tf.fns.iter().copied().find(|&(a, b, _, u)| {
                alias_unit::slice_in(&tf.pool, tf.cur_unit, &tf.aliases, &tf.kept_units, u, a, b) == Some(name)
            }) {
                return Some((e, Some(idx)));
            }
        }
        None
    }

    pub(in crate::fiber) fn bc_fn(&self, name: &[u8]) -> Option<u32> {
        self.bc_fn_entry_loc(name).map(|e| e.0.2)
    }

    pub(in crate::fiber::bc2) fn bc_enter(&mut self, body: u32, unit: u32, swap: Option<usize>, name: &[u8], args: KVec<KBytes>, last: Option<KRc<KBytes>>) -> Result<(), Fail> {
        if self.vm.call_depth >= self.shell.lim.vals[I_CALL_DEPTH] { return Err(Fail::CallDepth(bytes_in(name, &self.live)?)); }
        self.vm.bc.run.calls.try_reserve(1)?;
        self.hit_coverage("bash:cmd:Group")?;
        if let Some(idx) = swap { self.bc_trap_swap(idx); }
        let caller_unit = self.vm.bc.cur_unit;
        let r = &mut self.vm.bc.run;
        let frame = CallFrame {
            ret: r.pc, unit: caller_unit, values: core::mem::replace(&mut r.values, KVec::new_in(&self.live)), marks: core::mem::replace(&mut r.marks, KVec::new_in(&self.live)),
            loops: r.loops.len(), cundo: r.cundo.len(), stdin_mode: self.fds.input, params: core::mem::replace(&mut self.params, args), undo: r.undo.take(), last, procs: core::mem::take(&mut r.procs), cond_depth: r.cond_depth, trap_swap: swap,
            out_procs: core::mem::replace(&mut r.out_procs, KVec::new_in(&self.live)),
            comp: None,
        };
        r.calls.try_push(frame)?;
        self.vm.call_depth += 1;
        self.fds.input = if self.fds.input == StdinMode::Dup { StdinMode::Local } else { StdinMode::Stream };
        self.bc_swap_unit(unit)?;
        let r = &mut self.vm.bc.run;
        (r.pc, r.started, r.fd0, r.fd0_dup) = (body, false, false, false);
        Ok(())
    }

    // The caller's invocation completes next, with its own redirections and last argument.
    pub(in crate::fiber::bc2) fn bc_leave(&mut self) -> Result<(), Fail> {
        let f = self.vm.bc.run.calls.pop().ok_or(Invalid)?;
        self.bc_pop_cundo(f.cundo);
        self.bc_swap_unit(f.unit)?;
        let r = &mut self.vm.bc.run;
        r.loops.truncate(f.loops);
        (r.values, r.marks, r.undo, r.last, r.pc, r.phase, r.procs, r.out_procs, r.cond_depth) = (f.values, f.marks, f.undo, f.last, f.ret, Phase::Waiting, f.procs, f.out_procs, f.cond_depth);
        (r.started, r.cond, r.ret) = (false, false, false);
        self.params = f.params;
        self.fds.input = f.stdin_mode;
        self.vm.call_depth = self.vm.call_depth.saturating_sub(1);
        self.traps.clamp_err_depth(self.vm.call_depth);
        if let Some(idx) = f.trap_swap { self.bc_trap_swap(idx); }
        if let Some(c) = f.comp { self.bc_comp_resume(c)?; }
        Ok(())
    }

    // Unwinds open call frames and compound redirections in LIFO order down to a stage or top level.
    pub(in crate::fiber::bc2) fn bc_unwind_fds(&mut self, cundo_to: usize, calls_to: usize) {
        while self.vm.bc.run.calls.len() > calls_to {
            let Some(f) = self.vm.bc.run.calls.pop() else { break };
            self.bc_pop_cundo(f.cundo);
            if let Some(u) = f.undo { self.fds.restore(u); }
            let _ = self.bc_swap_unit(f.unit);
            self.vm.bc.run.procs |= f.procs;
            self.vm.bc.run.cond_depth = f.cond_depth;
            self.params = f.params;
            self.fds.input = f.stdin_mode;
            self.vm.call_depth = self.vm.call_depth.saturating_sub(1);
            self.traps.clamp_err_depth(self.vm.call_depth);
            if let Some(idx) = f.trap_swap { self.bc_trap_swap(idx); }
            if let Some(c) = f.comp { self.bc_comp_unwind(&c); }
        }
        self.bc_proc_end();
        self.bc_pop_cundo(cundo_to);
    }

    // A loop jump drops the inner values, loop entries and compound redirects, then lands with status 0.
    pub(super) fn bc_jump(&mut self, i: &Insn) -> Result<u32, Fail> {
        self.bc_count("bash:cmd:SimpleCommand")?;
        if i.a & (1 << 30) != 0 { self.hit_coverage("bash:expansion:word_glob")?; }
        self.hit_coverage(if i.a >> 31 != 0 { "bash:builtin:continue" } else { "bash:builtin:break" })?;
        let r = &mut self.vm.bc.run;
        let slots = (i.a & 0xFFFF) as usize;
        if let Some(&base) = r.marks.get(slots) { r.values.truncate(base); }
        r.marks.truncate(slots);
        let mut cundo_to = r.cundo.len();
        let mut cond = r.cond_depth;
        let pops = (i.a >> 16) & 0x3FFF;
        for _ in 0..pops {
            let popped = r.loops.pop().ok_or(Invalid)?;
            (cundo_to, cond) = (popped.cundo, popped.cond_depth);
        }
        if let Some(l) = r.loops.last_mut() {
            l.status = 0;
            if pops == 0 { (cundo_to, cond) = (l.cundo, l.cond_depth); }
        }
        (r.started, r.cond, r.cond_depth, self.last_exit) = (false, false, cond, 0);
        self.bc_pop_cundo(cundo_to);
        Ok(i.b)
    }
}

// `return` leaves its function when its first argument, if any, is a number.
pub(in crate::fiber::bc2) fn ret_ok(args: &[KBytes]) -> bool {
    args.first().is_none_or(|a| {
        let d = a.strip_prefix(b"-").unwrap_or(a);
        !d.is_empty() && d.iter().all(u8::is_ascii_digit)
    })
}

impl Fiber {
    // Redirect words of a compound count no command, but the compound is due before them.
    // Its end restores the saved descriptors.
    pub(super) fn bc_cred_mark(&mut self, op: u32) -> Result<(), Fail> {
        let r = &mut self.vm.bc.run;
        if op == code::M_RENTRY {
            if self.work.cmds.get() >= self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
            (r.started, r.cmd_base) = (true, r.values.len());
        } else if let Some(u) = r.cundo.pop().ok_or(Invalid)? {
            self.fds.restore(u);
        }
        Ok(())
    }
}
