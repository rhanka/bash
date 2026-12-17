//! Data mode of the checksum commands (spec L9c-hash §3): one `<hex>  <name>` line per operand, in
//! operand order, and the diagnostic of an unreadable operand on **standard output** at its own
//! position — the reference prints it there, not on standard error, and keeps going.
use super::hashsum_digest::{cmd_of, feed, Feed, Hasher};
use super::fs_err;
use super::Inputs;
use crate::cmd::{CmdCtx, CmdPoll};
use crate::fiber::Fail;
use crate::fs::Code;
use crate::hash::HashAlg;
use crate::mem::{KBytes, KVec};

pub(crate) struct Data {
    /// The operand under way and the failure cursor that stays aligned with it.
    op: usize,
    failed: usize,
    /// The cursor into the readable inputs.
    ii: usize,
    hasher: Option<Hasher>,
    chunk: usize,
    off: usize,
}

impl Data {
    pub(crate) fn new(alg: HashAlg) -> Self {
        Self { op: 0, failed: 0, ii: 0, hasher: Some(Hasher::new(alg)), chunk: 0, off: 0 }
    }

    /// Digests every operand, or standard input when there is none.
    pub(crate) fn run(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        inputs: &Inputs,
        alg: HashAlg,
        out: &mut KVec<u8>,
    ) -> Result<Option<CmdPoll>, Fail> {
        let n = inputs.operands().len();
        let total = if n == 0 { 1 } else { n };
        while self.op < total {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            let unreadable = inputs.failures().get(self.failed).map(|&(i, _)| i) == Some(self.op);
            if unreadable {
                let operand = inputs.operands().get(self.op).map(KBytes::as_slice).unwrap_or(b"");
                out.clear();
                out.try_extend_from_slice(cmd_of(alg).as_bytes())?;
                out.try_extend_from_slice(b": ")?;
                out.try_extend_from_slice(operand)?;
                out.try_extend_from_slice(b": ")?;
                out.try_extend_from_slice(fs_err::reason(Code::NotFound).as_bytes())?;
                out.try_push(b'\n')?;
                ctx.stdout(&*out)?;
                self.failed = self.failed.saturating_add(1);
                self.op = self.op.saturating_add(1);
                continue;
            }
            let Some(inp) = inputs.inputs().get(self.ii) else { break };
            let Some(hasher) = self.hasher.as_mut() else { break };
            match feed(hasher, &inp.data, &mut self.chunk, &mut self.off, ctx)? {
                Feed::Yielded => return Ok(Some(CmdPoll::Yield)),
                Feed::Exhausted => {}
            }
            let Some(done) = self.hasher.take() else { break };
            let mut hex = [0u8; 64];
            let hn = done.hex(&mut hex);
            self.hasher = Some(Hasher::new(alg));
            let name: &[u8] = if self.op < n {
                inputs.operands().get(self.op).map(KBytes::as_slice).unwrap_or(b"")
            } else {
                b"-"
            };
            out.clear();
            out.try_extend_from_slice(hex.get(..hn).unwrap_or(b""))?;
            out.try_extend_from_slice(b"  ")?;
            out.try_extend_from_slice(name)?;
            out.try_push(b'\n')?;
            ctx.charge_work(1)?;
            ctx.stdout(&*out)?;
            self.op = self.op.saturating_add(1);
            self.ii = self.ii.saturating_add(1);
            self.chunk = 0;
            self.off = 0;
        }
        Ok(None)
    }
}
