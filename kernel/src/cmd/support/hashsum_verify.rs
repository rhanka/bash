//! One check line of `md5sum -c` and its friends (spec L9c-hash §4.1, §4.2): parse it, read the named
//! file, digest it and print the verdict. A named file that cannot be read is a failed line, never a
//! fatal error, and the reference keeps walking the list.
use super::hashsum_digest::{feed, Feed, Hasher};
use super::hashsum_line::parse_line;
use super::Inputs;
use crate::cmd::{CmdCtx, CmdPoll, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::Fail;
use crate::fs::Code;
use crate::hash::HashAlg;
use crate::limits::I_INPUT_BYTES;
use crate::mem::{KChunks, KVec, MemError};

pub(crate) struct Verify {
    /// The checked file once read, and the read in flight before that.
    src: Option<KChunks>,
    access: Option<VfsAccess>,
    hasher: Hasher,
    chunk: usize,
    off: usize,
    fails: u64,
}

impl Verify {
    pub(crate) fn new(alg: HashAlg) -> Self {
        Self { src: None, access: None, hasher: Hasher::new(alg), chunk: 0, off: 0, fails: 0 }
    }

    /// Whether any line failed, which is the exit status of the command.
    pub(crate) fn failed(&self) -> bool {
        self.fails != 0
    }

    /// The number of failed lines, for the end-of-run warning.
    pub(crate) fn count(&self) -> u64 {
        self.fails
    }

    /// Drives one line to its verdict, resuming it from `src`, `chunk` and `off` across polls.
    pub(crate) fn line(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        inputs: &mut Inputs,
        line: &[u8],
        alg: HashAlg,
        out: &mut KVec<u8>,
        outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        let Some((hex_end, name_start)) = parse_line(line) else { return Ok(None) };
        let name = line.get(name_start..).unwrap_or(b"");
        let source = if name == b"-" {
            inputs.check_stdin(ctx)
        } else {
            if self.src.is_none() {
                if self.access.is_none() {
                    let max = ctx.limits().vals[I_INPUT_BYTES];
                    self.access = Some(VfsAccess::read_all(ctx, name, max)?);
                }
                let Some(access) = self.access.as_mut() else { return Ok(None) };
                match access.poll(ctx, outcome)? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(Ok(VfsReply::Bytes(data))) => self.src = Some(data),
                    VfsPoll::Ready(Err(Code::NoSpace)) => return Err(Fail::Mem(MemError::Ceiling)),
                    VfsPoll::Ready(_) => {
                        self.verdict(ctx, name, out, b": FAILED open or read\n")?;
                        return Ok(None);
                    }
                }
            }
            self.src.as_ref()
        };
        let Some(src) = source else { return Ok(None) };
        let hasher = &mut self.hasher;
        if let Feed::Yielded = feed(hasher, src, &mut self.chunk, &mut self.off, ctx)? {
            return Ok(Some(CmdPoll::Yield));
        }
        let mut hex = [0u8; 64];
        let n = core::mem::replace(hasher, Hasher::new(alg)).hex(&mut hex);
        let want = line.get(..hex_end).unwrap_or(b"");
        let ok = hex.get(..n).is_some_and(|h| h.eq_ignore_ascii_case(want));
        self.verdict(ctx, name, out, if ok { b": OK\n" } else { b": FAILED\n" })?;
        Ok(None)
    }

    /// `<name><tail>` on standard output, and one failed line counted for every tail but `: OK`.
    fn verdict(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        name: &[u8],
        out: &mut KVec<u8>,
        tail: &[u8],
    ) -> Result<(), Fail> {
        out.clear();
        out.try_extend_from_slice(name)?;
        out.try_extend_from_slice(tail)?;
        if tail != b": OK\n" {
            self.fails = self.fails.saturating_add(1);
        }
        self.src = None;
        self.access = None;
        self.chunk = 0;
        self.off = 0;
        ctx.charge_work(1)?;
        ctx.stdout(&*out)
    }
}
