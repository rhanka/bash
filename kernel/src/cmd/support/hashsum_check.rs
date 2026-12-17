//! The list walker of check mode (spec L9c-hash §4.3): every valid line of every check input gets a
//! verdict, and the run ends on one warning line on **standard output** when a line did not match.
use super::hashsum_digest::cmd_of;
use super::hashsum_verify::Verify;
use super::lines::{is_text, LineScan, LineStep};
use super::{fmt_u64, Inputs};
use crate::cmd::{CmdCtx, CmdPoll, Outcome};
use crate::fiber::Fail;
use crate::hash::HashAlg;
use crate::mem::{Budget, KVec};

pub(crate) struct Check {
    scan: LineScan,
    line: KVec<u8>,
    operand: Option<usize>,
    skip_bom: bool,
    verify: Verify,
}

impl Check {
    pub(crate) fn new(budget: &Budget, alg: HashAlg) -> Self {
        Self {
            scan: LineScan::new(budget), line: KVec::new_in(budget),
            operand: None, skip_bom: false, verify: Verify::new(alg),
        }
    }

    pub(crate) fn release(&mut self) {
        self.scan.release();
        self.line.release();
        self.verify.release();
    }

    pub(crate) fn failed(&self) -> bool { self.verify.fails != 0 }

    pub(crate) fn run(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        inputs: &mut Inputs,
        alg: HashAlg,
        out: &mut KVec<u8>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        loop {
            // Retain the current line while its file read or digest is suspended.
            if self.line.is_empty() {
                let line = match self.scan.poll_line(ctx, inputs)? {
                    LineStep::Line(line) => line,
                    LineStep::Yield => return Ok(Some(CmdPoll::Yield)),
                    LineStep::Done => break,
                };
                let op = line.operand.unwrap_or_default();
                let first = self.operand.replace(op) != Some(op);
                self.skip_bom = first && line.text.starts_with(b"\xef\xbb\xbf");
                // Invalid UTF-8 stdin falls back to bytes, retaining its BOM.
                if self.skip_bom && inputs.operands().get(op).is_none_or(|p| p.as_slice() == b"-") {
                    if let Some(stdin) = inputs.check_stdin(ctx) {
                        self.skip_bom = is_text(stdin, &mut |u| ctx.charge_work(u))?;
                    }
                }
                self.line = line.text;
            }
            let line = if self.skip_bom { self.line.get(3..).unwrap_or(b"") } else { &self.line };
            if let Some(poll) = self.verify.line(ctx, inputs, line, alg, out, outcome.take())? {
                return Ok(Some(poll));
            }
            self.line.clear();
        }
        if self.failed() {
            let mut digits = [0u8; 20];
            let fails = self.verify.fails;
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
