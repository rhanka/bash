//! File policy for one gzip operand (L16a-1 S19). S5 owns input, codecs and stdout.
use super::gz_options::{Options, Problem, Report};
use crate::cmd::{support, CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply, HOST_REQ_FIXED, VFS_CHUNK};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{Code, Kind};
use crate::mem::{Budget, KBytes};

enum Phase {
    Name,
    Unknown,
    Check,
    Write,
    Remove,
    Error(Code),
    Done(i32),
}

pub struct FileOutput {
    phase: Phase,
    name: KBytes,
    pos: usize,
    pending: Option<VfsAccess>,
    report: Report,
}

impl FileOutput {
    pub fn new(budget: &Budget) -> Self {
        Self {
            phase: Phase::Name, name: KBytes::new_in(budget), pos: 0,
            pending: None, report: Report::default(),
        }
    }

    /// Report::list takes the operand spelling without the compression suffix.
    pub fn list_name<'a>(operand: &'a [u8], suffix: &[u8]) -> &'a [u8] {
        operand.strip_suffix(suffix).unwrap_or(operand)
    }

    fn unknown(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, src: &[u8])
        -> Result<Option<CmdPoll>, Fail>
    {
        self.phase = Phase::Unknown;
        let done = self.report.failure(ctx, opts, src, Problem::Suffix)?;
        Ok(Some(if done { CmdPoll::Done(1) } else { CmdPoll::Yield }))
    }

    /// Call after opening a file, before coding. None means proceed, Done(1)
    /// skips this operand. Stdin never needs a suffix or a destination.
    pub fn prepare(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, args: &[KBytes], src: &[u8])
        -> Result<Option<CmdPoll>, Fail>
    {
        if matches!(self.phase, Phase::Unknown) {
            return self.unknown(ctx, opts, src);
        }
        if !matches!(self.phase, Phase::Name) { return Ok(None); }
        if src == b"-" || !opts.writes_data() {
            self.phase = Phase::Done(0);
            return Ok(None);
        }
        let suffix = opts.suffix(args);
        // Leave room for a full write chunk in a mounted VFS request. This
        // bounds normalization as well as the two special diagnostics below.
        let cwd = if src.starts_with(b"/") { 0 } else { ctx.cwd().len().saturating_add(1) };
        let len = cwd.saturating_add(src.len()).saturating_add(suffix.len());
        if len > VFS_CHUNK - HOST_REQ_FIXED - BYTE_CHUNK { return Err(Fail::StringLength); }
        // Meter the bounded path work before resolving or allocating a name.
        while self.pos < len {
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            self.pos += BYTE_CHUNK;
        }
        self.pos = 0;
        let matches = src.ends_with(suffix);
        if opts.rejects_suffix(matches) { return self.unknown(ctx, opts, src); }
        if !opts.decompress && matches {
            if !opts.quiet {
                support::write_stderr_parts(ctx, &[
                    opts.dialect.name().as_bytes(), b": ", src, b" already has ",
                    suffix, b" suffix -- unchanged\n",
                ])?;
            }
            return Ok(Some(CmdPoll::Done(1)));
        }
        if opts.to_stdout(false) {
            self.phase = Phase::Done(0);
        } else if suffix.is_empty() || suffix.contains(&b'/') || suffix.contains(&0) || src.contains(&0) {
            // A suffix must not redirect the write or alias the input.
            self.phase = Phase::Error(Code::Invalid);
        } else {
            if opts.decompress {
                self.name.try_extend_from_slice(Self::list_name(src, suffix))?;
            } else {
                self.name.try_extend_from_slice(src)?;
                self.name.try_extend_from_slice(suffix)?;
            }
            self.phase = Phase::Check;
        }
        Ok(None)
    }
}
