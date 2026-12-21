//! AWK string and regex builtins matching `just-bash 3.6.0` semantics.
use super::super::super::support::push_cp_utf8;
use super::super::{Fail, Res};
use super::{check_str, Runner};
use crate::mem::{Budget, KBytes};
use crate::num::{f64_trunc, next_utf8_recovery};

pub(super) const B_LEN: u8 = 0;
pub(super) const B_SUBSTR: u8 = 1;
pub(super) const B_INDEX: u8 = 2;
pub(super) const B_SPLIT: u8 = 3;
pub(super) const B_MATCH: u8 = 4;
pub(super) const B_SUB: u8 = 5;
pub(super) const B_GSUB: u8 = 6;
pub(super) const B_GENSUB: u8 = 7;
pub(super) const B_LOWER: u8 = 8;
pub(super) const B_UPPER: u8 = 9;

pub(super) fn builtin_id(name: &[u8]) -> Option<u8> {
    Some(match name {
        b"length" => B_LEN, b"substr" => B_SUBSTR, b"index" => B_INDEX,
        b"split" => B_SPLIT, b"match" => B_MATCH, b"sub" => B_SUB,
        b"gsub" => B_GSUB, b"gensub" => B_GENSUB, b"tolower" => B_LOWER,
        b"toupper" => B_UPPER, _ => return None,
    })
}

pub(super) fn is_stub_builtin(name: &[u8]) -> bool {
    matches!(
        name,
        b"system" | b"systime" | b"strftime" | b"mktime"
            | b"sprintf" | b"int" | b"sqrt" | b"exp" | b"log"
            | b"sin" | b"cos" | b"atan2" | b"rand" | b"srand"
    )
}

pub(super) fn utf16_len(s: &[u8]) -> u64 {
    let (mut n, mut i) = (0u64, 0usize);
    while i < s.len() {
        let (cp, len) = next_utf8_recovery(&s[i..]);
        n += if cp > 0xffff { 2 } else { 1 };
        i += len;
    }
    n
}

#[inline(never)]
fn substr_utf16(s: &[u8], start: f64, len: Option<f64>, out: &mut KBytes) -> Res<()> {
    out.clear();
    let t = f64_trunc(start);
    let s0 = if t.is_nan() || t < 1.0 { 0 } else if t > usize::MAX as f64 { return Ok(()); } else { (t as usize) - 1 };
    let e0 = match len {
        None => usize::MAX,
        Some(l) => {
            let tl = f64_trunc(l);
            if tl.is_nan() || tl <= 0.0 { return Ok(()); }
            if tl > usize::MAX as f64 { usize::MAX } else { s0.saturating_add(tl as usize) }
        }
    };
    let (mut u, mut i) = (0usize, 0usize);
    while i < s.len() && u < e0 {
        let (cp, step) = next_utf8_recovery(&s[i..]);
        let next_u = u + if cp > 0xffff { 2 } else { 1 };
        if next_u > s0 {
            if u >= s0 && next_u <= e0 {
                out.try_extend_from_slice(&s[i..i + step]).map_err(Fail::Mem)?;
            } else {
                push_cp_utf8(out, 0xfffd).map_err(Fail::Mem)?;
            }
        }
        u = next_u;
        i += step;
    }
    Ok(())
}

#[inline(never)]
fn index_utf16(hay: &[u8], needle: &[u8], runner: &mut dyn Runner) -> Res<f64> {
    if needle.is_empty() { return Ok(1.0); }
    if needle.len() > hay.len() { return Ok(0.0); }
    for i in 0..=(hay.len() - needle.len()) {
        if i & 1023 == 0 && i > 0 { runner.work(1)?; }
        if &hay[i..i + needle.len()] == needle { return Ok((1 + utf16_len(&hay[..i])) as f64); }
    }
    Ok(0.0)
}

#[inline(never)]
fn convert_case(s: &[u8], upper: bool, max_str: u64, budget: &Budget, out: &mut KBytes, runner: &mut dyn Runner) -> Res<()> {
    out.clear();
    let (mut i, mut enc) = (0usize, [0u8; 4]);
    while i < s.len() {
        if i & 255 == 0 && i > 0 { runner.work(1)?; }
        let (cp, step) = next_utf8_recovery(&s[i..]);
        i += step;
        let Some(c) = char::from_u32(cp) else { push_cp_utf8(out, 0xfffd).map_err(Fail::Mem)?; continue; };
        if upper {
            for ch in c.to_uppercase() { out.try_extend_from_slice(ch.encode_utf8(&mut enc).as_bytes()).map_err(Fail::Mem)?; }
        } else {
            for ch in c.to_lowercase() { out.try_extend_from_slice(ch.encode_utf8(&mut enc).as_bytes()).map_err(Fail::Mem)?; }
        }
        check_str(out.len(), max_str, budget)?;
    }
    Ok(())
}
