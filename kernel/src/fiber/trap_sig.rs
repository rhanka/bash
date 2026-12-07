//! Signal name table and parser for `trap` (L5-7, §5.8.5 item 1).
pub(crate) const SIG_EXIT: u8 = 0;
pub(crate) const SIG_ERR: u8 = 32;
pub(crate) const SIG_SLOTS: usize = 33;

/// Signals 0 (`EXIT`), 1..=31 (`HUP`..`SYS`), and 32 (`ERR`), NUL-terminated (zero fat pointers).
const SIG_NAMES: &[u8] =
    b"EXIT\0HUP\0INT\0QUIT\0ILL\0TRAP\0ABRT\0BUS\0FPE\0KILL\0USR1\0\
      SEGV\0USR2\0PIPE\0ALRM\0TERM\0STKFLT\0CHLD\0CONT\0STOP\0TSTP\0\
      TTIN\0TTOU\0URG\0XCPU\0XFSZ\0VTALRM\0PROF\0WINCH\0IO\0PWR\0SYS\0ERR\0";

/// Name (`EXIT`, `HUP`..`SYS`, `ERR`) for signal `0..=32` (`b""` if out of range).
#[inline(never)]
pub(crate) fn sig_name(sig: u8) -> &'static [u8] {
    let (mut cur, mut start, mut i) = (0u8, 0usize, 0usize);
    while let Some(&b) = SIG_NAMES.get(i) {
        if b == 0 {
            if cur == sig { return SIG_NAMES.get(start..i).unwrap_or(b""); }
            cur = cur.wrapping_add(1);
            start = i.wrapping_add(1);
        }
        i = i.wrapping_add(1);
    }
    b""
}

/// Parses a signal number `0..=31` or name (optional case-insensitive `SIG` prefix for `1..=31`).
#[inline(never)]
pub(crate) fn parse_sig(spec: &[u8]) -> Option<u8> {
    if spec.is_empty() { return None; }
    let (mut n, mut dig) = (0u8, true);
    for &b in spec {
        let d = b.wrapping_sub(b'0');
        if d < 10 { n = if n > 3 { 32 } else { n.wrapping_mul(10).wrapping_add(d) }; }
        else { dig = false; break; }
    }
    if dig { return (n <= 31).then_some(n); }
    let (mut s, hi, rest) = if spec.len() > 3 && spec.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(b"SIG")) {
        (1u8, 31u8, spec.get(3..).unwrap_or(b""))
    } else {
        (0u8, 32u8, spec)
    };
    while s <= hi {
        if rest.eq_ignore_ascii_case(sig_name(s)) { return Some(s); }
        s = s.wrapping_add(1);
    }
    None
}
