use super::support::{self, fs_err, Dash, Inputs, write_stderr_parts};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes,
    KVec, Outcome, VfsAccess, VfsPoll, BYTE_CHUNK};
use crate::fs::Code;
use crate::util::bytes_in;
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "split", kind: CommandKind::Standard, flags: &["-l", "-b", "-a", "-d", "-n"], start,
}];

const HELP: &str = "split - split a file into pieces\n\nUsage: split [OPTION]... [FILE [PREFIX]]\n\nDescription:\n  Output pieces of FILE to PREFIXaa, PREFIXab, ...; default size is 1000 lines, and default PREFIX is 'x'.\n\nOptions:\n  -l N         Put N lines per output file\n  -b SIZE      Put SIZE bytes per output file (K, M, G suffixes)\n  -n CHUNKS    Split into CHUNKS equal-sized files\n  -d           Use numeric suffixes (00, 01, ...) instead of alphabetic\n  -a LENGTH    Use suffixes of length LENGTH (default: 2)\n  --additional-suffix=SUFFIX  Append SUFFIX to file names\n\nExamples:\n  split -l 100 file.txt        # Split into 100-line chunks\n  split -b 1M file.bin         # Split into 1MB chunks\n  split -n 5 file.txt          # Split into 5 equal parts\n  split -d file.txt part_      # part_00, part_01, ...\n  split -a 3 -d file.txt x     # x000, x001, ...\n";

const MAX_FILES: u64 = 100_000;

fn count(opt: u8, mut raw: &[u8]) -> u64 {
    let mut shift = 0;
    if opt == b'b' {
        if let Some((b'B' | b'b', rest)) = raw.split_last() { raw = rest; }
        if let Some((&unit, rest)) = raw.split_last() {
            if let Some(i) = b"KMGTP".iter().position(|&b| b == unit.to_ascii_uppercase()) {
                shift = 10 * (i + 1);
                raw = rest;
            }
        }
    }
    let n = crate::util::parse_u64(raw).unwrap_or(0);
    let max = if opt == b'a' { 1_000_000 } else { crate::num::MAX_SAFE_INT >> shift };
    if n > max { 0 } else { n << shift }
}

fn diagnostic(ctx: &mut CmdCtx<'_>, reason: &[u8], value: &[u8], tail: &[u8]) -> Result<CmdPoll, Fail> {
    write_stderr_parts(ctx, &[b"split: ", reason, value, tail])?;
    Ok(CmdPoll::Done(1))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work(args.len() as u64 + 1)?;
    let (mut mode, mut size, mut width) = (b'l', 1000, 2);
    let (mut zero, mut extra) = (b'a', b"".as_slice());
    let (mut input, mut prefix, mut surplus) = (None, None, None);
    let mut options = true;
    let mut words = args.iter().map(KBytes::as_slice);
    while let Some(w) = words.next() {
        if !options || !w.starts_with(b"-") || w == b"-" {
            if input.is_none() { input = Some(w); }
            else if prefix.is_none() { prefix = Some(w); }
            else if surplus.is_none() { surplus = Some(w); }
        } else if w == b"--" {
            options = false;
        } else if matches!(w, b"-d" | b"--numeric-suffixes") {
            zero = b'0';
        } else if let Some(rest) = w.strip_prefix(b"--additional-suffix".as_slice()) {
            let text = if rest.is_empty() { words.next() } else { rest.strip_prefix(b"=".as_slice()) };
            let Some(text) = text else { return support::unknown_option(ctx, "split", w) };
            extra = text;
        } else if let [b'-', opt @ (b'l' | b'b' | b'n' | b'a'), rest @ ..] = w {
            let raw = if rest.is_empty() { words.next() } else { Some(rest) };
            let Some(raw) = raw else { return support::unknown_option(ctx, "split", w) };
            ctx.charge_work(raw.len() as u64 / BYTE_CHUNK as u64)?;
            let value = count(*opt, raw);
            if value == 0 {
                // Attached counts require digits, but -b accepts any single-line argument.
                let malformed = if *opt == b'b' {
                    rest.iter().any(|b| matches!(b, b'\r' | b'\n'))
                        || rest.windows(3).any(|s| matches!(s, [0xe2, 0x80, 0xa8 | 0xa9]))
                } else { !rest.iter().all(u8::is_ascii_digit) };
                if malformed { return support::unknown_option(ctx, "split", w); }
                return diagnostic(ctx, match opt {
                    b'l' => b"invalid number of lines: '", b'n' => b"invalid number of chunks: '",
                    b'a' => b"invalid suffix length: '", _ => b"invalid number of bytes: '",
                }, raw, b"'\n");
            };
            if *opt == b'a' { width = value as u32; }
            else { mode = *opt; size = value; }
        } else {
            return support::unknown_option(ctx, "split", w);
        }
    }
    if let Some(w) = surplus { return diagnostic(ctx, b"extra operand '", w, b"'\n"); }
    let prefix = prefix.unwrap_or(b"x");
    let len = u64::from(width) + prefix.len() as u64 + extra.len() as u64;
    let cap = ctx.limits().vals[crate::limits::I_STRING_LENGTH].min(usize::MAX as u64);
    if len > cap { return Err(support::limit(ctx, "split", "file name", cap, true, "maxStringLength")); }
    ctx.charge_work(len.div_ceil(BYTE_CHUNK as u64))?;
    let mut path = KBytes::with_capacity_in(len as usize, ctx.live_budget())?;
    let end = prefix.len() + width as usize;
    path.try_extend_from_slice(prefix)?;
    let extra = bytes_in(extra, ctx.live_budget())?;
    // Five digits in either radix already cover every legal output count.
    let radix = if zero == b'a' { 26 } else { 10 };
    let mut capacity = 1;
    for _ in 0..width.min(5) { capacity *= radix; }
    let capacity = capacity.min(MAX_FILES);
    let mut files = KVec::new_in(ctx.live_budget());
    if let Some(file) = input { files.try_push(bytes_in(file, ctx.live_budget())?)?; }
    let mut inputs = Inputs::new(ctx, "split", files, Dash::Stdin)?;
    inputs.set_aggregate(0);
    inputs.set_stop_on_failure();
    finish_frame(ctx, Split {
        inputs: ManuallyDrop::new(inputs), path: ManuallyDrop::new(path), extra: ManuallyDrop::new(extra),
        start: prefix.len(), end, zero, capacity, mode, size, offset: 0, remaining: 0,
    })
}

struct Split {
    inputs: ManuallyDrop<Inputs>,
    path: ManuallyDrop<KBytes>,
    extra: ManuallyDrop<KBytes>,
    start: usize,
    end: usize,
    zero: u8,
    capacity: u64,
    mode: u8,
    size: u64,
    offset: u64,
    remaining: u64,
}

impl Split {
    #[inline(never)]
    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        // A large -a must not turn a single fuel unit into a full-width fill.
        while self.path.len() < self.end {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            let n = self.end.min(self.path.len().saturating_add(BYTE_CHUNK));
            self.path.try_resize(n, self.zero)?;
            if n == self.end { self.path.try_extend_from_slice(&self.extra)?; }
        }
        if self.inputs.inputs().is_empty() {
            if let Some(poll) = self.inputs.poll(ctx, outcome.take())? { return Ok(poll); }
            if self.inputs.any_failed() {
                self.inputs.write_failures(ctx)?;
                return Ok(CmdPoll::Done(1));
            }
            let Some(input) = self.inputs.inputs().first() else { return Ok(CmdPoll::Done(0)) };
            let len = input.data.len();
            if len == 0 { return Ok(CmdPoll::Done(0)); }
            if self.mode == b'n' {
                if self.size > MAX_FILES { return self.excess(ctx, self.size); }
                self.size = len.div_ceil(self.size);
            }
            // Byte length bounds line count. Count lines only if the bound exceeds a limit.
            let pieces = len.div_ceil(self.size);
            if pieces > self.capacity {
                if self.mode != b'l' { return self.excess(ctx, pieces); }
                self.remaining = len;
            }
        }
        loop {
            if self.remaining == 0 {
                if let Some(write) = self.inputs.access() {
                    match write.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(poll) => return Ok(poll),
                        VfsPoll::Ready(reply) => if let Err(code) = reply {
                            if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
                            return self.write_error(ctx, code);
                        }
                    }
                    *self.inputs.access() = None;
                    if self.inputs.inputs().first().is_none_or(|i| self.offset == i.data.len()) {
                        return Ok(CmdPoll::Done(0));
                    }
                    let last = if self.zero == b'a' { b'z' } else { b'9' };
                    for digit in self.path.get_mut(self.start..self.end).unwrap_or_default().iter_mut().rev() {
                        if *digit < last { *digit += 1; break; }
                        *digit = self.zero;
                    }
                }
                ctx.charge_work(1 + self.path.len() as u64 / BYTE_CHUNK as u64)?;
                let write = VfsAccess::write_all(ctx, &self.path, b"", false, true, Some(0o644), None)?;
                // A host batch must fit the resolved path and at least one data byte.
                if ctx.vfs().resolve_host_mount(&write.a).is_some_and(|(_, p)| p.len() >= super::VFS_CHUNK - super::HOST_REQ_FIXED) {
                    return self.write_error(ctx, Code::TooLarge);
                }
                *self.inputs.access() = Some(write);
                self.remaining = self.size;
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let Some(input) = self.inputs.inputs().first() else { return Err(Fail::Work) };
            let mut buf = [0; BYTE_CHUNK];
            let n = input.data.read_at(self.offset, &mut buf);
            let mut used = n;
            for (i, &byte) in buf.iter().take(n).enumerate() {
                if self.mode != b'l' || byte == b'\n' {
                    self.remaining -= 1;
                    if self.remaining == 0 {
                        used = i + 1;
                        break;
                    }
                }
            }
            self.offset += used as u64;
            let eof = self.offset == input.data.len();
            let chunk = buf.get(..used).unwrap_or_default();
            if let Some(write) = self.inputs.access() {
                write.data.try_extend_from_slice(chunk)?;
                if eof { self.remaining = 0; }
            } else if eof {
                // The counting pass subtracted one per LF from the byte length.
                let lines = self.offset - self.remaining + u64::from(chunk.last() != Some(&b'\n'));
                let pieces = lines.div_ceil(self.size);
                if pieces > self.capacity { return self.excess(ctx, pieces); }
                self.offset = 0;
                self.remaining = 0;
            }
        }
    }

    fn write_error(&self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<CmdPoll, Fail> {
        fs_err::diag(ctx, "split", "write", &self.path, code)?;
        Ok(CmdPoll::Done(1))
    }

    fn excess(&self, ctx: &mut CmdCtx<'_>, pieces: u64) -> Result<CmdPoll, Fail> {
        let mut buf = [0; 20];
        if pieces > MAX_FILES {
            diagnostic(ctx, b"too many output files (", support::fmt_u64(pieces, &mut buf), b"), limit is 100000\n")
        } else {
            diagnostic(ctx, b"output file suffixes exhausted at ", support::fmt_u64(self.capacity, &mut buf), b" files\n")
        }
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
        self.extra.release();
    }
}
