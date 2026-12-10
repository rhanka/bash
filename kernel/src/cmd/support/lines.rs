//! One line index for the whole-input filters of spec L9b section 4.2 (slice S3):
//! `uniq`, `tac`, `rev`, `nl` and `paste` agree byte for byte on what a line is.
use super::utf8::Utf8Scan;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{KChunks, KVec, MemResult};

/// A line is the half-open byte range `[start, end)` of the input without its `\n`; `had_nl` keeps
/// whether that `\n` was present. An empty input has no line; a final `\n` does not add a line.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LineIx { pub start: u64, pub end: u64, pub had_nl: bool }

/// Indexes every line of `data`, charging one work unit per 256 bytes scanned through `work`.
pub(crate) fn index_lines(data: &KChunks, work: &mut dyn FnMut(u64) -> Result<(), Fail>) -> Result<KVec<LineIx>, Fail> {
    let mut out = KVec::new_in(data.budget());
    let (mut start, mut base) = (0u64, 0u64);
    for chunk in data.chunks() {
        work((chunk.len() as u64).div_ceil(256))?;
        let mut i = 0usize;
        while let Some(rel) = chunk.get(i..).map_or(None, |s| s.iter().position(|&b| b == b'\n')) {
            let nl = base.saturating_add((i.saturating_add(rel)) as u64);
            out.try_push(LineIx { start, end: nl, had_nl: true })?;
            start = nl.saturating_add(1);
            i = i.saturating_add(rel).saturating_add(1);
        }
        base = base.saturating_add(chunk.len() as u64);
    }
    if start < data.len() { out.try_push(LineIx { start, end: data.len(), had_nl: false })?; }
    Ok(out)
}

/// Copies the `[start, end)` range of `data` into `buf` (grown on `data`'s budget), clearing it first.
pub(crate) fn line_bytes(data: &KChunks, ix: &LineIx, buf: &mut KVec<u8>) -> MemResult<()> {
    buf.clear();
    let mut pos = ix.start;
    let mut tmp = [0u8; BYTE_CHUNK];
    while pos < ix.end {
        let want = ix.end.saturating_sub(pos).min(BYTE_CHUNK as u64) as usize;
        let n = data.read_at(pos, tmp.get_mut(..want).unwrap_or(&mut []));
        if n == 0 { break; }
        buf.try_extend_from_slice(tmp.get(..n).unwrap_or(b""))?;
        pos = pos.saturating_add(n as u64);
    }
    Ok(())
}

/// Spec L9b-1 section 5.6: `true` when the whole input is valid UTF-8 (one leading U+FEFF is
/// reported separately by callers that care, as `cut` does through `Utf8Scan::finish`).
pub(crate) fn is_text(data: &KChunks, work: &mut dyn FnMut(u64) -> Result<(), Fail>) -> Result<bool, Fail> {
    let mut scan = Utf8Scan::new();
    for chunk in data.chunks() {
        work((chunk.len() as u64).div_ceil(256))?;
        scan.step(chunk);
    }
    Ok(scan.finish(data.len()).0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::Budget;

    fn budget() -> Result<Budget, &'static str> {
        Budget::root(crate::mem::LimitId(30), u64::MAX).map_err(|_| "budget")
    }

    fn sample(bytes: &[u8]) -> Result<KChunks, &'static str> {
        let b = budget()?;
        let mut c = KChunks::new_in(&b);
        c.try_append(bytes).map_err(|_| "append")?;
        Ok(c)
    }

    #[test]
    fn index_shapes() -> Result<(), &'static str> {
        let mut work = |_: u64| Ok(());
        let mut want = |d: &[u8], w: &[LineIx]| -> Result<(), &'static str> {
            let got = index_lines(&sample(d)?, &mut work).map_err(|_| "index failed")?;
            if got.as_slice() == w { Ok(()) } else { Err("index mismatch") }
        };
        want(b"", &[])?;
        want(b"\n", &[LineIx { start: 0, end: 0, had_nl: true }])?;
        want(b"a\nb", &[LineIx { start: 0, end: 1, had_nl: true }, LineIx { start: 2, end: 3, had_nl: false }])?;
        want(b"a\n", &[LineIx { start: 0, end: 1, had_nl: true }])?;
        want(b"\n\n", &[LineIx { start: 0, end: 0, had_nl: true }, LineIx { start: 1, end: 1, had_nl: true }])?;
        Ok(())
    }

    #[test]
    fn bytes_and_text() -> Result<(), &'static str> {
        let mut work = |_: u64| Ok(());
        let b = budget()?;
        let mut buf = KVec::new_in(&b);
        let data = sample("héllo\nxy".as_bytes())?;
        let ix = index_lines(&data, &mut work).map_err(|_| "index failed")?;
        let first = ix.as_slice().first().ok_or("no lines")?;
        line_bytes(&data, first, &mut buf).map_err(|_| "copy failed")?;
        if buf.as_slice() != "héllo".as_bytes() { return Err("line bytes mismatch"); }
        if !is_text(&data, &mut work).map_err(|_| "text failed")? { return Err("want text"); }
        if is_text(&sample(&[0xff, b'a'])?, &mut work).map_err(|_| "text failed")? { return Err("want bytes"); }
        Ok(())
    }
}
