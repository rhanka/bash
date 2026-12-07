//! Shared count parser for `head` and `tail` (spec L9b-1 §4.2, §5.3.2).

/// Count argument of `head` and `tail` (section 5.3.2), added by slice S2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Count {
    pub value: u64,
    pub from_start: bool,
}

fn is_count_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn multiplier(suffix: &[u8]) -> u64 {
    match suffix {
        b"b" => 512,
        b"kB" | b"KB" => 1_000,
        b"k" | b"K" | b"KiB" => 1_024,
        b"MB" => 1_000_000,
        b"m" | b"M" | b"MiB" => 1u64 << 20,
        b"GB" => 1_000_000_000,
        b"G" | b"GiB" => 1u64 << 30,
        b"TB" => 1_000_000_000_000,
        b"T" | b"TiB" => 1u64 << 40,
        b"PB" => 1_000_000_000_000_000,
        b"P" | b"PiB" => 1u64 << 50,
        b"EB" => 1_000_000_000_000_000_000,
        b"E" | b"EiB" => 1u64 << 60,
        _ => 1,
    }
}

/// Parses a `head`/`tail` line or byte count; returns `None` when invalid.
pub(crate) fn parse_count(raw: &[u8], allow_plus: bool) -> Option<Count> {
    let (from_start, mut s) = if allow_plus && raw.first() == Some(&b'+') {
        (true, raw.get(1..).unwrap_or(b""))
    } else {
        (false, raw)
    };
    while let Some(&b) = s.first() {
        if !is_count_ws(b) { break; }
        s = s.get(1..).unwrap_or(b"");
    }
    let neg = match s.first() {
        Some(&b'-') => { s = s.get(1..).unwrap_or(b""); true }
        Some(&b'+') => { s = s.get(1..).unwrap_or(b""); false }
        _ => false,
    };
    let mut digits = 0usize;
    let mut value = 0u64;
    let mut nonzero = false;
    while let Some(&b) = s.first() {
        if !b.is_ascii_digit() { break; }
        let d = u64::from(b - b'0');
        if d != 0 { nonzero = true; }
        value = value.saturating_mul(10).saturating_add(d);
        digits = digits.saturating_add(1);
        s = s.get(1..).unwrap_or(b"");
    }
    if digits == 0 || (neg && nonzero) {
        return None;
    }
    Some(Count { value: value.saturating_mul(multiplier(s)), from_start })
}
