//! An invocation keeps its PC until the command and any host exchange finish.
use super::*;
use super::code::{Fault::Invalid, Insn, JUMP, JNZ, JZ, NOT, QUOTED, STATUS};

struct Call {
    name: KBytes,
    args: KVec<KBytes>,
    search: vm::PathSearch,
}

enum Phase {
    Ready,
    Lookup(KBox<Call>),
    Waiting,
}

pub(super) struct Run {
    pc: u32,
    off: usize,
    phase: Phase,
    last: Option<KRc<KBytes>>,
    field: KBytes,
    values: KVec<KBytes>,
}

impl Run {
    pub(super) fn new(live: &Budget) -> Self {
        Self { pc: 0, off: 0, phase: Phase::Ready, last: None, field: KBytes::new_in(live), values: KVec::new_in(live) }
    }
}

impl Fiber {
    fn start_call(&mut self, i: &Insn) -> Result<(), Fail> {
        let r = &mut self.vm.bc.run;
        if i.a != 0 || i.b == 0 || i.b as usize != r.values.len() {
            return Err(Invalid.into());
        }
        let len = u64::from(i.b - 1).checked_add(self.args.len() as u64).ok_or(Fail::Arguments)?;
        if len > self.shell.lim.vals[I_ARRAY_ELEMENTS] { return Err(Fail::Arguments); }
        let last_src = self.args.last().or_else(|| r.values.last()).ok_or(Invalid)?;
        if !last_src.is_empty() {
            let end = r.off.saturating_add(BYTE_CHUNK).min(last_src.len());
            r.field.try_extend_from_slice(last_src.get(r.off..end).ok_or(Invalid)?)?;
            if end < last_src.len() { r.off = end; return Ok(()); }
            r.off = 0;
        }
        let last = if r.field.is_empty() { None } else {
            let copy = core::mem::replace(&mut r.field, KBytes::new_in(&self.live));
            Some(KRc::try_new_in(copy, &self.live).map_err(|(_, e)| e)?)
        };
        let mut args = core::mem::replace(&mut r.values, KVec::new_in(&self.live));
        let name = args.remove(0);
        for value in self.args.as_mut_slice() {
            args.try_push(core::mem::replace(value, KBytes::new_in(&self.live)))?;
        }
        self.args.clear();
        self.bc_builtin_hit(&name)?;
        let call = Call { name, args, search: vm::PathSearch::default() };
        let call = KBox::try_new_in(call, &self.live).map_err(|(_, e)| e)?;
        self.vm.bc.run.phase = Phase::Lookup(call);
        self.vm.bc.run.last = last;
        Ok(())
    }

    fn poll_call(&mut self, mut call: KBox<Call>) -> Result<Option<Step>, Fail> {
        let Call { name, args, search } = &mut *call;
        let flow = self.bc_lookup(name, args, search)?;
        match flow {
            None => {
                self.vm.bc.run.phase = Phase::Lookup(call);
                Ok(Some(Step::OutOfFuel))
            }
            Some(Flow::Host(pending, req)) => {
                if matches!(pending, Pending::ResolveStat) {
                    self.vm.bc.run.phase = Phase::Lookup(call);
                }
                Ok(Some(self.host(pending, req)))
            }
            Some(Flow::Next) => Ok(None),
            Some(Flow::Yield) if self.has_active_cmd() => Ok(Some(Step::OutOfFuel)),
            Some(Flow::Exit) => Ok(Some(self.unsupported())),
            Some(Flow::Fail(f)) => Err(f),
            _ => Err(Invalid.into()),
        }
    }
}

impl Fiber {
    #[inline(never)]
    pub(in crate::fiber) fn run_vm(&mut self) -> Result<Option<Step>, Fail> {
        if let Some(step) = self.prepare_chunk()? { return Ok(Some(step)); }
        loop {
            if !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
            let m = &mut self.vm.bc;
            let i = m.chunk.as_ref().ok_or(Invalid)?.at(m.run.pc)?;
            if matches!(m.run.phase, Phase::Lookup(_)) {
                let Phase::Lookup(call) = core::mem::replace(&mut m.run.phase, Phase::Waiting)
                    else { return Err(Invalid.into()) };
                // Poll entry consumes no ticks. A host exchange or native yield keeps
                // this instruction parked. The shared driver resumes active frames.
                if let Some(step) = self.poll_call(call)? { return Ok(Some(step)); }
                continue;
            }
            self.charge_work(1)?;
            let r = &mut self.vm.bc.run;
            let mut next = i.next;
            match i.op {
                LIT | QUOTED => {
                    let off = r.off;
                    if off == 0 && r.values.is_empty() {
                        let count = self.work.cmds.get().checked_add(1).ok_or(Fail::CommandCount)?;
                        if count > self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
                        self.work.cmds.set(count);
                        self.hit_coverage("bash:cmd:SimpleCommand")?;
                    } else if off == 0 { self.hit_coverage("bash:expansion:word_glob")?; }
                    let m = &mut self.vm.bc;
                    let span = m.source.get(i.a as usize..i.b as usize).ok_or(Invalid)?;
                    if off == 0 {
                        let len = m.run.field.len().checked_add(span.len()).ok_or(Fail::StringLength)?;
                        if len as u64 > self.shell.lim.vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
                    }
                    let end = off.saturating_add(BYTE_CHUNK).min(span.len());
                    m.run.field.try_extend_from_slice(span.get(off..end).ok_or(Invalid)?)?;
                    if end < span.len() { m.run.off = end; continue; }
                    m.run.off = 0;
                }
                END_WORD => {
                    let word = core::mem::replace(&mut r.field, KBytes::new_in(&self.live));
                    r.values.try_push(word)?;
                }
                INVOKE if matches!(r.phase, Phase::Waiting) => {
                    r.phase = Phase::Ready;
                    self.last_arg = r.last.take();
                    self.update_status()?;
                }
                INVOKE => {
                    self.start_call(&i)?;
                    continue;
                }
                JUMP => next = i.a,
                JZ | JNZ => {
                    if (self.last_exit == 0) == (i.op == JZ) { next = i.a; }
                }
                STATUS => self.last_exit = i.a as i32,
                NOT => self.last_exit = i32::from(self.last_exit == 0),
                RETURN if i.a == EXIT => return Ok(None),
                _ => return Err(Invalid.into()),
            }
            self.vm.bc.run.pc = next;
        }
    }
}
