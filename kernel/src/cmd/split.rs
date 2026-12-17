use super::support::{self, fs_err, Dash, Inputs, write_stderr_parts};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes,
    KVec, Outcome, VfsAccess, VfsPoll, BYTE_CHUNK};
use crate::fs::Code;
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "split", kind: CommandKind::Standard, flags: &[], start,
}];

fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let mut path = if args.len() == 2 {
        args.pop().ok_or(Fail::Work)?
    } else {
        crate::util::bytes_in(b"x", ctx.live_budget())?
    };
    if args.len() > 1 { return support::usage_error(ctx, "split", b"extra operand", 1); }
    let mut inputs = Inputs::new(ctx, "split", args, Dash::Stdin)?;
    inputs.set_aggregate(0);
    inputs.set_stop_on_failure();
    let end = path.len().saturating_add(2);
    path.try_resize(end, b'a')?;
    finish_frame(ctx, Split {
        inputs: ManuallyDrop::new(inputs), path: ManuallyDrop::new(path),
        end, zero: b'a', capacity: 676, mode: b'l', size: 1000,
        offset: 0, remaining: 0, checking: true,
    })
}

struct Split {
    inputs: ManuallyDrop<Inputs>,
    path: ManuallyDrop<KBytes>,
    end: usize,
    zero: u8,
    capacity: u64,
    mode: u8,
    size: u64,
    offset: u64,
    remaining: u64,
    checking: bool,
}

impl Split {
    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.inputs.inputs().is_empty() {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            if self.inputs.any_failed() {
                self.inputs.write_failures(ctx)?;
                return Ok(CmdPoll::Done(1));
            }
            let Some(input) = self.inputs.inputs().first() else { return Ok(CmdPoll::Done(0)) };
            let len = input.data.len();
            if len == 0 { return Ok(CmdPoll::Done(0)); }
            if self.mode == b'n' { self.size = len.div_ceil(self.size); }
            self.remaining = self.capacity.saturating_mul(self.size);
            // Each unit needs at least one byte. Only lines may need a counting pass.
            if len <= self.remaining { self.checking = false; self.remaining = 0; }
            else if self.mode != b'l' { return self.exhausted(ctx); }
        }
        loop {
            if !self.checking && self.remaining == 0 {
                if let Some(write) = self.inputs.access() {
                    match write.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(poll) => return Ok(poll),
                        VfsPoll::Ready(Err(Code::NoSpace)) => return Err(fs_err::fail_of(Code::NoSpace)),
                        VfsPoll::Ready(Err(code)) => {
                            fs_err::diag(ctx, "split", "write", &self.path, code)?;
                            return Ok(CmdPoll::Done(1));
                        }
                        VfsPoll::Ready(Ok(_)) => {}
                    }
                    *self.inputs.access() = None;
                    if self.inputs.inputs().first().is_none_or(|i| self.offset == i.data.len()) {
                        return Ok(CmdPoll::Done(0));
                    }
                    let last = if self.zero == b'a' { b'z' } else { b'9' };
                    for digit in self.path.get_mut(..self.end).unwrap_or_default().iter_mut().rev() {
                        if *digit < last { *digit += 1; break; }
                        *digit = self.zero;
                    }
                }
                ctx.charge_work(1 + self.path.len() as u64 / BYTE_CHUNK as u64)?;
                *self.inputs.access() = Some(VfsAccess::write_all(ctx, &self.path, b"", false, true, Some(0o644), None)?);
                self.remaining = self.size;
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let Some(input) = self.inputs.inputs().first() else { return Err(Fail::Work) };
            let mut buf = [0; BYTE_CHUNK];
            let n = input.data.read_at(self.offset, &mut buf);
            let mut bytes = buf.get(..n).unwrap_or_default();
            if self.mode == b'l' {
                for (i, &byte) in bytes.iter().enumerate() {
                    if byte == b'\n' {
                        self.remaining -= 1;
                        if self.remaining == 0 {
                            bytes = bytes.get(..=i).unwrap_or_default();
                            break;
                        }
                    }
                }
            } else {
                let take = self.remaining.min(n as u64);
                self.remaining -= take;
                bytes = bytes.get(..take as usize).unwrap_or_default();
            }
            self.offset += bytes.len() as u64;
            if self.offset == input.data.len() {
                self.remaining = 0;
                if self.checking {
                    self.checking = false;
                    self.offset = 0;
                    continue;
                }
            }
            if self.checking {
                if self.remaining == 0 { return self.exhausted(ctx); }
            } else if let Some(write) = self.inputs.access() {
                // Fill the pending write directly, without a second whole-piece copy.
                write.data.try_extend_from_slice(bytes)?;
            }
        }
    }

    fn exhausted(&self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        write_stderr_parts(ctx, &[b"split: output file suffixes exhausted at ",
            support::fmt_u64(self.capacity, &mut [0; 20]), b" files\n"])?;
        Ok(CmdPoll::Done(1))
    }
}

impl CmdFrame for Split {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let result = self.drive(ctx, outcome);
        if matches!(result, Ok(CmdPoll::Done(_)) | Err(_)) { self.release(); }
        result
    }

    fn release(&mut self) {
        self.inputs.release();
        self.path.release();
    }
}
