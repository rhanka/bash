//! Shared field splitting for `column`, `join` and `cut`: whitespace or string separators, keep-empty control.
use crate::fiber::Fail;
use crate::mem::{Budget, KBytes, KVec};

pub(crate) const fn is_ws(b: u8) -> bool { matches!(b, b' ' | b'\t') }

/// True when `line` holds only trim whitespace (space, tab, CR, VT, FF), as the oracle drops such lines.
pub(crate) fn is_blank_line(line: &[u8]) -> bool {
    line.iter().all(|&b| matches!(b, b' ' | b'\t' | b'\r' | 0x0b | 0x0c))
}

/// First index of `needle` (non-empty) in `hay`, or `None` when absent or `needle` is empty.
pub(crate) fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() { return None; }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn push_field(out: &mut KVec<KBytes>, budget: &Budget, line: &[u8], start: usize, end: usize, keep_empty: bool) -> Result<(), Fail> {
    if !keep_empty && start == end { return Ok(()); }
    let mut f = KBytes::new_in(budget);
    f.try_extend_from_slice(line.get(start..end).unwrap_or(b""))?;
    out.try_push(f)?;
    Ok(())
}

/// Splits `line` into fields. A non-empty `sep` splits on that string; otherwise `keep_empty`
/// selects single-whitespace splitting (empty fields kept) over whitespace-run splitting
/// (empty fields dropped). With a string separator, `keep_empty` false drops every empty field.
pub(crate) fn split_fields(line: &[u8], sep: Option<&[u8]>, keep_empty: bool, budget: &Budget) -> Result<KVec<KBytes>, Fail> {
    let mut out = KVec::new_in(budget);
    match sep {
        Some(s) if !s.is_empty() => {
            let (mut start, mut pos) = (0usize, 0usize);
            loop {
                match line.get(pos..).and_then(|rest| find_subslice(rest, s)) {
                    Some(rel) => {
                        let at = pos.saturating_add(rel);
                        push_field(&mut out, budget, line, start, at, keep_empty)?;
                        pos = at.saturating_add(s.len());
                        start = pos;
                    }
                    None => {
                        push_field(&mut out, budget, line, start, line.len(), keep_empty)?;
                        break;
                    }
                }
            }
        }
        _ if keep_empty => {
            let (mut start, mut pos) = (0usize, 0usize);
            while pos < line.len() {
                if is_ws(line[pos]) {
                    push_field(&mut out, budget, line, start, pos, true)?;
                    pos = pos.saturating_add(1);
                    start = pos;
                } else {
                    pos = pos.saturating_add(1);
                }
            }
            push_field(&mut out, budget, line, start, line.len(), true)?;
        }
        _ => {
            let (mut pos, n) = (0usize, line.len());
            while pos < n {
                while pos < n && is_ws(line[pos]) { pos = pos.saturating_add(1); }
                let start = pos;
                while pos < n && !is_ws(line[pos]) { pos = pos.saturating_add(1); }
                push_field(&mut out, budget, line, start, pos, false)?;
            }
        }
    }
    Ok(out)
}
