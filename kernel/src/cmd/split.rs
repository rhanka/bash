use super::support::{self, fs_err, Dash, Inputs, write_stderr_parts};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes,
    KVec, Outcome, VfsAccess, VfsPoll, BYTE_CHUNK};
use crate::fs::Code;
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "split", kind: CommandKind::Standard, flags: &["-l", "-b", "-a", "-d", "-n"], start,
}];

const HELP: &str = "split - split a file into pieces\n\nUsage: split [OPTION]... [FILE [PREFIX]]\n\nDescription:\n  Output pieces of FILE to PREFIXaa, PREFIXab, ...; default size is 1000 lines, and default PREFIX is 'x'.\n\nOptions:\n  -l N         Put N lines per output file\n  -b SIZE      Put SIZE bytes per output file (K, M, G suffixes)\n  -n CHUNKS    Split into CHUNKS equal-sized files\n  -d           Use numeric suffixes (00, 01, ...) instead of alphabetic\n  -a LENGTH    Use suffixes of length LENGTH (default: 2)\n  --additional-suffix=SUFFIX  Append SUFFIX to file names\n\nExamples:\n  split -l 100 file.txt        # Split into 100-line chunks\n  split -b 1M file.bin         # Split into 1MB chunks\n  split -n 5 file.txt          # Split into 5 equal parts\n  split -d file.txt part_      # part_00, part_01, ...\n  split -a 3 -d file.txt x     # x000, x001, ...\n";

fn count(opt: u8, mut raw: &[u8]) -> Option<u64> {
    let mut factor = 1;
    if opt == b'b' {
        if let Some((b'B' | b'b', rest)) = raw.split_last() { raw = rest; }
        if let Some((&unit, rest)) = raw.split_last() {
            if let Some(i) = b"KMGT".iter().position(|&b| b == unit.to_ascii_uppercase()) {
                factor = 1024u64 << (10 * i);
                raw = rest;
            }
        }
    }
    crate::util::parse_u64(raw).filter(|&v| v > 0).map(|v| v.saturating_mul(factor))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work(args.len() as u64 + 1)?;
    let (mut mode, mut size, mut width) = (b'l', 1000, 2);
    let (mut zero, mut extra) = (b'a', b"".as_slice());
    let (mut input, mut prefix) = (None, None);
    let mut options = true;
    let mut words = args.iter().map(KBytes::as_slice);
    while let Some(w) = words.next() {
        if !options || !w.starts_with(b"-") || w == b"-" {
            if input.is_none() { input = Some(w); }
            else if prefix.is_none() { prefix = Some(w); }
            else {
                write_stderr_parts(ctx, &[b"split: extra operand '", w, b"'\n"])?;
                return Ok(CmdPoll::Done(1));
            }
        } else if w == b"--" {
            options = false;
        } else if matches!(w, b"-d" | b"--numeric-suffixes") {
            zero = b'0';
        } else if let Some(text) = w.strip_prefix(b"--additional-suffix=") {
            extra = text;
        } else if w == b"--additional-suffix" {
            let Some(text) = words.next() else { return support::unknown_option(ctx, "split", w) };
            extra = text;
        } else if let [b'-', opt @ (b'l' | b'b' | b'n' | b'a'), rest @ ..] = w {
            let raw = if rest.is_empty() { words.next() } else { Some(rest) };
            let Some(raw) = raw else { return support::unknown_option(ctx, "split", w) };
            ctx.charge_work(raw.len() as u64 / BYTE_CHUNK as u64)?;
            let Some(value) = count(*opt, raw) else {
                if *opt != b'b' && !rest.iter().all(u8::is_ascii_digit) {
                    return support::unknown_option(ctx, "split", w);
                }
                let what: &[u8] = match opt {
                    b'l' => b"number of lines", b'n' => b"number of chunks",
                    b'a' => b"suffix length", _ => b"number of bytes",
                };
                write_stderr_parts(ctx, &[b"split: invalid ", what, b": '", raw, b"'\n"])?;
                return Ok(CmdPoll::Done(1));
            };
            if *opt == b'a' { width = value; }
            else { mode = *opt; size = value; }
        } else {
            return support::unknown_option(ctx, "split", w);
        }
    }
    let prefix = prefix.unwrap_or(b"x");
    let len = width.saturating_add(prefix.len() as u64).saturating_add(extra.len() as u64);
    let cap = ctx.limits().vals[crate::limits::I_STRING_LENGTH];
    if len > cap { return Err(support::limit(ctx, "split", "file name", cap, true, "maxStringLength")); }
    ctx.charge_work(len.div_ceil(BYTE_CHUNK as u64))?;
    let mut path = KBytes::with_capacity_in(usize::try_from(len).map_err(|_| crate::mem::MemError::Ceiling)?, ctx.live_budget())?;
    let end = prefix.len() + width as usize;
    path.try_extend_from_slice(prefix)?;
    path.try_resize(end, zero)?;
    path.try_extend_from_slice(extra)?;
    let radix: u64 = if zero == b'a' { 26 } else { 10 };
    let capacity = radix.saturating_pow(width.min(20) as u32);
    let mut files = KVec::new_in(ctx.live_budget());
    if let Some(file) = input { files.try_push(crate::util::bytes_in(file, ctx.live_budget())?)?; }
    let mut inputs = Inputs::new(ctx, "split", files, Dash::Stdin)?;
    inputs.set_aggregate(0);
    inputs.set_stop_on_failure();
    finish_frame(ctx, Split {
        inputs: ManuallyDrop::new(inputs), path: ManuallyDrop::new(path),
        end, zero, capacity, mode, size, offset: 0, remaining: 0, checking: true,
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
