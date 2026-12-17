//! One check line of `md5sum -c` and its friends (spec L9c-hash §4.1, §4.2): parse it, read the named
//! file, digest it and print the verdict. A named file that cannot be read is a failed line, never a
//! fatal error, and the reference keeps walking the list.
use super::hashsum_digest::{feed, Feed, Hasher};
use super::hashsum_line::parse_line;
use crate::cmd::{CmdCtx, CmdPoll, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::Fail;
use crate::fs::Code;
use crate::hash::HashAlg;
use crate::limits::I_INPUT_BYTES;
use crate::mem::{KChunks, KVec, MemError};

/// What a check line did: nothing (it does not match the grammar), a verdict printed, or a poll.
pub(crate) enum Line {
    Skipped,
    Printed,
    Pending(CmdPoll),
}

pub(crate) struct Verify {
    /// The checked file once read, and the read in flight before that.
    src: Option<KChunks>,
    access: Option<VfsAccess>,
    hasher: Option<Hasher>,
    chunk: usize,
    off: usize,
    fails: u64,
}

impl Verify {
    pub(crate) fn new(alg: HashAlg) -> Self {
        Self { src: None, access: None, hasher: Some(Hasher::new(alg)), chunk: 0, off: 0, fails: 0 }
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
        line: &[u8],
        alg: HashAlg,
        out: &mut KVec<u8>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Line, Fail> {
        let Some((hex_end, name_start)) = parse_line(line) else { return Ok(Line::Skipped) };
        loop {
            if let Some(src) = self.src.as_ref() {
                let Some(hasher) = self.hasher.as_mut() else { return Ok(Line::Skipped) };
                match feed(hasher, src, &mut self.chunk, &mut self.off, ctx)? {
                    Feed::Yielded => return Ok(Line::Pending(CmdPoll::Yield)),
                    Feed::Exhausted => {}
                }
                let tail: &[u8] = match self.hasher.take() {
                    Some(done) => {
                        let mut hex = [0u8; 64];
                        let hn = done.hex(&mut hex);
                        self.hasher = Some(Hasher::new(alg));
                        if hex.get(..hn).is_some_and(|h| h.eq_ignore_ascii_case(line.get(..hex_end).unwrap_or(b""))) {
                            b": OK\n"
                        } else {
                            b": FAILED\n"
                        }
                    }
                    None => b": FAILED\n",
                };
                self.verdict(ctx, line, name_start, out, tail)?;
                return Ok(Line::Printed);
            }
            if self.access.is_none() {
                let max = ctx.limits().vals[I_INPUT_BYTES];
                self.access = Some(VfsAccess::read_all(ctx, line.get(name_start..).unwrap_or(b""), max)?);
            }
            let step = match self.access.as_mut() {
                Some(access) => access.poll(ctx, outcome.take())?,
                None => return Ok(Line::Skipped),
            };
            match step {
                VfsPoll::Pending(poll) => return Ok(Line::Pending(poll)),
                VfsPoll::Ready(Ok(VfsReply::Bytes(data))) => self.src = Some(data),
                VfsPoll::Ready(Err(Code::NoSpace)) => return Err(Fail::Mem(MemError::Ceiling)),
                // §4.2: unreadable or not a file at all.
                VfsPoll::Ready(_) => {
                    self.access = None;
                    self.verdict(ctx, line, name_start, out, b": FAILED open or read\n")?;
                    return Ok(Line::Printed);
                }
            }
        }
    }

    /// `<name><tail>` on standard output, and one failed line counted for every tail but `: OK`.
    fn verdict(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        line: &[u8],
        name_start: usize,
        out: &mut KVec<u8>,
        tail: &[u8],
    ) -> Result<(), Fail> {
        out.clear();
        out.try_extend_from_slice(line.get(name_start..).unwrap_or(b""))?;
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
