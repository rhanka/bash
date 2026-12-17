// L9c §5.2. The input stays in Inputs, so even a long candidate run needs only two offsets.
use super::support::{self, Dash, Inputs};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KChunks, KVec, Outcome, BYTE_CHUNK};
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "strings", kind: CommandKind::Standard, flags: &["-n", "-t", "-a", "-e"], start }];
const CMD: &str = "strings";
const HELP: &str = "strings - print the sequences of printable characters in files\n\nUsage: strings [OPTION]... [FILE]...\n\nDescription:\n  For each FILE, print the printable character sequences that are at least MIN characters long. If no FILE is specified, standard input is read.\n\nOptions:\n  -n MIN       Print sequences of at least MIN characters (default: 4)\n  -t FORMAT    Print offset before each string (o=octal, x=hex, d=decimal)\n  -a           Scan the entire file (default behavior)\n  -e ENCODING  Select character encoding (s=7-bit, S=8-bit)\n\nExamples:\n  strings file.bin          # Extract strings (min 4 chars)\n  strings -n 8 file.bin     # Extract strings (min 8 chars)\n  strings -t x file.bin     # Show hex offset\n  echo 'hello' | strings    # Read from stdin\n";

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work(args.len() as u64 + 1)?;
    let (mut minimum, mut radix) = (4, 0);
    let (mut i, mut files) = (0, 0);
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        i += 1;
        let (kind, value) = match w {
            b"-a" | b"--all" => continue,
            [b'-', k @ (b'n' | b'e' | b't')] => {
                let Some(next) = args.get(i) else { return support::unknown_option(ctx, CMD, w) };
                i += 1;
                (*k, next.as_slice())
            }
            [b'-', k @ (b'e' | b't'), v @ ..] if v.len() == 1 => (*k, v),
            [b'-', _, ..] => {
                let tail = w.get(1..).unwrap_or_default();
                let digits = tail.strip_prefix(b"n").unwrap_or(tail);
                if !digits.iter().all(u8::is_ascii_digit) { return support::unknown_option(ctx, CMD, w); }
                (b'n', digits)
            }
            _ => {
                if let Some([dst, .., src]) = args.get_mut(files..i) { core::mem::swap(dst, src); }
                files += 1;
                continue;
            }
        };
        let invalid: &[u8] = match kind {
            b'n' => match support::parse_js_int(value) {
                Some(n) if n > 0 => { minimum = n as u64; continue; }
                _ => b"minimum string length",
            },
            b't' => {
                radix = match value { b"o" => 3, b"x" => 4, b"d" => 10, _ => 0 };
                if radix != 0 { continue; }
                b"radix"
            }
            _ if matches!(value, b"s" | b"S") => continue,
            _ => b"encoding",
        };
        support::write_stderr_parts(ctx, &[b"strings: invalid ", invalid, b": '", value, b"'\n"])?;
        return Ok(CmdPoll::Done(1));
    }
    args.truncate(files);
    let mut inputs = Inputs::new(ctx, CMD, args, Dash::Stdin)?;
    inputs.set_aggregate(0);
    inputs.set_stop_on_failure();
    inputs.set_repeat_stdin();
    finish_frame(ctx, Frame {
        inputs: ManuallyDrop::new(inputs), out: ManuallyDrop::new(KChunks::new_in(ctx.live_budget())),
        minimum, radix, file: 0, pos: 0, start: 0, copying: false, written: 0,
    })
}

struct Frame {
    inputs: ManuallyDrop<Inputs>, out: ManuallyDrop<KChunks>,
    minimum: u64, radix: u8, file: usize, pos: u64, start: u64, copying: bool, written: u64,
}

impl CmdFrame for Frame {
    fn release(&mut self) { self.inputs.release(); self.out.release(); }

    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let result = self.step(ctx, outcome);
        if matches!(result, Err(_) | Ok(CmdPoll::Done(_))) { self.release(); }
        result
    }
}

// Decimal uses the shared formatter. Octal and hex use three or four bits per digit.
fn offset(mut n: u64, radix: u8, buf: &mut [u8; 23]) -> &[u8] {
    if radix == 0 { return b""; }
    let mut i = 22;
    if radix == 10 {
        let mut dec = [0; 20];
        let digits = support::fmt_u64(n, &mut dec);
        i -= digits.len();
        for (dst, byte) in buf.iter_mut().skip(i).zip(digits) { *dst = *byte; }
    } else {
        loop {
            i -= 1;
            let d = (n & ((1 << radix) - 1)) as u8;
            if let Some(b) = buf.get_mut(i) { *b = if d < 10 { b'0' + d } else { b'a' + (d - 10) }; }
            n >>= radix;
            if n == 0 { break; }
        }
    }
    buf.get(i.min(15)..).unwrap_or_default()
}

impl Frame {
    fn step(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if let Some(poll) = self.inputs.poll(ctx, outcome)? { return Ok(poll); }
        let mut buf = [0; BYTE_CHUNK];
        while let Some(input) = self.inputs.inputs().get(self.file) {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let data = &input.data;
            if self.copying {
                let count = data.read_at(self.start, &mut buf).min((self.pos - self.start) as usize);
                self.out.try_append(buf.get(..count).unwrap_or_default())?;
                self.start += count as u64;
                if self.start < self.pos { continue; }
                self.out.try_append(b"\n")?;
                self.copying = false;
                self.pos += 1;
                self.start = self.pos;
            } else if self.pos > data.len() {
                self.file += 1;
                self.pos = 0;
                self.start = 0;
            } else {
                // A zero terminator at EOF also closes a run ending on a chunk boundary.
                let count = data.read_at(self.pos, &mut buf);
                if let Some(end) = buf.get_mut(count) { *end = 0; }
                for &b in buf.iter().take(count + 1) {
                    if !matches!(b, b'\t' | 32..=126) {
                        let len = self.pos - self.start;
                        if len >= self.minimum {
                            let mut field = [b' '; 23];
                            let prefix = offset(self.start, self.radix, &mut field);
                            support::check_out_len(ctx, CMD, self.out.len() + prefix.len() as u64 + len + 1)?;
                            self.out.try_append(prefix)?;
                            self.copying = true;
                            break;
                        }
                        self.start = self.pos + 1;
                    }
                    self.pos += 1;
                }
            }
        }
        if let CmdPoll::Yield = support::flush_chunks(ctx, &self.out, &mut self.written)? { return Ok(CmdPoll::Yield); }
        self.inputs.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(self.inputs.any_failed())))
    }
}
