//! One extraction per archive. A20 checks the wire ranges, including padding
//! and unselected entries. Here we bound the cumulative selected payload too.
use super::tar_args::Options;
use super::tar_header::Header;
use super::tar_target::{Error, Progress, Target};
use crate::cmd::{support::write_stderr_parts, CmdCtx};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits;
use crate::mem::MemError;

pub(crate) struct Extract {
    entries: u64,
    bytes: u64,
    target: Option<Target>,
    written: usize,
}

fn check(ctx: &CmdCtx<'_>, name: &str, size: Option<u64>) -> Result<u64, Error> {
    let i = limits::index_of(name).ok_or(Code::Invalid)?;
    let cap = ctx.limits().vals.get(i).ok_or(Code::Invalid)?;
    size.filter(|n| n <= cap).ok_or_else(|| MemError::Limit(limits::id_of_index(i)).into())
}

impl Extract {
    /// Call before decoding, with zero compressed bytes for a plain archive.
    /// The decoder must also cap its output at maxArchiveBytes.
    pub(crate) fn new(ctx: &CmdCtx<'_>, compressed: u64) -> Result<Self, Error> {
        check(ctx, "maxArchiveCompressedBytes", Some(compressed))?;
        Ok(Self { entries: 0, bytes: 0, target: None, written: 0 })
    }

    /// Pass the same options, effective header and unpadded data until true.
    /// False yields to the VM. Refusals and typed limits are terminal.
    pub(crate) fn poll(
        &mut self, ctx: &mut CmdCtx<'_>, opts: &Options, h: &Header, data: &[u8],
    ) -> Result<bool, Error> {
        if self.target.is_none() {
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1).map_err(Error::Limit)?;
            self.entries = check(ctx, "maxArchiveEntries", self.entries.checked_add(1))?;
            check(ctx, "maxArchiveEntryBytes", Some(h.size))?;
            self.bytes = check(ctx, "maxArchiveBytes", self.bytes.checked_add(h.size))?;
            if h.size != data.len() as u64 || (h.kind == b'5' && h.size != 0) {
                return Err(Code::Invalid.into());
            }

            // Validate even for -O and before stripping. A17 alone resolves
            // paths and checks the volume immediately before each mutation.
            let root = opts.directory.as_deref().unwrap_or(b".");
            let strip = usize::try_from(opts.strip).unwrap_or(usize::MAX);
            let Some(target) = Target::new(ctx, root, &h.name, strip, h.kind, opts.keep)? else {
                return Ok(true);
            };
            let log = if opts.verbose { target.relative().len() as u64 + 1 } else { 0 };
            let body = if opts.stdout { h.size } else { 0 };
            if !ctx.fiber.out_len_ok(body.saturating_add(log)) {
                return Err(Error::Limit(Fail::Output));
            }
            self.target = Some(target);
        }

        let target = self.target.as_mut().ok_or(Code::Invalid)?;
        let report = if opts.stdout {
            while self.written < data.len() {
                if ctx.should_yield() { return Ok(false); }
                ctx.charge_work(1).map_err(Error::Limit)?;
                let end = self.written.saturating_add(BYTE_CHUNK).min(data.len());
                ctx.stdout(data.get(self.written..end).ok_or(Code::Invalid)?).map_err(Error::Limit)?;
                self.written = end;
            }
            true
        } else {
            let mode = opts.preserve.then_some(h.mode);
            let time = if opts.touch {
                None
            } else {
                Some(h.mtime.checked_mul(1000).and_then(|t| i64::try_from(t).ok())
                    .ok_or(Code::Invalid)?)
            };
            match target.poll(ctx, data, mode, time)? {
                Progress::Yield => return Ok(false),
                Progress::Kept => false,
                Progress::Written => true,
            }
        };
        if report && opts.verbose {
            write_stderr_parts(ctx, &[target.relative(), b"\n"]).map_err(Error::Limit)?;
        }
        self.target = None;
        self.written = 0;
        Ok(true)
    }
}
