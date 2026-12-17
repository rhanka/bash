//! L16b S8. Own the borrowed fetch result before yielding to the VFS or VM.
use super::curl_args::{Options, Output, Value};
use crate::cmd::{support::{fmt_u64, fs_err}, CmdCtx, CmdFrame, CmdPoll, VfsAccess, VfsPoll};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{BatchList, Code};
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::mem::{KBytes, KChunks, KVec};
use crate::util::bytes_in;

/// N9 passes the final response head or the wire error code and public detail.
/// Request headers, including policy overrides, never enter this frame.
pub enum Reply<'a> {
    Http {
        status: u16,
        text: &'a str,
        url: &'a str,
        headers: &'a dyn BatchList<'a, (&'a str, &'a [u8])>,
    },
    Failed(&'static str, &'a [u8]),
}

struct Head {
    bytes: KBytes,
    // Start, name end and line end. Entry zero is the status line.
    lines: KVec<(usize, usize, usize)>,
    url: KBytes,
    status: u16,
    exit: i32,
}

// A lifted list lives for one resume only. Enforce the ABI's half-headroom
// bound including list strides, and debit the copy before retaining each field.
fn account(ctx: &mut CmdCtx<'_>, left: &mut u64, n: usize) -> Result<(), Fail> {
    if n as u64 > ctx.limits().vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
    *left = left.checked_sub(n as u64).ok_or(Fail::StringLength)?;
    let work = 1 + n as u64 / BYTE_CHUNK as u64;
    ctx.charge_work(work)?;
    ctx.fiber.burn_ticks(work);
    Ok(())
}

impl Head {
    fn capture(ctx: &mut CmdCtx<'_>, opts: &Options, reply: Reply<'_>) -> Result<Self, Fail> {
        let mut left = ctx.limits().headroom() / 2;
        let b = ctx.live_budget().clone();
        let mut h = Self {
            bytes: KBytes::new_in(&b), lines: KVec::new_in(&b), url: KBytes::new_in(&b),
            status: 0, exit: 0,
        };
        let mut digits = [0; 20];
        let detail = match reply {
            Reply::Http { status, .. } if opts.fail && status >= 400 => {
                h.exit = 22;
                h.status = status;
                b"The requested URL returned error: ".as_slice()
            }
            Reply::Failed(code, detail) => {
                h.exit = match code {
                    "access-denied" => 7,
                    "method-not-allowed" => 3,
                    "redirect-denied" | "too-many-redirects" => 47,
                    "timeout" => 28,
                    _ => 1,
                };
                if detail.is_empty() && code == "network" { b"fetch failed" } else { detail }
            }
            Reply::Http { status, text, url, headers } => {
                h.status = status;
                account(ctx, &mut left, url.len())?;
                h.url = bytes_in(url.as_bytes(), &b)?;
                if !opts.head && !opts.include && !opts.verbose && opts.outputs.is_empty() {
                    return Ok(h);
                }
                account(ctx, &mut left, text.len())?;
                for part in [b"HTTP/1.1 ".as_slice(), fmt_u64(status.into(), &mut digits),
                    b" ", text.as_bytes(), b"\r\n"] {
                    h.bytes.try_extend_from_slice(part)?;
                }
                h.lines.try_push((0, 0, h.bytes.len()))?;
                let count = headers.len();
                if count as u64 > ctx.limits().vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
                left = left.checked_sub((count as u64).saturating_mul(16)).ok_or(Fail::StringLength)?;
                for i in 0..count {
                    let (name, value) = headers.at(i).ok_or(Fail::Arguments)?;
                    account(ctx, &mut left, name.len())?;
                    account(ctx, &mut left, value.len())?;
                    let start = h.bytes.len();
                    h.bytes.try_extend_from_slice(name.as_bytes())?;
                    h.bytes.get_mut(start..).ok_or(Fail::Work)?.make_ascii_lowercase();
                    let end = h.bytes.len();
                    for part in [b": ".as_slice(), value, b"\r\n"] {
                        h.bytes.try_extend_from_slice(part)?;
                    }
                    h.lines.try_push((start, end, h.bytes.len()))?;
                }
                return Ok(h);
            }
        };
        if opts.diagnostics() {
            account(ctx, &mut left, detail.len())?;
            for part in [b"curl: (".as_slice(), fmt_u64(h.exit as u64, &mut digits), b") ", detail] {
                h.bytes.try_extend_from_slice(part)?;
            }
            if h.exit == 22 {
                h.bytes.try_extend_from_slice(fmt_u64(h.status.into(), &mut digits))?;
            }
            h.bytes.try_push(b'\n')?;
        }
        Ok(h)
    }
}
