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
    let (mut i, mut files, mut after_dd) = (0, 0, false);
    while let Some(arg) = args.get(i) {
        let w = if after_dd { &[] } else { arg.as_slice() };
        i += 1;
        let [b'-', flag, tail @ ..] = w else {
            // Compact operands in place without duplicating argument bytes.
            if let Some([dst, .., src]) = args.get_mut(files..i) { core::mem::swap(dst, src); }
            files += 1;
            continue;
        };
        if w == b"--" { after_dd = true; continue; }
        if matches!(w, b"-a" | b"--all") { continue; }
        let (kind, value) = match flag {
            b'n' | b'e' | b't' if tail.is_empty() => {
                let Some(next) = args.get(i) else { return support::unknown_option(ctx, CMD, w) };
                i += 1;
                (*flag, next.as_slice())
            }
            b'e' | b't' if tail.len() <= 3 && support::utf8::utf16_len(tail) == 1 => (*flag, tail),
            b'n' | b'0'..=b'9' if tail.iter().all(u8::is_ascii_digit) => {
                (b'n', if *flag == b'n' { tail } else { w.get(1..).unwrap_or_default() })
            }
            _ => return support::unknown_option(ctx, CMD, w),
        };
        let invalid: &[u8] = match kind {
            b'n' => match parse_minimum(value) {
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

// The separate -n argument permits ECMAScript whitespace before its decimal prefix.
fn parse_minimum(value: &[u8]) -> Option<i64> {
    let text = value.utf8_chunks().next()?.valid();
    let trimmed = text.trim_start_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()));
    support::parse_js_int(trimmed.as_bytes())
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

// Reserve 22 octal digits and the trailing space. Short fields include leading spaces.
fn offset(mut n: u64, radix: u8, buf: &mut [u8; 23]) -> &[u8] {
    if radix == 0 { return b""; }
    let mut i = 22;
    if radix == 10 {
        let [_, _, digits @ .., _] = buf;
        i -= support::fmt_u64(n, digits).len();
    } else {
        // Radix codes 3 and 4 are the bits per octal or hexadecimal digit.
        let mask = (1u64 << radix) - 1;
        for slot in buf.iter_mut().rev().skip(1) {
            let d = (n & mask) as u8;
            *slot = d + if d < 10 { b'0' } else { b'a' - 10 };
            i -= 1;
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
            let at = if self.copying { self.start } else { self.pos };
            let limit = if self.copying { (self.pos - self.start).min(BYTE_CHUNK as u64) as usize } else { BYTE_CHUNK };
            let count = data.read_at(at, buf.get_mut(..limit).unwrap_or_default());
            if self.copying {
                self.out.try_append(buf.get(..count).unwrap_or_default())?;
                self.start += count as u64;
                if self.start < self.pos { continue; }
                self.out.try_append(b"\n")?;
                self.copying = false;
                self.pos += 1;
                self.start = self.pos;
            } else if count == 0 && self.start == self.pos {
                self.file += 1;
                self.pos = 0;
                self.start = 0;
            } else {
                // A zero terminator at EOF also closes a run ending on a chunk boundary.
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

#[cfg(test)]
mod tests {
    use crate::fiber::{CancelReason, Fiber, Opts, Step};
    use crate::fs::Vfs;
    use crate::mem::{Budget, KRc, LimitId};
    use crate::shell::{Config, Shell};

    #[test]
    fn wide_offsets_do_not_truncate() -> Result<(), &'static str> {
        for (value, radix, want) in [
            (10_000_000, 10, "10000000 "),
            (u64::MAX, 4, "ffffffffffffffff "),
            (u64::MAX, 3, "1777777777777777777777 "),
        ] {
            if super::offset(value, radix, &mut [b' '; 23]) != want.as_bytes() {
                return Err("offset wider than seven columns");
            }
        }
        Ok(())
    }

    fn spawn() -> Result<Fiber, &'static str> {
        let ceil = 1 << 30;
        crate::mem::testing::reset(ceil);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "meta")?;
        let root = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "volume")?;
        let vfs = KRc::try_new_in(root, &meta).map_err(|_| "volume handle")?;
        let sh = Shell::create(vfs, &Config::default(), ceil).map_err(|_| "shell")?;
        let shell = KRc::try_new_in(sh, &meta).map_err(|_| "shell handle")?;
        let opts = Opts { script: b"strings -tx -n257", ..Opts::default() };
        Fiber::spawn(shell, None, &opts).map_err(|_| "fiber")
    }

    #[test]
    fn fuel_one_preserves_runs_and_releases_suspended_buffers() -> Result<(), &'static str> {
        // Discard a 256-byte candidate. The next run ends at EOF on a block boundary.
        let mut input = vec![b'a'; 256];
        input.push(0);
        input.resize(65536, b'b');
        let mut expected = b"    101 ".to_vec();
        expected.extend_from_slice(input.get(257..).ok_or("fixture")?);
        expected.push(b'\n');
        for ending in ["complete", "cancel", "drop"] {
            let mut f = spawn()?;
            let live = f.live_budget().clone();
            f.write_stdin(&input, true).map_err(|_| "stdin")?;
            let mut output = Vec::new();
            let mut suspended = 0;
            for _ in 0..1000 {
                let step = f.run(1);
                f.drain_output(false, 1 << 20, |chunk| output.extend_from_slice(chunk));
                match step {
                    Step::OutOfFuel => {
                        if f.active.is_some() { suspended += 1; }
                        if suspended >= 2 && ending == "drop" { break; }
                        if !output.is_empty() && ending == "cancel" {
                            if f.cancel(CancelReason::Aborted).exit != 124 { return Err("cancel"); }
                            break;
                        }
                    }
                    Step::Done(r) if ending == "complete" && r.exit == 0 && output == expected => break,
                    _ => return Err("unexpected step or output"),
                }
            }
            if suspended < 2 || (ending == "complete" && !f.stderr_chunk(1).is_empty()) {
                return Err("expected suspension and a clean completion");
            }
            if ending != "drop" && !f.is_done() { return Err("did not finish"); }
            drop(f);
            if live.used() != 0 || live.ref_count() != 1 { return Err("retained live budget"); }
        }
        Ok(())
    }
}
