//! Private engine entry. Both paths use the fiber's syntax checks, FD leases,
//! host epochs and finalization. No candidate call enters the frame loop.
use super::*;

mod code;
mod compile;
mod dispatch;
mod lex;
use code::{Check, Chunk, Emitter, END_WORD, EXIT, INVOKE, LIT, RETURN, ROOT};

pub(super) struct Machine {
    pub(super) source: KBytes,
    pub(super) front: compile::Front,
    run: dispatch::Run,
    end: u64,
    fs_len: usize,
    fs_tag: u8,
    fs_cap: u32,
    writing: Option<Emitter>,
    checking: Option<Check>,
    chunk: Option<Chunk>,
}

impl Machine {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            source: KBytes::new_in(live), front: compile::Front::new(live),
            run: dispatch::Run::new(live), end: 0, fs_len: 0, fs_tag: 0, fs_cap: 0,
            writing: Some(Emitter::new(live)), checking: None, chunk: None,
        }
    }
}

fn batch_tag(op: &crate::fs::BatchOp) -> (u8, u32) {
    use crate::fs::BatchOp::*;
    match op {
        Stat(_) | Lstat(_) => (1, 0),
        Exists(_) => (2, 0),
        ReadLink(_) | RealPath(_) => (3, 0),
        ReadDir(_) => (4, 0),
        ReadDirPlus(_) => (5, 0),
        Walk { .. } | AllPaths => (6, 0),
        ReadFile { len, .. } => (7, *len),
        _ => (0, 0),
    }
}

impl Fiber {
    pub(super) fn bc_prepare(&mut self, source: KBytes) -> Option<Step> {
        let cap = self.shell.lim.vals[I_SOURCE_BYTES];
        if let Some((units, bytes)) = self.overflow {
            if units > cap || bytes > cap { return Some(self.finish_prepare_err(0, cap, None)); }
            if let Some(fail) = self.take_failure() { return Some(self.end_fail(fail)); }
            return Some(self.finish_prepare_err(1, units, None));
        }
        if source.len() as u64 > cap { return Some(self.finish_prepare_err(0, cap, None)); }
        if let Some(fail) = self.take_failure() { return Some(self.end_fail(fail)); }
        self.vm.bc.source = source;
        None
    }

    pub(super) fn begin_slice(&mut self, fuel: u64) -> Option<Step> {
        match self.state {
            State::Done => Some(self.done_step()),
            State::Ready if fuel != 0 => {
                if self.work.get() == u64::MAX { return Some(self.end_fail(Fail::Work)); }
                self.vm.bc.end = self.work.get().saturating_add(fuel.saturating_mul(16));
                None
            }
            _ => Some(Step::OutOfFuel),
        }
    }

    pub(super) fn arm_request(&mut self, request: &HostReq) -> Result<(), Fail> {
        if self.epoch == u64::MAX { return Err(Fail::Work); }
        self.charge_work(1)?;
        if let HostReq::FsBatch { ops, .. } = request {
            self.vm.bc.fs_len = ops.len();
            (self.vm.bc.fs_tag, self.vm.bc.fs_cap) = ops.last().map_or((0, 0), batch_tag);
        }
        Ok(())
    }

    // The shared work account survives suspension. Only an actual run on a
    // ready fiber may grant a new slice, never a pending run or a reply.
    pub(crate) fn bc_spent(&self) -> bool {
        self.work.get() >= self.vm.bc.end || self.should_yield_observability()
            || self.shell.root.link_exhausted()
    }

    fn bc_credit(&self) -> Result<bool, Fail> {
        if self.work.get() == u64::MAX { return Err(Fail::Work); }
        Ok(!self.bc_spent())
    }

    pub(super) fn check_reply(&self, pending: Pending, outcome: &Outcome<'_>) -> Result<(), CallError> {
        if matches!(pending, Pending::Kernel | Pending::ResolveStat) {
            match outcome {
                Outcome::Fs(list) if list.len() == self.vm.bc.fs_len => {
                    let slot = list.len().checked_sub(1).ok_or(CallError::BadState)?;
                    match (pending, list.at(slot)) {
                        (_, Some(Err(_))) | (Pending::ResolveStat, Some(Ok(BatchOk::Info(_)))) => {}
                        (Pending::Kernel, Some(Ok(ok))) => {
                            let valid = match (self.vm.bc.fs_tag, ok) {
                                (0, BatchOk::None) | (1, BatchOk::Info(_)) | (2, BatchOk::Flag(_))
                                | (3, BatchOk::Path(_)) | (4, BatchOk::Entries(_))
                                | (5, BatchOk::EntriesPlus(_)) | (6, BatchOk::Paths(_)) => true,
                                (7, BatchOk::Data(bytes)) => bytes.len() <= self.vm.bc.fs_cap as usize,
                                _ => false,
                            };
                            if !valid { return Err(CallError::BadState); }
                        }
                        _ => return Err(CallError::BadState),
                    }
                }
                Outcome::Denied | Outcome::LimitExceeded(_) => {}
                _ => return Err(CallError::BadState),
            }
        }
        if matches!(pending, Pending::Custom) && !matches!(outcome, Outcome::CommandExit(_)
            | Outcome::Denied | Outcome::Failed(_) | Outcome::LimitExceeded(_)) {
            return Err(CallError::BadState);
        }
        Ok(())
    }

    pub(super) fn unsupported(&mut self) -> Step {
        self.finish_msg(2, Status::Completed, None, true, &[b"sh2: unsupported\n"]);
        self.done_step()
    }
    pub(super) fn bc_syntax(&mut self, line: u32, col: u32, parts: &[&[u8]]) -> Step {
        let mut t = Diagnostic::new();
        t.push(b"bash: ");
        if col == 0 { t.push(b"line "); t.push_u64(u64::from(line)); t.push(b": "); }
        else { t.push(b"syntax error: Parse error at "); t.push_u64(u64::from(line)); t.push(b":"); t.push_u64(u64::from(col)); t.push(b": "); }
        for p in parts { t.push(p); }
        t.push(b"\n");
        self.finish_msg(2, Status::Completed, None, true, &[t.bytes()]);
        self.done_step()
    }
}

#[cfg(test)]
mod tests;
