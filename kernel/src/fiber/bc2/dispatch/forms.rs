//! Case tests, the subject drop and the marks of case bodies and C-style for parts.
use super::*;
use super::super::code::{M_ARM, M_BODY, M_CASE, M_CFOR, M_EMPTY, M_RAN, T_DROP};

impl Fiber {
    // A case keeps one loop entry: `iter` is 1 once a non-empty body has run.
    pub(super) fn bc_form_mark(&mut self, op: u32) -> Result<(), Fail> {
        if op == M_CASE || op == M_CFOR {
            self.bc_count(if op == M_CASE { "bash:cmd:Case" } else { "bash:cmd:CStyleFor" })?;
            let r = &mut self.vm.bc.run;
            r.loops.try_push(Loop { kind: op, status: 0, iter: 0, at: r.values.len(), cundo: r.cundo.len(), cond_depth: r.cond_depth })?;
            // The subject word is no command word.
            if op == M_CASE { (r.started, r.cond) = (true, true); }
            return Ok(());
        }
        let r = &mut self.vm.bc.run;
        match op {
            // Pattern and arithmetic parts keep their truth private and count no command.
            M_ARM => (r.started, r.cond, r.esc) = (true, true, M_ARITH),
            M_BODY => (r.started, r.cond) = (false, false),
            _ => {
                let l = r.loops.last_mut().ok_or(Invalid)?;
                match op {
                    M_RAN => l.iter = 1,
                    M_EMPTY if l.iter == 0 => self.last_exit = 0,
                    M_EMPTY => {}
                    _ => return Err(Invalid.into()),
                }
            }
        }
        Ok(())
    }

    // A pattern pops itself and matches the subject below it. The drop pops the subject
    // and the case entry; a case with no body run ends with status 0.
    pub(super) fn bc_case_test(&mut self, i: &Insn) -> Result<(), Fail> {
        let r = &mut self.vm.bc.run;
        let base = *r.marks.get(i.a as usize).ok_or(Invalid)?;
        if r.values.len() != base + (i.b & 3) as usize { return Err(Invalid.into()); }
        if i.b >> 2 == T_DROP {
            r.values.truncate(base);
            r.marks.truncate(i.a as usize);
            let l = r.loops.pop().filter(|l| l.kind == M_CASE).ok_or(Invalid)?;
            (r.started, r.cond) = (false, false);
            if l.iter == 0 { self.last_exit = 0; }
            return Ok(());
        }
        let pat = r.values.pop().ok_or(Invalid)?;
        r.marks.truncate(i.a as usize + 1);
        let subject = core::mem::replace(r.values.last_mut().ok_or(Invalid)?, KBytes::new_in(&self.live));
        let ok = self.bc_step(|f| f.bc_case_match(&subject, &pat));
        let r = &mut self.vm.bc.run;
        *r.values.last_mut().ok_or(Invalid)? = subject;
        r.truth = i32::from(!ok?);
        Ok(())
    }
}
