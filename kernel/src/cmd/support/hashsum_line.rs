//! The grammar of a checksum line for `md5sum`, `sha1sum` and `sha256sum` (spec L9c-hash §4.1).
//!
//! Observed from the reference: `^([0-9a-fA-F]+)\s+\*?(.+)$`, where the whitespace run is greedy and
//! backtracks while the name would be empty. So a lone trailing space is no line at all, two or more
//! name one space, and every name byte after the separator is kept verbatim.

/// One byte of the separator run: JS `\s` in the grammar above.
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Splits a check line, returning the hex run length and the name start.
pub(crate) fn parse_line(s: &[u8]) -> Option<(usize, usize)> {
    let mut hex_end = 0usize;
    while matches!(s.get(hex_end), Some(&b) if b.is_ascii_hexdigit()) {
        hex_end = hex_end.saturating_add(1);
    }
    if hex_end == 0 {
        return None;
    }
    let mut end = hex_end;
    while matches!(s.get(end), Some(&b) if is_ws(b)) {
        end = end.saturating_add(1);
    }
    if end == hex_end {
        return None;
    }
    let mut at = end;
    while at > hex_end {
        if s.get(at) == Some(&b'*') && at.saturating_add(1) < s.len() {
            return Some((hex_end, at.saturating_add(1)));
        }
        if at < s.len() {
            return Some((hex_end, at));
        }
        at = at.saturating_sub(1);
    }
    None
}

/// Compares the computed lowercase hex with the expected run of the line, ignoring its case.
pub(crate) fn hex_eq(hex: &[u8; 64], n: usize, want: &[u8]) -> bool {
    let Some(got) = hex.get(..n) else { return false };
    got.len() == want.len() && got.iter().zip(want.iter()).all(|(&g, &w)| g == w.to_ascii_lowercase())
}
