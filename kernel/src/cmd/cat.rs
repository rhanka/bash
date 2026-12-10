use super::support::{fmt_u64, help, invalid_bundle_opt, unknown_option, wants_help, write_stderr_parts};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome};
use crate::fiber::{io, BYTE_CHUNK};
use crate::fs::Code;
use crate::mem::MemError;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "cat",
    kind: CommandKind::Standard,
    flags: &["-A", "-b", "-e", "-n", "-s", "-t", "-v"],
    start,
}];

const HELP: &str = "cat - concatenate files and print on the standard output\n\nUsage: cat [OPTION]... [FILE]...\n\nOptions:\n  -A, --show-all         equivalent to -vET\n  -b, --number-nonblank  number nonempty output lines, overrides -n\n  -e                     equivalent to -vE\n  -E, --show-ends        display $ at end of each line\n  -n, --number           number all output lines\n  -s, --squeeze-blank    suppress repeated empty output lines\n  -t                     equivalent to -vT\n  -T, --show-tabs        display TAB characters as ^I\n  -u                     (ignored)\n  -v, --show-nonprinting use ^ and M- notation, except for LFD and TAB\n      --help             display this help and exit\n";

const LONGS: &[(&[u8], u8)] = &[
    (b"--number", 1),
    (b"--number-nonblank", 2),
    (b"--squeeze-blank", 4),
    (b"--show-ends", 8),
    (b"--show-tabs", 16),
    (b"--show-nonprinting", 32),
    (b"--show-all", 56),
];

fn short_bit(c: u8) -> u8 {
    match c {
        b'n' => 1,
        b'b' => 2,
        b's' => 4,
        b'E' => 8,
        b'T' => 16,
        b'v' => 32,
        b'e' => 40,
        b't' => 48,
        b'A' => 56,
        b'u' => 0,
        _ => 255,
    }
}

/// Mixed option/operand scan shared by the streaming commands: options and operands may be
/// interleaved until the first `--`; `longs` maps long words to mask bits and `short_bit`
/// maps a bundle letter to its bit (255 = invalid). The scan completes before any output.
pub(crate) fn scan_mixed(
    ctx: &mut CmdCtx<'_>,
    cmd: &str,
    mut args: KVec<KBytes>,
    longs: &[(&[u8], u8)],
    short_bit: fn(u8) -> u8,
) -> Result<Result<(u8, KVec<KBytes>), CmdPoll>, Fail> {
    let budget = ctx.live_budget().clone();
    let mut mask = 0u8;
    let mut operands = KVec::new_in(&budget);
    let mut options_done = false;
    let mut i = 0usize;
    while let Some(w) = args.get(i).map(KBytes::as_slice) {
        let mut is_operand = true;
        if !options_done && w == b"--" {
            options_done = true;
            is_operand = false;
        } else if !options_done && w.len() > 1 && w.first() == Some(&b'-') {
            is_operand = false;
            if w.starts_with(b"--") {
                let mut found = false;
                for &(word, bit) in longs.iter() {
                    if w == word {
                        mask |= bit;
                        found = true;
                    }
                }
                if !found {
                    return Ok(Err(unknown_option(ctx, cmd, w)?));
                }
            } else {
                let mut j = 1usize;
                while let Some(&c) = w.get(j) {
                    let bit = short_bit(c);
                    if bit == 255 {
                        return Ok(Err(invalid_bundle_opt(ctx, cmd, w.get(j..).unwrap_or(b""))?));
                    }
                    mask |= bit;
                    j = j.saturating_add(1);
                }
            }
        }
        if is_operand {
            if let Some(slot) = args.get_mut(i) {
                operands.try_push(core::mem::replace(slot, KBytes::new_in(&budget)))?;
            }
        }
        i = i.saturating_add(1);
    }
    Ok(Ok((mask, operands)))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if wants_help(&args) {
        return help(ctx, HELP);
    }
    let (mask, mut operands) = match scan_mixed(ctx, "cat", args, LONGS, short_bit)? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    if operands.is_empty() {
        let mut dash = KBytes::new_in(ctx.live_budget());
        dash.try_extend_from_slice(b"-")?;
        operands.try_push(dash)?;
    }
    let mut cat = Cat {
        mask,
        operands,
        index: 0,
        path: None,
        offset: 0,
        failed: false,
        next_no: 1,
        at_start: true,
        prev_blank: false,
    };
    let poll = cat.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(cat, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(frame));
    }
    Ok(poll)
}

struct Cat {
    mask: u8,
    operands: KVec<KBytes>,
    index: usize,
    path: Option<KBytes>,
    offset: u64,
    failed: bool,
    next_no: u64,
    at_start: bool,
    prev_blank: bool,
}

struct OutBuf {
    buf: [u8; 1024],
    len: usize,
}

impl OutBuf {
    fn push(&mut self, ctx: &mut CmdCtx<'_>, data: &[u8]) -> Result<(), Fail> {
        let mut rest = data;
        while !rest.is_empty() {
            if self.len == self.buf.len() {
                let full = self.len;
                ctx.stdout(self.buf.get(..full).unwrap_or(b""))?;
                self.len = 0;
            }
            let take = rest.len().min(self.buf.len().saturating_sub(self.len));
            if let (Some(dst), Some(src)) = (self.buf.get_mut(self.len..self.len.saturating_add(take)), rest.get(..take)) {
                dst.copy_from_slice(src);
            }
            self.len = self.len.saturating_add(take);
            rest = rest.get(take..).unwrap_or(b"");
        }
        Ok(())
    }
    fn flush(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        if self.len > 0 {
            ctx.stdout(self.buf.get(..self.len).unwrap_or(b""))?;
            self.len = 0;
        }
        Ok(())
    }
}

/// Caret notation for bytes below 0x80: control bytes (TAB and LF included, for the inner
/// form of meta bytes) as `^` plus byte+64, DEL as `^?`, printable bytes as themselves
/// padded with a zero second byte.
const NOTATION: [[u8; 2]; 128] = {
    let mut table = [[0u8; 2]; 128];
    let mut i = 0usize;
    while i < 128 {
        table[i] = if i < 0x20 {
            [b'^', (i as u8).saturating_add(64)]
        } else if i == 0x7f {
            [b'^', b'?']
        } else {
            [i as u8, 0]
        };
        i += 1;
    }
    table
};

impl Cat {
    fn numbering(&self) -> u8 {
        if self.mask & 2 != 0 {
            2
        } else if self.mask & 1 != 0 {
            1
        } else {
            0
        }
    }

    fn emit_field(&mut self, ctx: &mut CmdCtx<'_>, out: &mut OutBuf) -> Result<(), Fail> {
        let mut nb = [0u8; 20];
        let digits = fmt_u64(self.next_no, &mut nb);
        self.next_no = self.next_no.saturating_add(1);
        let mut tmp = [0u8; 28];
        let pad = 6usize.saturating_sub(digits.len());
        if let Some(head) = tmp.get_mut(..pad) {
            for slot in head.iter_mut() {
                *slot = b' ';
            }
        }
        let end = pad.saturating_add(digits.len());
        if let Some(dst) = tmp.get_mut(pad..end) {
            dst.copy_from_slice(digits);
        }
        if let Some(tab) = tmp.get_mut(end) {
            *tab = b'\t';
        }
        out.push(ctx, tmp.get(..end.saturating_add(1)).unwrap_or(b""))
    }

    fn emit_byte(&mut self, ctx: &mut CmdCtx<'_>, out: &mut OutBuf, b: u8) -> Result<(), Fail> {
        if b == b'\t' {
            return if self.mask & 16 != 0 { out.push(ctx, b"^I") } else { out.push(ctx, b"\t") };
        }
        if self.mask & 32 == 0 {
            return out.push(ctx, &[b]);
        }
        let x = if b >= 0x80 {
            out.push(ctx, b"M-")?;
            b - 0x80
        } else {
            b
        };
        let entry = NOTATION.get(usize::from(x)).copied().unwrap_or([x, 0]);
        let take = usize::from(entry[1] != 0).saturating_add(1);
        out.push(ctx, entry.get(..take).unwrap_or(b""))
    }

    fn transform(&mut self, ctx: &mut CmdCtx<'_>, bytes: &[u8]) -> Result<(), Fail> {
        if self.mask == 0 {
            return ctx.stdout(bytes);
        }
        let mut out = OutBuf { buf: [0u8; 1024], len: 0 };
        for &b in bytes {
            if self.at_start {
                if b == b'\n' {
                    if !(self.mask & 4 != 0 && self.prev_blank) {
                        if self.numbering() == 1 {
                            self.emit_field(ctx, &mut out)?;
                        }
                        if self.mask & 8 != 0 {
                            out.push(ctx, b"$")?;
                        }
                        out.push(ctx, b"\n")?;
                        self.prev_blank = true;
                    }
                } else {
                    if self.numbering() != 0 {
                        self.emit_field(ctx, &mut out)?;
                    }
                    self.at_start = false;
                    self.emit_byte(ctx, &mut out, b)?;
                }
            } else if b == b'\n' {
                if self.mask & 8 != 0 {
                    out.push(ctx, b"$")?;
                }
                out.push(ctx, b"\n")?;
                self.at_start = true;
                self.prev_blank = false;
            } else {
                self.emit_byte(ctx, &mut out, b)?;
            }
        }
        out.flush(ctx)
    }

    fn read_file<'a>(
        &mut self,
        ctx: &CmdCtx<'_>,
        outcome: Option<Outcome<'a>>,
    ) -> Result<io::Read<'a>, Code> {
        if self.path.is_none() {
            let resolved = match self.operands.get(self.index) {
                Some(op) => ctx.vfs().resolve(ctx.cwd(), op.as_slice())?,
                None => return Err(Code::NotFound),
            };
            self.path = Some(resolved);
        }
        let Some(path) = self.path.as_deref() else {
            return Err(Code::NotFound);
        };
        io::read_file(ctx, path, self.offset, outcome)
    }

    fn diagnose(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        if let Some(op) = self.operands.get(self.index).map(KBytes::as_slice) {
            write_stderr_parts(ctx, &[b"cat: ", op, b": No such file or directory\n"])?;
        }
        self.failed = true;
        Ok(())
    }
}

impl CmdFrame for Cat {
    fn resume(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        while let Some(operand) = self.operands.get(self.index).map(KBytes::as_slice) {
            if operand == b"-" {
                if ctx.stdin().is_empty() {
                    self.index = self.index.saturating_add(1);
                    continue;
                }
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                ctx.charge_work(1)?;
                let mut buffer = [0u8; BYTE_CHUNK];
                let len = ctx.stdin().read_at(0, &mut buffer);
                ctx.stdin().drain_front(len, |_| {});
                if len > 0 {
                    let chunk = buffer.get(..len).unwrap_or(b"");
                    self.transform(ctx, chunk)?;
                }
                if len < BYTE_CHUNK {
                    self.index = self.index.saturating_add(1);
                }
                continue;
            }
            if outcome.is_none() {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                if operand.is_empty() || operand.contains(&0) {
                    self.diagnose(ctx)?;
                    self.index = self.index.saturating_add(1);
                    self.path = None;
                    self.offset = 0;
                    continue;
                }
                if let Some(path) = &self.path {
                    io::charge_path(ctx, path.len())?;
                } else {
                    io::charge_resolve(ctx, operand)?;
                }
            }
            let read = self.read_file(ctx, outcome.take());
            let bytes = match read {
                Ok(io::Read::Local(ref bytes)) => bytes.as_slice(),
                Ok(io::Read::Mounted(bytes)) => bytes,
                Ok(io::Read::Host(req)) => return Ok(CmdPoll::Host(req)),
                Err(Code::NoSpace) => return Err(MemError::Ceiling.into()),
                Err(_) => {
                    self.diagnose(ctx)?;
                    &[]
                }
            };
            let blen = bytes.len();
            self.transform(ctx, bytes)?;
            if blen == BYTE_CHUNK {
                self.offset = self.offset.saturating_add(BYTE_CHUNK as u64);
                continue;
            }
            self.index = self.index.saturating_add(1);
            self.path = None;
            self.offset = 0;
        }
        Ok(CmdPoll::Done(i32::from(self.failed)))
    }
}
