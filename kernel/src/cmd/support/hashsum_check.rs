//! The list walker of check mode (spec L9c-hash §4.3): every valid line of every check input gets a
//! verdict, and the run ends on one warning line on **standard output** when a line did not match.
use super::hashsum_digest::cmd_of;
use super::hashsum_verify::{Line, Verify};
use super::lines::{index_into, ix_at, ix_count, line_bytes};
use super::{fmt_u64, Inputs};
use crate::cmd::{CmdCtx, CmdPoll, Outcome};
use crate::fiber::Fail;
use crate::hash::HashAlg;
use crate::mem::{Budget, KVec};

pub(crate) struct Check {
    /// The check input under way, its line index and the line being verified.
    idx: usize,
    lines: KVec<u64>,
    line: KVec<u8>,
    loaded: bool,
    li: usize,
    verify: Verify,
}

impl Check {
    pub(crate) fn new(budget: &Budget, alg: HashAlg) -> Self {
        Self {
            idx: 0,
            lines: KVec::new_in(budget),
            line: KVec::new_in(budget),
            loaded: false,
            li: 0,
            verify: Verify::new(alg),
        }
    }

    /// Whether any line failed, which is the exit status of the command.
    pub(crate) fn failed(&self) -> bool {
        self.verify.failed()
    }

    pub(crate) fn run(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        inputs: &Inputs,
        alg: HashAlg,
        out: &mut KVec<u8>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        while self.idx < inputs.inputs().len() {
            if !self.loaded {
                if let Some(inp) = inputs.inputs().get(self.idx) {
                    index_into(&inp.data, &mut |u| ctx.charge_work(u), &mut self.lines, 0)?;
                }
                self.loaded = true;
                self.li = 0;
            }
            while self.li < ix_count(&self.lines) {
                if ctx.should_yield() {
                    return Ok(Some(CmdPoll::Yield));
                }
                let Some(ix) = ix_at(&self.lines, self.li) else { break };
                let Some(inp) = inputs.inputs().get(self.idx) else { break };
                line_bytes(&inp.data, &ix, &mut self.line)?;
                match self.verify.line(ctx, &self.line, alg, out, outcome.take())? {
                    Line::Skipped | Line::Printed => self.li = self.li.saturating_add(1),
                    Line::Pending(poll) => return Ok(Some(poll)),
                }
            }
            self.idx = self.idx.saturating_add(1);
            self.loaded = false;
            self.li = 0;
        }
        if self.verify.failed() {
            let mut digits = [0u8; 20];
            let fails = self.verify.count();
            out.clear();
            out.try_extend_from_slice(cmd_of(alg).as_bytes())?;
            out.try_extend_from_slice(b": WARNING: ")?;
            out.try_extend_from_slice(fmt_u64(fails, &mut digits))?;
            out.try_extend_from_slice(b" computed checksum")?;
            if fails > 1 {
                out.try_push(b's')?;
            }
            out.try_extend_from_slice(b" did NOT match\n")?;
            ctx.stdout(&*out)?;
        }
        Ok(None)
    }
}
