//! `${p@P}` prompt escapes. Clock escapes read the fiber virtual clock with `$TZ` (`V11`):
//! the host clock and time zone never leak into the sandbox.
use super::expand::BYTE_CHUNK;
use super::{Fail, Fiber};
use crate::format::{format_strftime, FormatLimitKind};
use crate::limits::{I_STRING_LENGTH, I_WORK_UNITS};
use crate::mem::KBytes;

impl Fiber {
    fn env_or<'a>(&'a self, names: &[&[u8]], fallback: &'a [u8]) -> &'a [u8] {
        names
            .iter()
            .find_map(|n| self.env.get(n).map(|e| e.value.as_slice()).filter(|v| !v.is_empty()))
            .unwrap_or(fallback)
    }

    fn clock(&self, fmt: &[u8], out: &mut KBytes) -> Result<(), Fail> {
        let epoch = (self.shell.virt_ms.get() / 1000) as i64;
        let tz = self.env.get(b"TZ").map(|e| e.value.as_slice());
        let room = (self.shell.lim.vals[I_STRING_LENGTH] as usize).saturating_sub(out.len());
        let cap = self.shell.lim.vals[I_WORK_UNITS];
        let mut work = |u: u64| {
            let next = self.work.get().checked_add(u).filter(|&n| n <= cap).ok_or(())?;
            self.work.set(next);
            Ok(())
        };
        match format_strftime(fmt, epoch, tz, 10_000, room, &self.scratch, &mut work) {
            Ok(text) => Ok(out.try_extend_from_slice(&text)?),
            Err(FormatLimitKind::Mem(e)) => Err(e.into()),
            Err(FormatLimitKind::StrftimeOutputSize { .. }) => Err(Fail::StringLength),
            Err(_) => Err(Fail::Work),
        }
    }

    /// Expands `\u`, `\h`, `\w`, `\$`, octal and clock escapes of a prompt string.
    pub(super) fn prompt(&self, s: &[u8]) -> Result<KBytes, Fail> {
        self.charge_work(1 + (s.len() / BYTE_CHUNK) as u64)?;
        let mut out = KBytes::new_in(&self.live);
        let mut i = 0;
        // Once a `\D{` finds no `}`, no later one can: the scan for `}` stays single-pass.
        let mut no_close = false;
        while i < s.len() {
            if s[i] != b'\\' {
                out.try_push(s[i])?;
                i += 1;
                continue;
            }
            let Some(&c) = s.get(i + 1) else {
                out.try_push(b'\\')?;
                break;
            };
            i += 2;
            self.charge_work(1)?;
            let text: &[u8] = match c {
                b'a' => b"\x07",
                b'e' => b"\x1b",
                b'n' => b"\n",
                b'r' => b"\r",
                b'\\' => b"\\",
                b'$' => b"$",
                b'[' | b']' => b"",
                b's' => b"bash",
                b'v' => b"5.0",
                b'V' => b"5.0.0",
                b'j' => b"0",
                b'l' => b"tty",
                b'u' => self.env_or(&[b"USER", b"LOGNAME"], b"user"),
                b'!' | b'#' => self.env_or(&[b"__COMMAND_NUMBER"], b"1"),
                b'H' => self.env_or(&[b"HOSTNAME"], b"localhost"),
                b'h' => {
                    let host = self.env_or(&[b"HOSTNAME"], b"localhost");
                    &host[..host.iter().position(|&b| b == b'.').unwrap_or(host.len())]
                }
                b'w' | b'W' => {
                    let pwd = self.env_or(&[b"PWD"], b"/");
                    let home = self.env_or(&[b"HOME"], b"/");
                    if c == b'W' {
                        pwd.rsplit(|&b| b == b'/').next().filter(|t| !t.is_empty()).unwrap_or(pwd)
                    } else if let Some(rest) = pwd.strip_prefix(home) {
                        out.try_push(b'~')?;
                        rest
                    } else {
                        pwd
                    }
                }
                b'0'..=b'7' => {
                    let mut val = u32::from(c - b'0');
                    let mut n = 1;
                    while n < 3 && matches!(s.get(i), Some(b'0'..=b'7')) {
                        val = val * 8 + u32::from(s[i] - b'0');
                        i += 1;
                        n += 1;
                    }
                    let mut b = [0u8; 4];
                    out.try_extend_from_slice(char::from((val & 0xff) as u8).encode_utf8(&mut b).as_bytes())?;
                    b""
                }
                b'd' | b't' | b'T' | b'@' | b'A' => {
                    let fmt: &[u8] = match c {
                        b'd' => b"%a %b %e",
                        b't' => b"%H:%M:%S",
                        b'T' => b"%I:%M:%S",
                        b'@' => b"%I:%M %p",
                        _ => b"%H:%M",
                    };
                    self.clock(fmt, &mut out)?;
                    b""
                }
                b'D' => match s.get(i).filter(|&&b| b == b'{' && !no_close).and_then(|_| s[i..].iter().position(|&b| b == b'}')) {
                    Some(j) => {
                        let fmt = &s[i + 1..i + j];
                        self.clock(if fmt.is_empty() { b"%H:%M:%S" } else { fmt }, &mut out)?;
                        i += j + 1;
                        b""
                    }
                    None => {
                        no_close |= s.get(i) == Some(&b'{');
                        b"\\D"
                    }
                },
                _ => {
                    out.try_extend_from_slice(&[b'\\', c])?;
                    b""
                }
            };
            out.try_extend_from_slice(text)?;
            if out.len() as u64 > self.shell.lim.vals[I_STRING_LENGTH] {
                return Err(Fail::StringLength);
            }
        }
        Ok(out)
    }
}
