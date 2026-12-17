use super::support::{self, Dash, Inputs};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KChunks, KVec, Outcome};
use core::mem::{replace, ManuallyDrop};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "od", kind: CommandKind::Standard, flags: &["-A", "-c", "-N", "-t"], start,
}];

struct Od {
    args: KVec<KBytes>, arg: usize, files: KVec<KBytes>,
    formats: KBytes, chars: bool, hide: bool,
    inputs: ManuallyDrop<Option<Inputs>>, file: usize, pos: u64,
    block: [u8; 16], filled: usize, offset: u64, row: usize,
    out: KChunks, written: u64, done: bool,
}

// Like diff, release the budget handles on terminal polls and on cancellation (R10).
struct Frame(ManuallyDrop<Od>);

impl CmdFrame for Frame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let result = self.0.poll(ctx, outcome);
        if matches!(result, Ok(CmdPoll::Done(_)) | Err(_)) { self.release(); }
        result
    }

    fn release(&mut self) {
        let f = &mut *self.0;
        f.args.release();
        f.files.release();
        f.formats.release();
        if let Some(inputs) = f.inputs.as_mut() { inputs.release(); }
        f.out.release();
    }
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let b = ctx.live_budget();
    let frame = Od {
        args, arg: 0, files: KVec::new_in(b), formats: KBytes::new_in(b), chars: false, hide: false,
        inputs: ManuallyDrop::new(None), file: 0, pos: 0,
        block: [0; 16], filled: 0, offset: 0, row: 0,
        out: KChunks::new_in(b), written: 0, done: false,
    };
    finish_frame(ctx, Frame(ManuallyDrop::new(frame)))
}

impl Od {
    fn poll(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.inputs.is_none() {
            while let Some(word) = self.args.get(self.arg) {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                ctx.charge_work(1)?;
                self.arg += 1;
                let next = self.args.get(self.arg).map(KBytes::as_slice);
                let format = match word.as_slice() {
                    b"-c" => b'c',
                    b"-t" => {
                        // Only nonempty words are consumed. Unknown types add no row.
                        let Some(kind @ [_, ..]) = next else { continue; };
                        self.arg += 1;
                        match kind {
                            b"x1" => b'x',
                            b"c" => b'c',
                            [b'o', ..] => b'o',
                            _ => continue,
                        }
                    }
                    b"-An" => { self.hide = true; continue; }
                    b"-A" if next == Some(b"n") => { self.hide = true; self.arg += 1; continue; }
                    [b'-', _, ..] => continue,
                    _ => {
                        if let Some(slot) = self.args.get_mut(self.arg - 1) {
                            self.files.try_push(replace(slot, KBytes::new_in(ctx.live_budget())))?;
                        }
                        continue;
                    }
                };
                self.chars |= format == b'c';
                self.formats.try_push(format)?;
            }
            if self.formats.is_empty() { self.formats.try_push(b'o')?; }
            self.args.release();
            let files = replace(&mut self.files, KVec::new_in(ctx.live_budget()));
            let mut inputs = Inputs::new(ctx, "od", files, Dash::Stdin)?;
            inputs.set_aggregate(0);
            inputs.set_repeat_stdin();
            inputs.set_stop_on_failure();
            self.inputs = ManuallyDrop::new(Some(inputs));
        }
        let inputs = self.inputs.as_mut().ok_or(Fail::Output)?;
        if let Some(poll) = inputs.poll(ctx, outcome)? { return Ok(poll); }
        if inputs.any_failed() {
            inputs.write_failures(ctx)?;
            return Ok(CmdPoll::Done(1));
        }
        let cap = crate::limits::index_of("maxLoopIterations")
            .and_then(|i| ctx.limits().vals.get(i).copied()).unwrap_or(u64::MAX);
        // Each format emits one field per byte, across all operands.
        let max_bytes = cap / self.formats.len().max(1) as u64;
        while !self.done {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            // A block can span arbitrarily many empty operands. Resume at each file and row.
            if let Some(input) = inputs.inputs().get(self.file) {
                if let Some(tail) = self.block.get_mut(self.filled..).filter(|s| !s.is_empty()) {
                    let n = input.data.read_at(self.pos, tail);
                    self.filled += n;
                    self.pos += n as u64;
                    if self.pos == input.data.len() { self.file += 1; self.pos = 0; }
                    continue;
                }
            }
            // Append fixed-width fields directly. At most one 16-byte row precedes each cap check.
            if self.offset + self.filled as u64 > max_bytes {
                return Err(support::limit(ctx, "od", "format work", cap, false, "maxLoopIterations"));
            }
            if self.filled == 0 {
                if !self.hide && self.offset != 0 { address(&mut self.out, self.offset, b'\n')?; }
                self.done = true;
            } else if let Some(&fmt) = self.formats.get(self.row) {
                if !self.hide {
                    if self.row == 0 { address(&mut self.out, self.offset, b' ')?; }
                    else { self.out.try_append(b"        ")?; }
                }
                for &byte in self.block.iter().take(self.filled) {
                    let field = cell(fmt, byte);
                    let pad = usize::from(fmt == b'x' && !self.chars);
                    self.out.try_append(field.get(pad..).ok_or(Fail::Output)?)?;
                }
                self.out.try_append(b"\n")?;
                self.row += 1;
            } else {
                self.offset += self.filled as u64;
                self.filled = 0;
                self.row = 0;
            }
            support::check_out_len(ctx, "od", self.out.len())?;
        }
        support::flush_chunks(ctx, &self.out, &mut self.written)
    }
}

fn address(out: &mut KChunks, mut n: u64, end: u8) -> Result<(), Fail> {
    let mut buf = [b'0'; 23];
    buf[22] = end;
    let mut i = 22usize;
    while n != 0 {
        i -= 1;
        if let Some(d) = buf.get_mut(i) { *d += (n & 7) as u8; }
        n >>= 3;
    }
    out.try_append(buf.get(i.min(15)..).ok_or(Fail::Output)?)?;
    Ok(())
}

fn hex(n: u8) -> u8 { if n < 10 { b'0' + n } else { b'a' + (n - 10) } }

fn cell(fmt: u8, b: u8) -> [u8; 4] {
    match (fmt, b) {
        (b'x', _) => [32, 32, hex(b >> 4), hex(b & 15)],
        (b'c', 32..=126) => [32, 32, 32, b],
        (b'c', 0 | 7..=13) => [32, 32, b'\\', b"abtnvfr".get(b.wrapping_sub(7) as usize).copied().unwrap_or(b'0')],
        _ => [32, b'0' + (b >> 6), b'0' + ((b >> 3) & 7), b'0' + (b & 7)],
    }
}

#[cfg(test)]
mod tests {
    use super::{address, cell};

    #[test]
    fn address_keeps_high_octal_digits() -> Result<(), &'static str> {
        for (offset, expected) in [
            (0, "0000000\n"), (16, "0000020\n"), (0o7777777, "7777777\n"),
            (0o10000000, "10000000\n"), (u64::MAX, "1777777777777777777777\n"),
        ] {
            let budget = crate::mem::Budget::root(crate::mem::LimitId(30), 4096).map_err(|_| "budget")?;
            let mut out = super::KChunks::new_in(&budget);
            address(&mut out, offset, b'\n').map_err(|_| "address")?;
            let mut buf = [0; 23];
            let n = out.read_at(0, &mut buf);
            if buf.get(..n) != Some(expected.as_bytes()) { return Err("octal address"); }
        }
        Ok(())
    }

    #[test]
    fn character_fields_match_binary_dump() -> Result<(), &'static str> {
        for (byte, expected) in [
            (0, b"  \\0"), (1, b" 001"), (7, b"  \\a"), (8, b"  \\b"), (9, b"  \\t"),
            (10, b"  \\n"), (11, b"  \\v"), (12, b"  \\f"), (13, b"  \\r"),
            (32, b"    "), (92, b"   \\"), (126, b"   ~"), (127, b" 177"), (255, b" 377"),
        ] {
            if cell(b'c', byte) != *expected { return Err("character field"); }
        }
        Ok(())
    }
}
