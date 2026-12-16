use super::{
    CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome,
};
use crate::fiber::BYTE_CHUNK;

pub const SPEC: &[super::CommandSpec] = &[CommandSpec {
    name: "echo",
    kind: CommandKind::Standard,
    flags: &["-n", "-e", "-E"],
    start,
}];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let mut echo = Echo {
        args,
        index: 0,
        offset: 0,
        end: 0,
        first: 0,
        started_arg: false,
        flags: true,
        newline: true,
        escapes: ctx.xpg_echo,
    };
    let poll = echo.resume(ctx, None)?;
    if matches!(poll, CmdPoll::Yield) {
        let frame = KBox::try_new_in(echo, &ctx.fiber.live).map_err(|(_, e)| e)?;
        ctx.suspend(crate::kbox_unsize!(frame, dyn CmdFrame));
    }
    Ok(poll)
}

struct Echo {
    args: KVec<KBytes>,
    index: usize,
    offset: usize,
    end: usize,
    first: usize,
    started_arg: bool,
    flags: bool,
    newline: bool,
    escapes: bool,
}

impl CmdFrame for Echo {
    fn resume(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        _outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        while let Some(arg) = self.args.get(self.index) {
            if !ctx.fiber.tick() {
                return Ok(CmdPoll::Yield);
            }
            if self.flags {
                match arg.as_slice() {
                    b"-n" => self.newline = false,
                    b"-e" => self.escapes = true,
                    b"-E" => self.escapes = false,
                    b"-ne" | b"-en" => {
                        self.newline = false;
                        self.escapes = true;
                    }
                    _ => self.flags = false,
                }
                if self.flags {
                    self.index += 1;
                    continue;
                }
                self.first = self.index;
            }

            if !self.started_arg {
                if self.index != self.first {
                    ctx.stdout(b" ")?;
                }
                self.started_arg = true;
                if !self.escapes {
                    self.end = arg.len();
                    if !ctx.fiber.out_len_ok(self.end as u64) {
                        return Err(Fail::Output);
                    }
                }
            }

            if self.offset == self.end && self.escapes && arg.get(self.offset) == Some(&b'\\') {
                let Some(n) = escape(ctx, &arg[self.offset..])? else {
                    return Ok(CmdPoll::Done(0));
                };
                self.offset += n;
                self.end = self.offset;
            } else if self.offset == arg.len() {
                self.index += 1;
                self.offset = 0;
                self.end = 0;
                self.started_arg = false;
            } else if self.escapes && self.end < arg.len() && arg[self.end] != b'\\' {
                // Scan ahead for the end of this literal span before writing it.
                let chunk = &arg[self.end..(self.end + BYTE_CHUNK).min(arg.len())];
                self.end += chunk
                    .iter()
                    .position(|&b| b == b'\\')
                    .unwrap_or(chunk.len());
                if (self.end == arg.len() || arg[self.end] == b'\\')
                    && !ctx.fiber.out_len_ok((self.end - self.offset) as u64)
                {
                    return Err(Fail::Output);
                }
            } else {
                let end = (self.offset + BYTE_CHUNK).min(self.end);
                ctx.stdout(&arg[self.offset..end])?;
                self.offset = end;
            }
        }
        if self.newline {
            ctx.stdout(b"\n")?;
        }
        Ok(CmdPoll::Done(0))
    }
}

#[inline(never)]
fn escape(ctx: &mut CmdCtx<'_>, text: &[u8]) -> Result<Option<usize>, Fail> {
    let Some(decoded) = escape_decode(text) else {
        ctx.stdout(text)?;
        return Ok(Some(1));
    };
    let (byte, consumed) = match decoded {
        Esc::Stop => return Ok(None),
        Esc::Literal(used) => {
            ctx.stdout(&text[..used])?;
            return Ok(Some(used));
        }
        Esc::Scalar(c, used) => {
            ctx.stdout(c.encode_utf8(&mut [0; 4]).as_bytes())?;
            return Ok(Some(used));
        }
        Esc::Byte(byte, used) => (byte, used),
    };
    // Escape-decoded bytes reach the output unchanged, as in main: only a triple that would forge
    // the kernel sentinel form of a generated lone-surrogate half (lead 0xF5, then the continuations
    // 0x80..=0x9F and 0x80..=0xBF, see `push_lone_surrogate`) is borne as Latin-1 scalars instead.
    if byte == 0xF5 {
        if let Some(rest) = text.get(consumed..) {
            if let Some(Esc::Byte(second, used2)) = escape_decode(rest) {
                if (second & 0xE0) == 0x80 {
                    if let Some(Esc::Byte(third, used3)) = rest.get(used2..).and_then(escape_decode) {
                        if (third & 0xC0) == 0x80 {
                            for b in [byte, second, third] {
                                write_latin1(ctx, b)?;
                            }
                            return Ok(Some(consumed + used2 + used3));
                        }
                    }
                }
            }
        }
    }
    ctx.stdout(&[byte])?;
    Ok(Some(consumed))
}

/// Writes one byte as the UTF-8 form of its Latin-1 scalar (`U+00XX`).
fn write_latin1(ctx: &mut CmdCtx<'_>, byte: u8) -> Result<(), Fail> {
    let mut enc = [0u8; 4];
    ctx.stdout((byte as char).encode_utf8(&mut enc).as_bytes())
}

enum Esc {
    Byte(u8, usize),
    Scalar(char, usize),
    Literal(usize),
    Stop,
}

/// The one decode of the escape at `text` (starting at the backslash): the byte it produces, the
/// scalar a `\u`/`\U` expands to, the literal span an unknown or digit-less escape writes, or the
/// `\c` stop. `None` only when `text` is a lone trailing backslash.
#[inline(never)]
fn escape_decode(text: &[u8]) -> Option<Esc> {
    let code = *text.get(1)?;
    Some(match code {
        b'\\' => Esc::Byte(b'\\', 2),
        b'n' => Esc::Byte(b'\n', 2),
        b't' => Esc::Byte(b'\t', 2),
        b'r' => Esc::Byte(b'\r', 2),
        b'a' => Esc::Byte(7, 2),
        b'b' => Esc::Byte(8, 2),
        b'f' => Esc::Byte(12, 2),
        b'v' => Esc::Byte(11, 2),
        b'e' | b'E' => Esc::Byte(27, 2),
        b'c' => Esc::Stop,
        b'0' | b'x' | b'u' | b'U' => {
            let (radix, max) = match code {
                b'0' => (8, 3),
                b'x' => (16, 2),
                b'u' => (16, 4),
                _ => (16, 8),
            };
            let mut value = 0u32;
            let mut used = 2usize;
            for &digit in text[2..].iter().take(max) {
                let Some(digit) = (digit as char).to_digit(radix) else { break };
                value = value * radix + digit;
                used += 1;
            }
            if (used == 2 && code != b'0') || value > 0x10ffff {
                Esc::Literal(used)
            } else if matches!(code, b'u' | b'U') {
                Esc::Scalar(char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER), used)
            } else {
                Esc::Byte(value as u8, used)
            }
        }
        _ => Esc::Literal(2),
    })
}
