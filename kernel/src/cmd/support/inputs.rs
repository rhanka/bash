//! Resumable input acquisition for leaf commands (spec L9b-1 §4.2, §5.2).
use super::super::{CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use super::{limit, write_stderr_parts};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits::I_INPUT_BYTES;
use crate::mem::{headroom, KBytes, KChunks, KVec, MemError, TryClone};

/// Meaning of the operand `-` for a command.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dash { Stdin, Path }

/// One acquired input. `operand` is `None` for standard input read because there is no operand.
#[allow(dead_code)]
pub(crate) struct Input { pub operand: Option<usize>, pub data: KChunks }

/// Resumable acquisition of every input of a command, in operand order (section 5.2).
pub(crate) struct Inputs {
    cmd: &'static str,
    operands: KVec<KBytes>,
    dash: Dash,
    cursor: usize,
    in_flight: Option<VfsAccess>,
    aggregate: u64,
    inputs: KVec<Input>,
    failed: KVec<(usize, Code)>,
    stdin_done: bool,
    repeat_stdin: bool,
    /// `BR13-EX2`: count and bound drained standard input too.
    counting: bool,
    /// `BR13-EX2`: stop at the first unreadable operand instead of reading the rest.
    stop_on_failure: bool,
    stdin_cache: Option<KChunks>,
}

impl Inputs {
    /// `cmd` prefixes diagnostics and limit texts. No operand means "standard input, once".
    pub(crate) fn new(ctx: &CmdCtx<'_>, cmd: &'static str, operands: KVec<KBytes>, dash: Dash) -> Result<Self, Fail> {
        let budget = ctx.live_budget();
        Ok(Self {
            cmd, operands, dash, cursor: 0, in_flight: None, aggregate: 0,
            inputs: KVec::new_in(budget), failed: KVec::new_in(budget), stdin_done: false,
            repeat_stdin: false, stdin_cache: None, counting: false, stop_on_failure: false,
        })
    }

    /// Opt-in: every `-` operand receives the full standard input (the reference behaviour
    /// of `comm` and `join`), instead of draining it at the first `-`.
    pub(crate) fn set_repeat_stdin(&mut self) { self.repeat_stdin = true; }

    /// Opt-in (`BR13-EX2`): starts the aggregate byte count at `seeded`, and drains of standard
    /// input are counted and bounded like any other input.
    pub(crate) fn set_aggregate(&mut self, seeded: u64) {
        self.aggregate = seeded;
        self.counting = true;
    }

    /// Opt-in (`BR13-EX2`): the first unreadable operand ends acquisition, so a later read cannot
    /// mask its diagnostic with a limit failure.
    pub(crate) fn set_stop_on_failure(&mut self) { self.stop_on_failure = true; }

    /// Gives every buffer back, for a caller that releases its state by hand (rule R10). Each
    /// container owns a cloned `Budget` handle, so the replacements are empty containers on the
    /// transfer account: the released ones free their block, release their charge and drop their
    /// handle instead of leaving the caller's live node pinned behind an overwritten value. The
    /// `inputs` and `failed` handles are read out and dropped by hand, then their emptied places
    /// overwritten: assigning whole containers would instantiate their drop glue (rule R10).
    pub(crate) fn release(&mut self) {
        let idle = headroom();
        self.operands = KVec::new_in(&idle);
        self.inputs.clear();
        self.inputs.shrink_to_fit();
        // SAFETY: the vector is empty and holds no allocation, so overwriting it without dropping
        // it leaks nothing; the read-out handle is the one dropped, exactly once.
        unsafe {
            drop(core::ptr::read(self.inputs.budget()));
            core::ptr::write(&mut self.inputs, KVec::new_in(&idle));
        }
        self.failed.clear();
        self.failed.shrink_to_fit();
        // SAFETY: as above for `inputs`.
        unsafe {
            drop(core::ptr::read(self.failed.budget()));
            core::ptr::write(&mut self.failed, KVec::new_in(&idle));
        }
        self.in_flight = None;
        self.stdin_cache = None;
    }

    fn take_stdin(&mut self, ctx: &mut CmdCtx<'_>, operand: Option<usize>) -> Result<(), Fail> {
        let budget = ctx.live_budget().clone();
        let data = if self.repeat_stdin && operand.is_some() {
            match &self.stdin_cache {
                Some(cached) => cached.try_clone()?,
                None => {
                    let drained = core::mem::replace(ctx.stdin(), KChunks::new_in(&budget));
                    self.stdin_cache = Some(drained.try_clone()?);
                    drained
                }
            }
        } else {
            core::mem::replace(ctx.stdin(), KChunks::new_in(&budget))
        };
        if self.counting {
            let max = ctx.limits().vals[I_INPUT_BYTES];
            if self.aggregate.saturating_add(data.len()) > max {
                return Err(limit(ctx, self.cmd, "aggregate input size", max, true, "maxInputBytes"));
            }
            self.aggregate = self.aggregate.saturating_add(data.len());
        }
        let units = data.len().div_ceil(BYTE_CHUNK as u64);
        ctx.charge_work(if operand.is_none() { units.max(1) } else { units })?;
        self.inputs.try_push(Input { operand, data })?;
        Ok(())
    }

    /// `Ok(None)`: every operand is settled. `Ok(Some(poll))`: the frame returns `poll` to the VM and
    /// calls `poll` again from its next `resume`, passing the `outcome` it received.
    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        if self.operands.is_empty() {
            if self.stdin_done { return Ok(None); }
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            self.take_stdin(ctx, None)?;
            self.stdin_done = true;
            return Ok(None);
        }
        while self.cursor < self.operands.len() {
            if self.stop_on_failure && !self.failed.is_empty() {
                return Ok(None);
            }
            if let Some(vfs) = self.in_flight.as_mut() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.in_flight = None;
                        match reply {
                            Ok(VfsReply::Bytes(data)) => {
                                ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64))?;
                                self.aggregate = self.aggregate.saturating_add(data.len());
                                self.inputs.try_push(Input { operand: Some(self.cursor), data })?;
                            }
                            Ok(_) => self.failed.try_push((self.cursor, Code::Io))?,
                            Err(Code::TooLarge) => {
                                let max = ctx.limits().vals[I_INPUT_BYTES];
                                return Err(limit(ctx, self.cmd, "aggregate input size", max, true, "maxInputBytes"));
                            }
                            Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                            Err(code) => self.failed.try_push((self.cursor, code))?,
                        }
                        self.cursor += 1;
                    }
                }
                continue;
            }
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            let op = self.operands[self.cursor].as_slice();
            if self.dash == Dash::Stdin && op == b"-" {
                self.take_stdin(ctx, Some(self.cursor))?;
                self.cursor += 1;
                continue;
            }
            // Reject empty and NUL-containing operands before VfsAccess::read_all (spec §4.2, S7).
            if op.is_empty() || op.contains(&0) {
                self.failed.try_push((self.cursor, Code::NotFound))?;
                self.cursor += 1;
                continue;
            }
            let max = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.aggregate);
            self.in_flight = Some(VfsAccess::read_all(ctx, op, max)?);
        }
        Ok(None)
    }

    /// The cursor cp rides on (`BR109-EX1`): its current operand index, advanced per source.
    pub(crate) fn index(&self) -> usize { self.cursor }
    pub(crate) fn advance(&mut self) { self.cursor = self.cursor.saturating_add(1); }
    /// The in-flight slot cp rides on (`BR109-EX1`): `poll` never runs for cp, so it stays free.
    pub(crate) fn access(&mut self) -> &mut Option<VfsAccess> { &mut self.in_flight }

    /// Index and failure code of the first unreadable operand, if any (failures are recorded in operand order).
    pub(crate) fn first_failed(&self) -> Option<(usize, Code)> { self.failed.first().copied() }
    #[allow(dead_code)]
    pub(crate) fn operands(&self) -> &[KBytes] { &self.operands }
    /// Inputs that were read, in operand order. Unreadable operands are absent.
    pub(crate) fn inputs(&self) -> &[Input] { &self.inputs }
    pub(crate) fn any_failed(&self) -> bool { !self.failed.is_empty() }

    /// Writes `<cmd>: <operand>: No such file or directory\n` to stderr for each unreadable operand.
    pub(crate) fn write_failures(&self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        for &(idx, _) in self.failed.iter() {
            let op = self.operands[idx].as_slice();
            write_stderr_parts(ctx, &[self.cmd.as_bytes(), b": ", op, b": No such file or directory\n"])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::{Budget, LimitId};
    use crate::util::bytes_in;

    /// `release` gives the containers back, not only their capacity: a caller that overwrites the
    /// value afterwards (`sed` clearing its inputs between operands) would skip the container
    /// destructors, so every container must already sit on the transfer account and the live
    /// charges must be gone.
    #[test]
    fn release_returns_the_container_handles() -> Result<(), String> {
        let live = Budget::root(LimitId(99), 1 << 30).map_err(|e| format!("{e:?}"))?;
        let base = live.used();
        let mut operands = KVec::new_in(&live);
        operands.try_push(bytes_in(b"/w/f", &live).map_err(|e| format!("{e:?}"))?).map_err(|e| format!("{e:?}"))?;
        let mut data = KChunks::new_in(&live);
        data.try_append(b"a\n").map_err(|e| format!("{e:?}"))?;
        let mut inputs = KVec::new_in(&live);
        inputs.try_push(Input { operand: Some(0), data }).map_err(|e| format!("{e:?}"))?;
        let mut failed = KVec::new_in(&live);
        failed.try_push((1, Code::Io)).map_err(|e| format!("{e:?}"))?;
        let mut ins = Inputs {
            cmd: "sed", operands, dash: Dash::Path, cursor: 0, in_flight: None, aggregate: 0,
            inputs, failed, stdin_done: false, repeat_stdin: false, counting: false,
            stop_on_failure: false, stdin_cache: None,
        };
        if live.used() <= base { return Err(format!("nothing held: {} base {base}", live.used())); }
        ins.release();
        if live.used() != base { return Err(format!("live {} base {base}", live.used())); }
        for h in [ins.operands.budget(), ins.inputs.budget(), ins.failed.budget()] {
            if h.limit() != LimitId::HEADROOM { return Err(format!("still on the live budget: {:?}", h.limit())); }
        }
        Ok(())
    }
}
