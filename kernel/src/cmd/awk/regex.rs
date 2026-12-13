//! AWK regex compilation wrapper over `crate::regex` (`RegexMode::Perl`),
//! expanding observed Unicode property escapes `\pL`, `\p{L}`, `\p{Nd}`, and `\p{Latin}`.
use super::regex_tbl::{PROP_L, PROP_LATIN, PROP_ND};
use super::{raw_limit, Fail, Res};
use crate::mem::{Budget, KBytes, MemError};
use crate::regex::{CapKind, CompileLimits, CompiledRegex, MatchError, RegexError, RegexFlags, RegexMode};

fn read_varint(tbl: &[u8], pos: &mut usize) -> u32 {
    let (mut val, mut shift) = (0u32, 0u32);
    while let Some(&b) = tbl.get(*pos) {
        *pos += 1;
        val |= u32::from(b & 0x7f) << shift;
        if b & 0x80 == 0 { break; }
        shift += 7;
    }
    val
}

fn push_cp_escaped(cp: u32, out: &mut KBytes) -> Result<(), MemError> {
    if matches!(cp, 0x5b | 0x5c | 0x5d | 0x5e | 0x2d) {
        out.try_push(b'\\')?;
        return out.try_push(cp as u8);
    }
    let mut buf = [0u8; 4];
    out.try_extend_from_slice(char::from_u32(cp).unwrap_or('\u{fffd}').encode_utf8(&mut buf).as_bytes())
}

fn expand_table(tbl: &[u8], out: &mut KBytes) -> Result<(), MemError> {
    let (mut pos, mut prev) = (0usize, 0u32);
    while pos < tbl.len() {
        let lo = prev + read_varint(tbl, &mut pos);
        let hi = lo + read_varint(tbl, &mut pos);
        prev = hi;
        push_cp_escaped(lo, out)?;
        if hi > lo { out.try_push(b'-')?; push_cp_escaped(hi, out)?; }
    }
    Ok(())
}

fn match_prop(rest: &[u8]) -> Option<(&'static [u8], usize)> {
    if rest.first() == Some(&b'L') { return Some((PROP_L, 1)); }
    if rest.first() != Some(&b'{') { return None; }
    let end = rest.iter().position(|&b| b == b'}')?;
    let tbl = match &rest[1..end] { b"L" => PROP_L, b"Nd" => PROP_ND, b"Latin" => PROP_LATIN, _ => return None };
    Some((tbl, end + 1))
}

fn rewrite_props(pat: &[u8], budget: &Budget) -> Result<KBytes, MemError> {
    let (mut out, mut i, mut in_cls, mut cls_first) = (KBytes::new_in(budget), 0usize, false, false);
    while i < pat.len() {
        let b = pat[i];
        if b == b'\\' && i + 1 < pat.len() {
            if pat[i + 1] == b'p' {
                if let Some((tbl, len)) = match_prop(&pat[i + 2..]) {
                    if !in_cls { out.try_push(b'[')?; }
                    expand_table(tbl, &mut out)?;
                    if !in_cls { out.try_push(b']')?; }
                    cls_first = false; i += 2 + len; continue;
                }
            }
            out.try_extend_from_slice(&pat[i..i + 2])?;
            cls_first = false; i += 2; continue;
        }
        if !in_cls && b == b'[' {
            in_cls = true; cls_first = true; out.try_push(b)?; i += 1;
            if matches!(pat.get(i), Some(b'^' | b'!')) { out.try_push(pat[i])?; i += 1; }
            continue;
        }
        if in_cls && b == b'[' && pat.get(i + 1) == Some(&b':') {
            if let Some(end) = pat[i + 2..].windows(2).position(|w| w == b":]") {
                out.try_extend_from_slice(&pat[i..i + 4 + end])?;
                cls_first = false; i += 4 + end; continue;
            }
        }
        if in_cls && b == b']' && !cls_first { in_cls = false; } else { cls_first = false; }
        out.try_push(b)?; i += 1;
    }
    Ok(out)
}

/// Compiles an AWK regex pattern. Syntax errors yield `Ok(None)` (no match).
pub(crate) fn compile_awk(pat: &[u8], budget: &Budget) -> Res<Option<CompiledRegex>> {
    let rewritten;
    let src = if pat.windows(2).any(|w| w == b"\\p") {
        rewritten = rewrite_props(pat, budget).map_err(Fail::Mem)?;
        rewritten.as_slice()
    } else { pat };
    match CompiledRegex::compile(src, RegexMode::Perl, RegexFlags::default(), CompileLimits::default(), budget) {
        Ok(re) => Ok(Some(re)),
        Err(RegexError::Syntax(_)) => Ok(None),
        Err(RegexError::CompileCap(cap)) => {
            let n = match cap {
                CapKind::ProgramTooLarge { limit } => limit as u64,
                CapKind::RepeatTooLarge { limit } | CapKind::NestingTooDeep { limit } | CapKind::TooManyCaptures { limit } => u64::from(limit),
            };
            Err(raw_limit(budget, b"awk: regex program", n, false, "regex-program"))
        }
        Err(RegexError::Mem(e)) => Err(Fail::Mem(e)),
    }
}

pub(crate) fn is_match(
    re: &mut CompiledRegex,
    hay: &[u8],
    budget: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), Fail>,
) -> Res<bool> {
    let mut cb = |u: u64| work(u).map_err(|_| ());
    re.is_match(hay, budget, &mut cb).map_err(|e| match e {
        MatchError::Mem(m) => Fail::Mem(m),
        MatchError::FuelExhausted | MatchError::BacktrackLimitExceeded => Fail::Work,
    })
}
