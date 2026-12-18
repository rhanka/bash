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
    phase: Phase,
    last: Option<KRc<KBytes>>,
    field: KBytes,
    values: KVec<KBytes>,
}

impl Run {
    pub(super) fn new(live: &Budget) -> Self {
        Self { pc: 0, phase: Phase::Ready, last: None, field: KBytes::new_in(live), values: KVec::new_in(live) }
    }
}

impl Fiber {
    fn start_call(&mut self, i: &Insn) -> Result<(), Fail> {
        let r = &mut self.vm.bc.run;
        if i.a != 0 || i.b == 0 || i.b as usize != r.values.len() {
            return Err(Invalid.into());
        }
        let count = self.work.cmds.get().checked_add(1).ok_or(Fail::CommandCount)?;
        if count > self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
        let len = u64::from(i.b - 1).checked_add(self.args.len() as u64).ok_or(Fail::Arguments)?;
        if len > self.shell.lim.vals[I_ARRAY_ELEMENTS] { return Err(Fail::Arguments); }
        let mut args = core::mem::replace(&mut r.values, KVec::new_in(&self.live));
        let name = args.remove(0);
        for value in self.args.as_mut_slice() {
            args.try_push(core::mem::replace(value, KBytes::new_in(&self.live)))?;
        }
        self.args.clear();
        let last = args.last().unwrap_or(&name);
        let last = if last.is_empty() { None } else {
            let copy = bytes_in(last, &self.live)?;
            Some(KRc::try_new_in(copy, &self.live).map_err(|(_, e)| e)?)
        };
        self.bc_command_hit(&name)?;
        let call = Call { name, args, search: vm::PathSearch::default() };
        let call = KBox::try_new_in(call, &self.live).map_err(|(_, e)| e)?;
        self.work.cmds.set(count);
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
