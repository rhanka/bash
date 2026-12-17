//! L16b S6. Prepare a request without starting a fetch. Keep Options for response rendering.
use super::curl_args::{Action, Options, Output, Value};
use crate::base64::{self, Base64Error, Base64Limits};
use crate::cmd::{support::{self, fs_err}, CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{BatchList, Code};
use crate::limits::{I_ARRAY_ELEMENTS, I_INPUT_BYTES, I_STRING_LENGTH};
use crate::mem::{KBytes, KChunks, KString, KVec};
use crate::util::bytes_in;

// Path resolution and wire metadata need contiguous values. Account before copying.
fn account(ctx: &mut CmdCtx<'_>, n: usize) -> Result<(), Fail> {
    if n as u64 > ctx.limits().vals[I_STRING_LENGTH].min(ctx.limits().headroom() / 2) {
        return Err(Fail::StringLength);
    }
    let units = (n as u64).div_ceil(BYTE_CHUNK as u64);
    ctx.charge_work(units)?;
    ctx.fiber.burn_ticks(units);
    Ok(())
}

fn append(out: &mut KBytes, bytes: &[u8], cap: u64) -> Result<(), Fail> {
    if bytes.len() as u64 > cap.saturating_sub(out.len() as u64) { return Err(Fail::StringLength); }
    Ok(out.try_extend_from_slice(bytes)?)
}

pub struct Request {
    pub method: KString,
    pub url: KBytes,
    pub headers: KVec<(KString, KBytes)>,
    pub data: KChunks,
    explicit_type: bool,
}

impl Request {
    fn new(ctx: &mut CmdCtx<'_>, opts: &Options) -> Result<Self, Fail> {
        account(ctx, opts.method().len())?;
        let method = core::str::from_utf8(opts.method()).map_err(|_| Fail::Arguments)?;
        let b = ctx.live_budget();
        Ok(Self {
            method: KString::try_from_str_in(method, b)?, url: KBytes::new_in(b),
            headers: KVec::new_in(b), data: KChunks::new_in(b), explicit_type: false,
        })
    }

    fn header(&mut self, ctx: &CmdCtx<'_>, name: &[u8], value: KBytes) -> Result<(), Fail> {
        if self.headers.len() as u64 >= ctx.limits().vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
        if value.len() as u64 > ctx.limits().vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
        let name = core::str::from_utf8(name).map_err(|_| Fail::Arguments)?;
        self.explicit_type |= name.eq_ignore_ascii_case("content-type");
        self.headers.try_push((KString::try_from_str_in(name, ctx.live_budget())?, value))?;
        Ok(())
    }

    fn metadata(&mut self, ctx: &mut CmdCtx<'_>, action: Action, raw: &[u8]) -> Result<(), Fail> {
        account(ctx, raw.len())?;
        let b = ctx.live_budget();
        let (name, value): (&[u8], _) = match action {
            Action::UserAgent(_) => (b"User-Agent", raw),
            Action::Referer(_) => (b"Referer", raw),
            Action::Header(_) => {
                let Some(i) = raw.iter().position(|&c| c == b':') else { return Ok(()) };
                let (key, val) = raw.split_at_checked(i).ok_or(Fail::Arguments)?;
                (key.trim_ascii(), val.get(1..).ok_or(Fail::Arguments)?.trim_ascii())
            }
            Action::User(_) => {
                let max = ctx.limits().vals[I_STRING_LENGTH].saturating_sub(6) as usize;
                let limits = Base64Limits { max_string_length: max, max_output_size: max, max_array_elements: 0 };
                let encoded = base64::encode(raw, 0, limits, b, &mut |_| Ok(()))
                    .map_err(|e| match e { Base64Error::Mem(m) => Fail::Mem(m), _ => Fail::StringLength })?;
                let mut auth = bytes_in(b"Basic ", b)?;
                auth.try_extend_from_slice(&encoded)?;
                return self.header(ctx, b"Authorization", auth);
            }
            _ => return Err(Fail::Arguments),
        };
        self.header(ctx, name, bytes_in(value, b)?)
    }

    fn emit(&mut self, ctx: &CmdCtx<'_>, query: bool, bytes: &[u8]) -> Result<(), Fail> {
        if query { return append(&mut self.url, bytes, ctx.limits().vals[I_STRING_LENGTH]); }
        if bytes.len() as u64 > ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.data.len()) {
            return Err(Fail::Input);
        }
        Ok(self.data.try_append(bytes)?)
    }
}

fn hex(n: u8) -> u8 {
    if n < 10 { b'0' + n } else { b'A' + (n - 10) }
}

// The destination is sized for the worst case of one percent escape per byte.
fn encode(raw: &[u8], query: bool, buf: &mut [u8]) -> Result<usize, Fail> {
    let mut n = 0;
    for &c in raw {
        let escape = [b'%', hex(c >> 4), hex(c & 15)];
        let bytes: &[u8] = match c {
            b' ' if query => b"+",
            b'-' | b'_' | b'.' | b'*' if query => core::slice::from_ref(&c),
            b'-' | b'_' | b'.' | b'~' if !query => core::slice::from_ref(&c),
            _ if c.is_ascii_alphanumeric() => core::slice::from_ref(&c),
            _ => &escape,
        };
        for &byte in bytes {
            *buf.get_mut(n).ok_or(Fail::Work)? = byte;
            n += 1;
        }
    }
    Ok(n)
}
