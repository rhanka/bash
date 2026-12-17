//! Check lists are split on LF before matching ^([0-9a-fA-F]+)\s+\*?(.+)$ (L9c-hash §4.1).
use crate::num::{is_js_ws_cp, next_utf8_recovery};

/// Byte offsets of the end of the hex run and start of the name.
pub(crate) fn parse_line(s: &[u8]) -> Option<(usize, usize)> {
    let hex = s.iter().position(|b| !b.is_ascii_hexdigit())?;
    if hex == 0 { return None; }
    let mut at = hex;
    while at < s.len() {
        let (cp, width) = next_utf8_recovery(s.get(at..)?);
        if !is_js_ws_cp(cp) { break; }
        let next = at.saturating_add(width);
        // Greedy whitespace must leave one whole character for the name.
        if next == s.len() { break; }
        at = next;
    }
    if at == hex { return None; }
    if s.get(at) == Some(&b'*') && at.saturating_add(1) < s.len() {
        at = at.saturating_add(1);
    }
    // JS dot excludes CR, LS and PS even at the very end of a name.
    let name = s.get(at..)?;
    if name.contains(&b'\r') || name.windows(3).any(|w| matches!(w, [0xe2, 0x80, 0xa8 | 0xa9])) {
        return None;
    }
    Some((hex, at))
}
