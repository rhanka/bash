//! Option scan for `head` and `tail` (spec L9b-1 §5.3.1).
use super::super::{CmdCtx, CmdPoll};
use super::{parse_count, unknown_option, usage_error, Count};
use crate::fiber::Fail;
use crate::mem::{KBytes, KVec};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SliceMode { Lines, Bytes }

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HeaderMode { Auto, Never, Always }

pub(super) struct SliceOpts {
    pub mode: SliceMode,
    pub count: Count,
    pub headers: HeaderMode,
    pub operands: KVec<KBytes>,
}

pub(super) fn parse_slice_opts(
    ctx: &mut CmdCtx<'_>, cmd: &str, mut args: KVec<KBytes>, allow_plus: bool,
) -> Result<Result<SliceOpts, CmdPoll>, Fail> {
    let budget = ctx.live_budget().clone();
    let (mut mode, mut headers) = (SliceMode::Lines, HeaderMode::Auto);
    let (mut lines, mut bytes): (Option<Option<Count>>, Option<Option<Count>>) = (None, None);
    let mut operands = KVec::new_in(&budget);
    let mut i = 0usize;
    while let Some(w) = args.get(i).map(KBytes::as_slice) {
        if w == b"-n" {
            mode = SliceMode::Lines;
            i = i.saturating_add(1);
            lines = Some(args.get(i).and_then(|v| parse_count(v.as_slice(), allow_plus)));
        } else if let Some(rest) = w.strip_prefix(b"-n") {
            mode = SliceMode::Lines;
            lines = Some(parse_count(rest, allow_plus));
        } else if w == b"-c" {
            mode = SliceMode::Bytes;
            i = i.saturating_add(1);
            bytes = Some(args.get(i).and_then(|v| parse_count(v.as_slice(), allow_plus)));
        } else if let Some(rest) = w.strip_prefix(b"-c") {
            mode = SliceMode::Bytes;
            bytes = Some(parse_count(rest, allow_plus));
        } else if let Some(rest) = w.strip_prefix(b"--lines=") {
            mode = SliceMode::Lines;
            lines = Some(parse_count(rest, allow_plus));
        } else if let Some(rest) = w.strip_prefix(b"--bytes=") {
            mode = SliceMode::Bytes;
            bytes = Some(parse_count(rest, allow_plus));
        } else if matches!(w, b"-q" | b"--quiet" | b"--silent") {
            headers = HeaderMode::Never;
        } else if matches!(w, b"-v" | b"--verbose") {
            headers = HeaderMode::Always;
        } else if w.len() > 1 && w.first() == Some(&b'-') && w.get(1..).is_some_and(|r| r.iter().all(u8::is_ascii_digit)) {
            mode = SliceMode::Lines;
            lines = Some(parse_count(w.get(1..).unwrap_or(b""), false));
        } else if w.starts_with(b"--") || (w.starts_with(b"-") && w.len() > 1) {
            return Ok(Err(unknown_option(ctx, cmd, w)?));
        } else if let Some(slot) = args.get_mut(i) {
            operands.try_push(core::mem::replace(slot, KBytes::new_in(&budget)))?;
        }
        i = i.saturating_add(1);
    }
    if matches!(bytes, Some(None)) {
        return Ok(Err(usage_error(ctx, cmd, b"invalid number of bytes", 1)?));
    }
    if matches!(lines, Some(None)) {
        return Ok(Err(usage_error(ctx, cmd, b"invalid number of lines", 1)?));
    }
    let count = match mode {
        SliceMode::Bytes => bytes.flatten().unwrap_or(Count { value: 0, from_start: false }),
        SliceMode::Lines => lines.flatten().unwrap_or(Count { value: 10, from_start: false }),
    };
    Ok(Ok(SliceOpts { mode, count, headers, operands }))
}
