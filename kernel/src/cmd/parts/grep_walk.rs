//! Filter glob matching and path helpers for `grep` (lot grep-r), aligned black-box with just-bash 3.6.0.
//! No owned wrapper structs live here so recursive grep adds no `drop_in_place` monomorphizations.

use super::super::{cmd_ls::name_cmp, CmdCtx};
use crate::fiber::Fail;
use crate::fs::Kind;
use crate::mem::{Budget, KBytes, KVec, MemResult};
use crate::regex::{decode_scalar, posix_ranges, CompileLimits, CompiledRegex, RegexError, RegexFlags, RegexMode, SyntaxKind};
use crate::util::bytes_in;

pub const BLOCK: usize = 4096;
pub const META_STRIDE: usize = 5;
pub const SIFT_NONE: usize = usize::MAX;

pub fn kind_to_u8(k: Kind) -> u8 { match k { Kind::File => 0, Kind::Dir => 1, Kind::Symlink => 2 } }
pub fn u8_to_kind(t: u8) -> Kind { match t { 0 => Kind::File, 1 => Kind::Dir, _ => Kind::Symlink } }

fn colon_end(s: &[u8]) -> Option<usize> {
    let mut i = 0;
    while let Some(&c) = s.get(i) {
        if matches!(c, b'[' | b']') { return None; }
        let Some(&n) = s.get(i + 1) else { return None; };
        if c == b':' && n == b']' { return Some(i); }
        i += 1;
    }
    None
}

/// Converts glob `raw` into `^...$` regex bytes. When `!for_disp`, escapes leading `!`/`]` inside
/// `[...]` to match RE2 class rules. Returns `Ok(Some(cls_start))` when `[` is unclosed at EOF.
fn write_glob_re(raw: &[u8], out: &mut KBytes, for_disp: bool) -> MemResult<Option<usize>> {
    let (mut in_cls, mut head, mut start, mut i) = (false, false, 0usize, 0usize);
    out.try_push(b'^')?;
    while let Some(&c) = raw.get(i) {
        if !in_cls {
            match c {
                b'*' => out.try_extend_from_slice(b".*")?,
                b'?' => out.try_push(b'.')?,
                b'[' => {
                    out.try_push(b'[')?; in_cls = true; start = i; head = true;
                    if raw.get(i + 1) == Some(&b'^') { out.try_push(b'^')?; i += 1; }
                    else if !for_disp && raw.get(i + 1) == Some(&b'!') { out.try_extend_from_slice(b"\\!")?; i += 1; head = false; }
                }
                _ => {
                    if matches!(c, b'.' | b'+' | b'^' | b'$' | b'{' | b'}' | b'(' | b')' | b'|' | b'\\') { out.try_push(b'\\')?; }
                    out.try_push(c)?;
                }
            }
            i += 1;
        } else if head && c == b']' {
            if !for_disp { out.try_push(b'\\')?; }
            out.try_push(b']')?; head = false; i += 1;
        } else if c == b'\\' {
            head = false; out.try_push(b'\\')?;
            if let Some(&n) = raw.get(i + 1) { out.try_push(n)?; i += 2; } else { i += 1; }
        } else if c == b'[' && raw.get(i + 1) == Some(&b':') {
            head = false;
            if let Some(rel) = raw.get(i + 2..).and_then(colon_end) { out.try_extend_from_slice(raw.get(i..i + 4 + rel).unwrap_or(b""))?; i += 4 + rel; }
            else { out.try_push(c)?; i += 1; }
        } else if c == b']' { out.try_push(b']')?; in_cls = false; i += 1; }
        else { head = false; out.try_push(c)?; i += 1; }
    }
    out.try_push(b'$')?;
    Ok(in_cls.then_some(start))
}

fn fmt_err(raw: &[u8], reason: &[u8], detail: &[u8], b: &Budget) -> MemResult<KBytes> {
    let mut m = KBytes::new_in(b);
    m.try_extend_from_slice(b"Invalid regular expression: /")?;
    write_glob_re(raw, &mut m, true)?;
    for p in [b"/: error parsing regexp: ".as_slice(), reason, b": `", detail, b"`"] { m.try_extend_from_slice(p)?; }
    Ok(m)
}

fn class_err(raw: &[u8], want_posix: bool, b: &Budget) -> MemResult<KBytes> {
    let (mut in_cls, mut head, mut i, mut prev) = (false, false, 0usize, None::<(u32, usize)>);
    while let Some(&c) = raw.get(i) {
        if !in_cls {
            if c == b'[' { in_cls = true; head = true; prev = None; if raw.get(i + 1) == Some(&b'^') { i += 1; } }
            i += 1; continue;
        }
        if c == b']' && !head { in_cls = false; prev = None; i += 1; continue; }
        head = false;
        if c == b'[' && raw.get(i + 1) == Some(&b':') {
            if let Some(rel) = raw.get(i + 2..).and_then(colon_end) {
                if want_posix && posix_ranges(raw.get(i + 2..i + 2 + rel).unwrap_or(b"")).is_none() { return bytes_in(raw.get(i..i + 4 + rel).unwrap_or(b""), b); }
                prev = None; i += 4 + rel; continue;
            }
        }
        if !want_posix && c == b'-' && raw.get(i + 1).is_some_and(|&n| n != b']') {
            if let Some((lo, lp)) = prev.take() {
                let hp = i + 1 + usize::from(raw.get(i + 1) == Some(&b'\\') && i + 2 < raw.len());
                let (hi, hl) = decode_scalar(raw, hp);
                if lo > hi { return bytes_in(raw.get(lp..hp + hl).unwrap_or(b""), b); }
                i = hp + hl; continue;
            }
        }
        let cp = i;
        if c == b'\\' && i + 1 < raw.len() { i += 1; }
        let (ch, len) = decode_scalar(raw, i);
        prev = Some((ch, cp)); i += len;
    }
    Ok(KBytes::new_in(b))
}

fn match_filter(raw: &[u8], name: &[u8], err: Option<&mut KBytes>, ctx: &mut CmdCtx<'_>) -> Result<Option<bool>, Fail> {
    if raw.len() > BLOCK { return Err(Fail::Work); }
    let b = ctx.live_budget().clone();
    let mut re = KBytes::new_in(&b);
    if let Some(st) = write_glob_re(raw, &mut re, false)? {
        if let Some(dst) = err {
            let mut tail = KBytes::new_in(&b);
            for &c in raw.get(st..).unwrap_or(b"") { if c == b'/' { tail.try_extend_from_slice(b"\\/")?; } else { tail.try_push(c)?; } }
            tail.try_push(b'$')?;
            *dst = fmt_err(raw, b"missing closing ]", &tail, &b)?;
        }
        return Ok(None);
    }
    let mut compiled = match CompiledRegex::compile(&re, RegexMode::Extended, RegexFlags::default(), CompileLimits::default(), &b) {
        Ok(c) => c,
        Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
        Err(RegexError::Syntax(k @ (SyntaxKind::InvalidCharacterRange | SyntaxKind::UnknownPosixClass))) => {
            if let Some(dst) = err { *dst = fmt_err(raw, b"invalid character class range", &class_err(raw, k == SyntaxKind::UnknownPosixClass, &b)?, &b)?; }
            return Ok(None);
        }
        Err(_) => return Ok(None),
    };
    let mut charge = |u| ctx.charge_work(u).map_err(|_| ());
    compiled.is_match(name, &b, &mut charge).map(Some).map_err(|_| Fail::Work)
}

pub fn accept_file(ctx: &mut CmdCtx<'_>, name: &[u8], inc: &[KBytes], exc: &[KBytes], mut err: Option<&mut KBytes>) -> Result<bool, Fail> {
    for (is_inc, list) in [(false, exc), (true, inc)] {
        if is_inc && list.is_empty() { return Ok(true); }
        for pat in list {
            ctx.charge_work(1)?;
            let matched = match_filter(pat, name, err.as_deref_mut(), ctx)?;
            if is_inc {
                match matched { None => return Ok(false), Some(true) => return Ok(true), Some(false) => {} }
            } else if !matches!(matched, Some(false)) {
                return Ok(false);
            }
        }
    }
    Ok(false)
}

pub fn join_path(parent: &[u8], name: &[u8], display: bool, b: &Budget) -> Result<KBytes, Fail> {
    if display && parent == b"." { return bytes_in(name, b).map_err(Into::into); }
    let slash = display || (!parent.is_empty() && !parent.ends_with(b"/"));
    if parent.len() + name.len() + usize::from(slash) > BLOCK { return Err(Fail::Work); }
    let mut path = bytes_in(parent, b)?;
    if slash { path.try_push(b'/')?; }
    path.try_extend_from_slice(name)?;
    Ok(path)
}

/// Advances the incremental min-heap over the top directory's flat slice `names[start..start+len]`.
pub fn heap_step(names: &mut KVec<KBytes>, kinds: &mut KVec<u8>, meta: &mut KVec<usize>) -> Result<bool, Fail> {
    let base = meta.len().checked_sub(META_STRIDE).ok_or(Fail::Work)?;
    let [start, len, build, sift, ..] = meta.as_mut_slice().get_mut(base..).ok_or(Fail::Work)? else { return Err(Fail::Work); };
    let (start, len) = (*start, *len);
    if *sift == SIFT_NONE {
        if *build == 0 { return Ok(true); }
        *build -= 1;
        *sift = *build;
        return Ok(false);
    }
    let cur = *sift;
    *sift = SIFT_NONE;
    let left = cur * 2 + 1;
    if left >= len { return Ok(false); }
    let a = names.get(start + left).ok_or(Fail::Work)?;
    let child = left + usize::from(left + 1 < len && names.get(start + left + 1).is_some_and(|b| name_cmp(b, a).is_lt()));
    if name_cmp(names.get(start + child).ok_or(Fail::Work)?, names.get(start + cur).ok_or(Fail::Work)?).is_lt() {
        names.as_mut_slice().swap(start + cur, start + child);
        kinds.as_mut_slice().swap(start + cur, start + child);
        *sift = child;
    }
    Ok(false)
}
