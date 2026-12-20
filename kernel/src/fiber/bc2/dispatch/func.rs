//! Function definitions, call frames, `return` and loop jumps.
use super::*;
use crate::limits::I_CALL_DEPTH;

// A call keeps the caller's stacks, loop count, positionals, redirections and last argument.
pub(super) struct CallFrame {
    ret: u32, values: KVec<KBytes>, marks: KVec<usize>, loops: usize, params: KVec<KBytes>, undo: Option<FdUndo>, last: Option<KRc<KBytes>>, procs: u64,
}

impl Fiber {
    // A definition replaces an earlier body of the same name. The table holds one entry per name.
    pub(super) fn bc_define(&mut self, i: &Insn) -> Result<(), Fail> {
        self.bc_count("bash:cmd:FunctionDef")?;
        let m = &mut self.vm.bc;
        let body = i.next.checked_add(5).ok_or(Invalid)?;
        let name = m.pool.slice(i.a as usize, i.b as usize).ok_or(Invalid)?;
        match m.fns.iter().position(|&(a, b, _)| m.pool.slice(a as usize, b as usize) == Some(name)) {
            Some(k) => *m.fns.get_mut(k).ok_or(Invalid)? = (i.a, i.b, body),
            None => m.fns.try_push((i.a, i.b, body))?,
        }
        self.last_exit = 0;
        Ok(())
    }

    pub(super) fn bc_fn(&self, name: &[u8]) -> Option<u32> {
        let m = &self.vm.bc;
        m.fns.iter().find(|&&(a, b, _)| m.pool.slice(a as usize, b as usize) == Some(name)).map(|e| e.2)
    }

    pub(super) fn bc_enter(&mut self, body: u32, name: &[u8], args: KVec<KBytes>, last: Option<KRc<KBytes>>) -> Result<(), Fail> {
        if self.vm.call_depth >= self.shell.lim.vals[I_CALL_DEPTH] { return Err(Fail::CallDepth(bytes_in(name, &self.live)?)); }
        self.hit_coverage("bash:cmd:Group")?;
        let r = &mut self.vm.bc.run;
        r.calls.try_reserve(1)?;
        let frame = CallFrame {
            ret: r.pc, values: core::mem::replace(&mut r.values, KVec::new_in(&self.live)), marks: core::mem::replace(&mut r.marks, KVec::new_in(&self.live)),
            loops: r.loops.len(), params: core::mem::replace(&mut self.params, args), undo: r.undo.take(), last, procs: core::mem::take(&mut r.procs),
        };
        r.calls.try_push(frame)?;
        self.vm.call_depth += 1;
        (r.pc, r.started) = (body, false);
        Ok(())
    }

    // The caller's invocation completes next, with its own redirections and last argument.
    pub(super) fn bc_leave(&mut self) -> Result<(), Fail> {
        let r = &mut self.vm.bc.run;
        let f = r.calls.pop().ok_or(Invalid)?;
        r.loops.truncate(f.loops);
        (r.values, r.marks, r.undo, r.last, r.pc, r.phase, r.procs) = (f.values, f.marks, f.undo, f.last, f.ret, Phase::Waiting, f.procs);
        (r.started, r.cond, r.ret) = (false, false, false);
        self.params = f.params;
        self.vm.call_depth = self.vm.call_depth.saturating_sub(1);
        Ok(())
    }

    // A loop jump drops the inner values and loop entries, then lands with status 0.
    pub(super) fn bc_jump(&mut self, i: &Insn) -> Result<u32, Fail> {
        self.bc_count("bash:cmd:SimpleCommand")?;
        if i.a & (1 << 30) != 0 { self.hit_coverage("bash:expansion:word_glob")?; }
        self.hit_coverage(if i.a >> 31 != 0 { "bash:builtin:continue" } else { "bash:builtin:break" })?;
        let r = &mut self.vm.bc.run;
        let slots = (i.a & 0xFFFF) as usize;
        if let Some(&base) = r.marks.get(slots) { r.values.truncate(base); }
        r.marks.truncate(slots);
        for _ in 0..(i.a >> 16) & 0x3FFF { r.loops.pop().ok_or(Invalid)?; }
        if let Some(l) = r.loops.last_mut() { l.status = 0; }
        (r.started, r.cond, self.last_exit) = (false, false, 0);
        Ok(i.b)
    }
}

// `return` leaves its function when its first argument, if any, is a number.
pub(super) fn ret_ok(args: &[KBytes]) -> bool {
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
