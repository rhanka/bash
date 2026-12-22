//! AWK string and regex builtins matching `just-bash 3.6.0` semantics.
use super::super::super::support::{fmt_u64, push_cp_utf8, utf8::{is_case_ignorable, is_cased}};
use super::super::{push_u64, Expr, Fail, Res, VAR_FS, VAR_RLENGTH, VAR_RSTART};
use super::{cached_regex, check_str, is_js_space, to_num, val_slice, Ctx, ERes, Runner, State, Task, Val};
use crate::mem::{Budget, KBytes, KVec};
use crate::num::{f64_trunc, next_utf8_recovery, parse_f64_prefix};
use crate::regex::{Captures, MatchError, Span};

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
pub(super) const B_SPRINTF: u8 = 10;
pub(super) const B_INT: u8 = 11;
pub(super) const B_SQRT: u8 = 12;
pub(super) const B_EXP: u8 = 13;
pub(super) const B_LOG: u8 = 14;
pub(super) const B_SIN: u8 = 15;
pub(super) const B_COS: u8 = 16;
pub(super) const B_ATAN2: u8 = 17;
pub(super) const B_RAND: u8 = 18;
pub(super) const B_SRAND: u8 = 19;

pub(super) fn builtin_id(name: &[u8]) -> Option<u8> {
    Some(match name {
        b"length" => B_LEN, b"substr" => B_SUBSTR, b"index" => B_INDEX,
        b"split" => B_SPLIT, b"match" => B_MATCH, b"sub" => B_SUB,
        b"gsub" => B_GSUB, b"gensub" => B_GENSUB, b"tolower" => B_LOWER,
        b"toupper" => B_UPPER, b"sprintf" => B_SPRINTF, b"int" => B_INT,
        b"sqrt" => B_SQRT, b"exp" => B_EXP, b"log" => B_LOG, b"sin" => B_SIN,
        b"cos" => B_COS, b"atan2" => B_ATAN2, b"rand" => B_RAND,
        b"srand" => B_SRAND, _ => return None,
    })
}

pub(super) fn is_stub_builtin(name: &[u8]) -> bool {
    matches!(name, b"system" | b"systime" | b"strftime" | b"mktime")
}

pub(super) fn rng_mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

// 2/pi bits 1..=1152 as eighteen big-endian u64 words (Payne-Hanek table).
const INVPIO2: [u64; 18] = [
    0xa2f9836e4e441529, 0xfc2757d1f534ddc0, 0xdb6295993c439041, 0xfe5163abdebbc561, 0xb7246e3a424dd2e0, 0x06492eea09d1921c,
    0xfe1deb1cb129a73e, 0xe88235f52ebb4484, 0xe99c7026b45f7e41, 0x3991d639835339f4, 0x9c845f8bbdf9283b, 0x1ff897ffde05980f,
    0xef2f118b5a0a6d1f, 0x6d367ecf27cb09b7, 0x4f463f669e5fea2d, 0x7527bac7ebe5f17b, 0x3d0739f78a5292ea, 0x6bfb5fb11f8d5d08,
];

/// Payne-Hanek reduction for finite `ax > 1e6`: with ax = n*pi/2 + r, |r| <= pi/4,
/// returns (n mod 4, r). Extracts the 128-bit window of ax*2/pi (2 integer bits,
/// 126 fraction bits, down to 2^-126) from the table window covering the exponent,
/// using u128 limb products (no allocation, fixed shifts).
fn sincos_reduced(ax: f64) -> (u32, f64) {
    let bits = ax.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32 - 1023;
    let m = (bits & 0x000f_ffff_ffff_ffff) | 0x0010_0000_0000_0000;
    let (p0, p1, p2, s): (u128, u128, u128, u32) = if e < 55 {
        (0, m as u128 * INVPIO2[0] as u128, m as u128 * INVPIO2[1] as u128, (110 - e) as u32)
    } else {
        let w = (((e - 55) >> 6) as usize) & 15;
        (m as u128 * INVPIO2[w] as u128, m as u128 * INVPIO2[w + 1] as u128,
            m as u128 * INVPIO2[w + 2] as u128, (64 * w as i32 + 174 - e) as u32)
    };
    // 128-bit window of ax*2/pi: 2 integer bits, 126 fraction bits.
    let t = s - 56;
    let h = p0.wrapping_shl(64).wrapping_add(p1).wrapping_shl(64 - t).wrapping_add(p2.wrapping_shr(t));
    let up = (h >> 125) as u32 & 1;
    let q = ((h >> 126) as u32 + up) & 3;
    let g = h << 2;
    let g = if up != 0 { g.wrapping_neg() } else { g };
    let f = (g >> 64) as u64 as f64 * f64::from_bits(0x3bf0_0000_0000_0000) + g as u64 as f64 * f64::from_bits(0x37f0_0000_0000_0000);
    let f = if up != 0 { -f } else { f };
    (q, f * core::f64::consts::FRAC_PI_2)
}

#[inline(never)]
fn sincos_f64(x: f64, is_cos: bool) -> f64 {
    if x.is_nan() || x.is_infinite() { return f64::NAN; }
    if x == 0.0 { return if is_cos { 1.0 } else { x }; }
    let (q0, r, neg) = if x.abs() <= 1.0e6 {
        let p1 = f64::from_bits(0x3ff9_21fb_5440_0000);
        let p2 = f64::from_bits(0x3dd0_b461_1a60_0000);
        let p3 = f64::from_bits(0x3ba3_198a_2e00_0000);
        let p4 = f64::from_bits(0x397b_839a_2520_49c1);
        let nf = crate::num::f64_floor(x * 0.63661977236758134308 + 0.5);
        let r = (((x - nf * p1) - nf * p2) - nf * p3) - nf * p4;
        ((nf - 4.0 * crate::num::f64_floor(nf * 0.25)) as i32, r, false)
    } else {
        let (q, r) = sincos_reduced(x.abs());
        (q as i32, r, x < 0.0)
    };
    let r2 = r * r;
    let mut q = q0;
    if is_cos { q = (q + 1) & 3; }
    let (mut term, mut sum) = if q & 1 == 0 { (r, r) } else { (1.0, 1.0) };
    let off = if q & 1 == 0 { 0.0 } else { -1.0 };
    for d in 1..=8 {
        let k = (2 * d) as f64 + off;
        term *= -r2 / (k * (k + 1.0));
        sum += term;
    }
    let s = if q & 2 != 0 { -sum } else { sum };
    if neg && !is_cos { -s } else { s }
}

#[inline(never)]
fn atan_f64(t: f64) -> f64 {
    let hi = t > 1.0;
    let u = if hi { 1.0 / t } else { t };
    let (v, shift) = if u > 0.2679491924311227 {
        ((u * 1.7320508075688772 - 1.0) / (u + 1.7320508075688772), core::f64::consts::FRAC_PI_6)
    } else { (u, 0.0) };
    let v2 = v * v;
    let (mut term, mut sum) = (v, v);
    for k in 1..=13 { term *= -v2; sum += term / ((2 * k + 1) as f64); }
    let a = shift + sum;
    if hi { core::f64::consts::FRAC_PI_2 - a } else { a }
}

#[inline(never)]
fn atan2_f64(y: f64, x: f64) -> f64 {
    let pi = core::f64::consts::PI;
    if y.is_nan() || x.is_nan() { return f64::NAN; }
    if x == 0.0 {
        return if y > 0.0 { core::f64::consts::FRAC_PI_2 }
            else if y < 0.0 { -core::f64::consts::FRAC_PI_2 }
            else if x.is_sign_negative() { if y.is_sign_negative() { -pi } else { pi } }
            else { y };
    }
    let a = if y.is_infinite() && x.is_infinite() { core::f64::consts::FRAC_PI_4 } else { atan_f64(y.abs() / x.abs()) };
    let a = if x < 0.0 { pi - a } else { a };
    if y.is_sign_negative() { -a } else { a }
}

#[inline(never)]
fn run_math(st: &mut State, prog: &super::Program, bid: u8, pcount: u16, av: &[Val]) -> f64 {
    let a0 = av.first().copied().unwrap_or(Val::Uninit);
    let a1 = av.get(1).copied().unwrap_or(Val::Uninit);
    let x = if pcount >= 1 { to_num(st, prog, a0) } else { 0.0 };
    match bid {
        B_INT => if x.is_finite() { crate::num::f64_floor(x) } else { x },
        B_SQRT => if pcount == 0 { 0.0 } else { crate::num::sqrt_f64(x) },
        B_EXP => if x.is_nan() { f64::NAN } else { crate::num::exp_f64(x) },
        B_LOG => if pcount == 0 { 0.0 } else if x < 0.0 || x.is_nan() { f64::NAN } else if x == 0.0 { f64::NEG_INFINITY } else if x.is_infinite() { f64::INFINITY } else { crate::num::ln_f64(x) },
        B_SIN => if pcount == 0 { 0.0 } else { sincos_f64(x, false) },
        B_COS => if pcount == 0 { 0.0 } else { sincos_f64(x, true) },
        B_ATAN2 => if pcount == 0 { 0.0 } else { atan2_f64(x, if pcount >= 2 { to_num(st, prog, a1) } else { 0.0 }) },
        B_RAND => {
            st.rng_state = st.rng_state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            ((rng_mix(st.rng_state) >> 11) as f64) * 1.1102230246251565e-16
        }
        _ => {
            let s = if pcount == 0 { st.rng_seed + 1.0 } else { x };
            st.rng_seed = s;
            st.rng_state = rng_mix((s + 0.0).to_bits());
            s
        }
    }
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

/// Linear (KMP) search for a non-empty `pat` from `start`, one work unit per 64 bytes. `borders`
/// starts empty and keeps the pattern's border table across calls.
#[inline(never)]
fn find_from(hay: &[u8], start: usize, pat: &[u8], borders: &mut KVec<u32>, runner: &mut dyn Runner) -> Res<Option<usize>> {
    if pat.len() > hay.len() - start { return Ok(None); }
    let step = |mut k: usize, c: u8, t: &[u32]| {
        while k > 0 && pat[k] != c { k = t[k - 1] as usize; }
        if pat[k] == c { k + 1 } else { 0 }
    };
    let mut k = 0usize;
    for i in borders.len()..pat.len() {
        if i & 63 == 63 { runner.work(1)?; }
        if i > 0 { k = step(k, pat[i], borders.as_slice()); }
        borders.try_push(k as u32).map_err(Fail::Mem)?;
    }
    k = 0;
    for i in start..hay.len() {
        if i & 63 == 63 { runner.work(1)?; }
        k = step(k, hay[i], borders.as_slice());
        if k == pat.len() { return Ok(Some(i + 1 - k)); }
    }
    Ok(None)
}

#[inline(never)]
fn convert_case(s: &[u8], upper: bool, max_str: u64, budget: &Budget, out: &mut KBytes, runner: &mut dyn Runner) -> Res<()> {
    out.clear();
    let (mut i, mut cased) = (0usize, false);
    while i < s.len() {
        if i & 255 == 0 && i > 0 { runner.work(1)?; }
        let (cp, step) = next_utf8_recovery(&s[i..]);
        i += step;
        let Some(c) = char::from_u32(cp) else { cased = false; push_cp_utf8(out, 0xfffd).map_err(Fail::Mem)?; continue; };
        // Final_Sigma, as in `uniq -i`: a cased letter before, none after, case-ignorable ones skipped.
        let (mut fin, mut j) = (!upper && cased && c == 'Σ', i);
        while fin && j < s.len() {
            let (d, n) = next_utf8_recovery(&s[j..]);
            let d = char::from_u32(d).unwrap_or('\u{fffd}');
            if !is_case_ignorable(d) { fin = !is_cased(d); break; }
            j += n;
        }
        if !upper && !is_case_ignorable(c) { cased = is_cased(c); }
        if upper {
            for ch in c.to_uppercase() { push_cp_utf8(out, ch as u32).map_err(Fail::Mem)?; }
        } else {
            for ch in c.to_lowercase() { push_cp_utf8(out, if fin { 0x3c2 } else { ch as u32 }).map_err(Fail::Mem)?; }
        }
        check_str(out.len(), max_str, budget)?;
    }
    Ok(())
}

#[inline(never)]
fn rx_err(werr: Option<Fail>, e: MatchError) -> Fail {
    werr.unwrap_or_else(|| match e { MatchError::Mem(m) => Fail::Mem(m), _ => Fail::Work })
}

#[inline(never)]
pub(super) fn set_oob_for(st: &mut State, s: &[u8]) -> Res<()> {
    st.err_msg.clear();
    st.err_msg.try_extend_from_slice(b"awk: start index out of bounds: ").map_err(Fail::Mem)?;
    push_u64(&mut st.err_msg, utf16_len(s) + 1)?;
    st.err_msg.try_push(b'\n').map_err(Fail::Mem)?;
    st.err_code = 2;
    Ok(())
}

#[inline(never)]
fn clear_arr(st: &mut State, aid: u32, runner: &mut dyn Runner) -> Res<()> {
    let mut n = 0u32;
    loop {
        let head = st.arr_heads[aid as usize];
        if head == u32::MAX { return Ok(()); }
        if n & 63 == 0 && n > 0 { runner.work(1)?; }
        st.arr_remove(head);
        n += 1;
    }
}

fn push_arr_elem(st: &mut State, aid: u32, idx: u64, val: &[u8]) -> Res<()> {
    let mut nb = [0u8; 20];
    let key = fmt_u64(idx, &mut nb);
    let sid = st.alloc_slot(val)?;
    let r = st.arr_put(aid, key, Val::Str(sid), true);
    st.free_slot(sid);
    r
}

#[inline(never)]
fn do_split(st: &mut State, aid: u32, hay: &[u8], sep: &[u8], is_re: bool, runner: &mut dyn Runner) -> Res<f64> {
    clear_arr(st, aid, runner)?;
    let mut count = 0u64;
    if is_re {
        let b = st.budget.clone();
        if cached_regex(&mut st.dyn_re, &mut st.dyn_pat, &mut st.dyn_set, sep, &b)?.is_none() {
            push_arr_elem(st, aid, 1, hay)?;
            return Ok(1.0);
        }
        let mut re_slot = core::mem::replace(&mut st.dyn_re, KVec::new_in(&b));
        let mut r = Ok(0.0);
        if let Some(re) = re_slot.get_mut(0) {
            let (mut last_end, mut search_at, mut werr) = (0usize, 0usize, None);
            r = (|| -> Res<f64> {
                loop {
                    if search_at > hay.len() { set_oob_for(st, hay)?; return Ok(0.0); }
                    let mut fwork = |u| match runner.work(u) { Ok(()) => Ok(()), Err(e) => { werr = Some(e); Err(()) } };
                    match re.find_at(hay, search_at, &b, &mut fwork) {
                        Err(e) => return Err(rx_err(werr, e)),
                        Ok(None) => { count += 1; push_arr_elem(st, aid, count, &hay[last_end..])?; return Ok(count as f64); }
                        Ok(Some(sp)) => {
                            search_at = if sp.end > sp.start { sp.end }
                                else if sp.end == hay.len() { hay.len() + 1 }
                                else { sp.end + next_utf8_recovery(&hay[sp.end..]).1 };
                            count += 1; push_arr_elem(st, aid, count, &hay[last_end..sp.start])?;
                            last_end = sp.end;
                        }
                    }
                }
            })();
        }
        st.dyn_re = re_slot;
        return r;
    }
    if sep.is_empty() {
        let mut i = 0usize;
        while i < hay.len() {
            if i & 63 == 0 && i > 0 { runner.work(1)?; }
            let (cp, step) = next_utf8_recovery(&hay[i..]);
            if cp > 0xffff {
                count += 1; push_arr_elem(st, aid, count, "\u{fffd}".as_bytes())?;
                count += 1; push_arr_elem(st, aid, count, "\u{fffd}".as_bytes())?;
            } else {
                let slice = if char::from_u32(cp).is_some() { &hay[i..i + step] } else { "\u{fffd}".as_bytes() };
                count += 1; push_arr_elem(st, aid, count, slice)?;
            }
            i += step;
        }
        return Ok(count as f64);
    }
    if sep == b" " {
        let (mut i, mut start) = (0usize, 0usize);
        while i < hay.len() {
            if i & 255 == 0 && i > 0 { runner.work(1)?; }
            let (cp, step) = if hay[i] < 0x80 { (hay[i] as u32, 1) } else { next_utf8_recovery(&hay[i..]) };
            if is_js_space(cp) {
                count += 1; push_arr_elem(st, aid, count, &hay[start..i])?;
                while i < hay.len() {
                    let (cp2, st2) = if hay[i] < 0x80 { (hay[i] as u32, 1) } else { next_utf8_recovery(&hay[i..]) };
                    if !is_js_space(cp2) { break; }
                    i += st2;
                }
                start = i;
            } else {
                i += step;
            }
        }
        count += 1; push_arr_elem(st, aid, count, &hay[start..])?;
        return Ok(count as f64);
    }
    let (mut start, mut borders) = (0usize, KVec::new_in(&st.budget));
    while let Some(pos) = find_from(hay, start, sep, &mut borders, runner)? {
        if count & 63 == 0 && count > 0 { runner.work(1)?; }
        count += 1; push_arr_elem(st, aid, count, &hay[start..pos])?;
        start = pos + sep.len();
    }
    count += 1; push_arr_elem(st, aid, count, &hay[start..])?;
    Ok(count as f64)
}

#[inline(never)]
fn do_match(st: &mut State, hay: &[u8], pat: &[u8], runner: &mut dyn Runner) -> Res<f64> {
    let b = st.budget.clone();
    let mut werr = None;
    let found = match cached_regex(&mut st.dyn_re, &mut st.dyn_pat, &mut st.dyn_set, pat, &b)? {
        Some(re) => {
            let mut fwork = |u| match runner.work(u) { Ok(()) => Ok(()), Err(e) => { werr = Some(e); Err(()) } };
            re.find_at(hay, 0, &b, &mut fwork).map_err(|e| rx_err(werr, e))?
        }
        None => None,
    };
    let (rs, rl) = match found {
        Some(sp) => ((1 + utf16_len(&hay[..sp.start])) as f64, utf16_len(&hay[sp.start..sp.end]) as f64),
        None => (0.0, -1.0),
    };
    let o0 = st.vars[VAR_RSTART]; st.vars[VAR_RSTART] = Val::Num(rs); st.drop_val(o0);
    let o1 = st.vars[VAR_RLENGTH]; st.vars[VAR_RLENGTH] = Val::Num(rl); st.drop_val(o1);
    Ok(rs)
}

#[inline(never)]
fn expand_repl(repl: &[u8], hay: &[u8], full: Span, caps: Option<&Captures>, max_str: u64, budget: &Budget, out: &mut KBytes) -> Res<()> {
    let mut i = 0usize;
    while i < repl.len() {
        let b = repl[i];
        if b == b'&' {
            out.try_extend_from_slice(&hay[full.start..full.end]).map_err(Fail::Mem)?;
            i += 1;
        } else if b == b'\\' && i + 1 < repl.len() {
            let c = repl[i + 1];
            if caps.is_some() && c.is_ascii_digit() {
                if let Some(sp) = caps.and_then(|cp| cp.group((c - b'0') as usize)) {
                    out.try_extend_from_slice(&hay[sp.start..sp.end]).map_err(Fail::Mem)?;
                }
            } else {
                let c = match c { b'n' if caps.is_some() => b'\n', b't' if caps.is_some() => b'\t', _ => c };
                out.try_push(c).map_err(Fail::Mem)?;
            }
            i += 2;
        } else { out.try_push(b).map_err(Fail::Mem)?; i += 1; }
        check_str(out.len(), max_str, budget)?;
    }
    Ok(())
}

fn gensub_mode(how: &[u8]) -> i64 {
    if how == b"g" || how == b"G" { return 0; }
    match parse_f64_prefix(how).map(f64_trunc) {
        Some(n) if n < 0.0 => -1,
        Some(n) if n >= 1.0 => if n > i64::MAX as f64 { i64::MAX } else { n as i64 },
        _ => 1,
    }
}

#[inline(never)]
fn do_replace(st: &mut State, hay: &[u8], pat: &[u8], repl: &[u8], mode: i64, is_gensub: bool, runner: &mut dyn Runner) -> Res<(KBytes, u64, bool)> {
    let b = st.budget.clone();
    let mut out = KBytes::new_in(&b);
    if mode < 0 { out.try_extend_from_slice(hay).map_err(Fail::Mem)?; return Ok((out, 0, false)); }
    let Some(re) = cached_regex(&mut st.dyn_re, &mut st.dyn_pat, &mut st.dyn_set, pat, &b)? else {
        out.try_extend_from_slice(hay).map_err(Fail::Mem)?; return Ok((out, 0, false));
    };
    let (mut search_at, mut last_end, mut mnum, mut count, mut werr) = (0usize, 0usize, 0i64, 0u64, None);
    let mut fwork = |u| match runner.work(u) { Ok(()) => Ok(()), Err(e) => { werr = Some(e); Err(()) } };
    while search_at <= hay.len() {
        let full = if is_gensub {
            match re.captures_at(hay, search_at, &b, &mut fwork) {
                Err(e) => return Err(rx_err(werr, e)),
                Ok(None) => break,
                Ok(Some(c)) => {
                    let full = c.full();
                    mnum += 1;
                    if mode == 0 || mnum == mode {
                        out.try_extend_from_slice(&hay[last_end..full.start]).map_err(Fail::Mem)?;
                        expand_repl(repl, hay, full, Some(&c), st.limits.max_str, &b, &mut out)?;
                        last_end = full.end; count += 1;
                        if mode != 0 { break; }
                    }
                    full
                }
            }
        } else {
            match re.find_at(hay, search_at, &b, &mut fwork) {
                Err(e) => return Err(rx_err(werr, e)),
                Ok(None) => break,
                Ok(Some(full)) => {
                    mnum += 1;
                    if mode == 0 || mnum == mode {
                        out.try_extend_from_slice(&hay[last_end..full.start]).map_err(Fail::Mem)?;
                        expand_repl(repl, hay, full, None, st.limits.max_str, &b, &mut out)?;
                        last_end = full.end; count += 1;
                        if mode != 0 { break; }
                    }
                    full
                }
            }
        };
        search_at = if full.end > full.start { full.end }
            else if full.end == hay.len() { break; }
            else { full.end + next_utf8_recovery(&hay[full.end..]).1 };
    }
    out.try_extend_from_slice(&hay[last_end..]).map_err(Fail::Mem)?;
    check_str(out.len(), st.limits.max_str, &b)?;
    Ok((out, count, true))
}

fn need_eval(bid: u8, idx: u16, expr: Expr) -> bool {
    match bid {
        B_LEN | B_LOWER | B_UPPER | B_INT | B_SQRT | B_EXP | B_LOG | B_SIN | B_COS | B_SRAND => idx == 0,
        B_RAND => false,
        B_SUBSTR => idx < 3,
        B_INDEX | B_ATAN2 => idx < 2,
        B_SPLIT => idx == 0 || (idx == 2 && !matches!(expr, Expr::Regex(_))),
        B_MATCH => idx == 0 || (idx == 1 && !matches!(expr, Expr::Regex(_))),
        B_SUB | B_GSUB => (idx == 0 && !matches!(expr, Expr::Regex(_))) || idx == 1,
        _ => (idx == 0 && !matches!(expr, Expr::Regex(_))) || (1..4).contains(&idx),
    }
}

pub(super) fn push_builtin_args(st: &mut Ctx<'_>, tasks: &mut KVec<Task>, bid: u8, pstart: u32, pcount: u16) -> ERes<()> {
    st.push_t(tasks, Task::Builtin(bid, pstart, pcount))?;
    if bid == B_SPRINTF { return super::push_rev_args(st, tasks, pstart, pcount); }
    for j in (0..pcount.min(4)).rev() {
        let eid = st.prog.print_args[pstart as usize + j as usize];
        let expr = st.prog.exprs[eid as usize];
        if matches!(bid, B_SUB | B_GSUB) && j == 2 {
            if let Expr::Field(inner) = expr { st.push_t(tasks, Task::Eval(inner))?; }
            continue;
        }
        if need_eval(bid, j, expr) { st.push_t(tasks, Task::Eval(eid))?; }
    }
    Ok(())
}

fn arg_expr(st: &Ctx<'_>, pstart: u32, pcount: u16, idx: u16) -> Option<Expr> {
    if idx < pcount { st.prog.exprs.get(st.prog.print_args[pstart as usize + idx as usize] as usize).copied() } else { None }
}

fn copy_val(st: &mut State, strs: &[KBytes], v: Val) -> Res<KBytes> {
    let mut out = KBytes::new_in(&st.budget);
    let s = val_slice(st.str_pool.as_slice(), st.rec0.as_slice(), strs, &st.budget, v, &mut st.tmp_a)?;
    out.try_extend_from_slice(s).map_err(Fail::Mem)?;
    Ok(out)
}

fn slot_val(st: &mut State, bytes: &[u8]) -> Res<Val> { Ok(Val::Str(st.alloc_slot(bytes)?)) }

#[inline(never)]
fn run_sub(
    st: &mut Ctx<'_>, vals: &mut KVec<Val>, bid: u8, pcount: u16,
    e0: Option<Expr>, e2: Option<Expr>, av: &[Val], k: &mut usize,
) -> Res<Val> {
    if pcount < 2 { return Ok(Val::Num(0.0)); }
    let strs = st.prog.strs.as_slice();
    let tv = if matches!(e0, Some(Expr::Regex(_))) { None } else { let v = av.get(*k).copied(); *k += 1; v };
    let pat = pat_of(st, e0, tv)?;
    let rv = av.get(*k).copied().unwrap_or(Val::Uninit); *k += 1;
    let repl = copy_val(st.st, strs, rv)?;
    let fidx = if pcount < 3 { Some(0.0) } else if matches!(e2, Some(Expr::Field(_))) {
        let fv = av.get(*k).copied().unwrap_or(Val::Uninit); *k += 1; Some(to_num(st.st, st.prog, fv))
    } else { None };
    let hay = if let Some(Expr::Var(vid)) = e2 {
        copy_val(st.st, strs, st.st.vars[vid as usize])?
    } else if let Some(idx) = fidx {
        copy_val(st.st, strs, st.st.read_field(idx))?
    } else { return Ok(Val::Num(0.0)); };
    let mode = if bid == B_GSUB { 0 } else { 1 };
    let (out, count, re_ok) = do_replace(st.st, hay.as_slice(), pat.as_slice(), repl.as_slice(), mode, false, st.runner)?;
    // Any field but $0 with a valid pattern writes back even on 0 matches: >= 1 extends NF, < 0 only rebuilds $0.
    let neg = matches!(fidx, Some(i) if i < 0.0);
    if count > 0 || (re_ok && (neg || matches!(fidx, Some(i) if i >= 1.0))) {
        if fidx.is_some() { st.st.pin_recs(vals.as_mut_slice())?; }
        let sv = slot_val(st.st, out.as_slice())?;
        let nf = Val::Num(st.st.fields.len() as f64);
        let wr = if neg { st.st.write_var(st.prog, super::VAR_NF, nf) }
            else if let Some(Expr::Var(vid)) = e2 { st.st.write_var(st.prog, vid as usize, sv) }
            else { st.st.write_field(st.prog, fidx.unwrap_or(0.0), sv, &mut |u| st.runner.work(u)) };
        st.st.drop_val(sv);
        wr?;
    }
    Ok(Val::Num(count as f64))
}

#[inline(never)]
fn pat_of(cx: &mut Ctx<'_>, e: Option<Expr>, tv: Option<Val>) -> Res<KBytes> {
    if let Some(Expr::Regex(rid)) = e {
        let mut out = KBytes::new_in(cx.budget);
        out.try_extend_from_slice(cx.prog.regexes[rid as usize].as_slice()).map_err(Fail::Mem)?;
        return Ok(out);
    }
    copy_val(cx.st, cx.prog.strs.as_slice(), tv.unwrap_or(Val::Uninit))
}

#[inline(never)]
fn run_builtin(st: &mut Ctx<'_>, vals: &mut KVec<Val>, bid: u8, pstart: u32, pcount: u16, av: &[Val]) -> Res<Val> {
    let strs = st.prog.strs.as_slice();
    let (e0, e1, e2) = (arg_expr(st, pstart, pcount, 0), arg_expr(st, pstart, pcount, 1), arg_expr(st, pstart, pcount, 2));
    let mut k = 0usize;
    if matches!(bid, B_SUB | B_GSUB) { return run_sub(st, vals, bid, pcount, e0, e2, av, &mut k); }
    let mut take = || -> Val { let v = av.get(k).copied().unwrap_or(Val::Uninit); k += 1; v };
    match bid {
        B_LEN => {
            let n = if pcount == 0 { utf16_len(st.st.rec0.as_slice()) } else {
                let s = val_slice(st.st.str_pool.as_slice(), st.st.rec0.as_slice(), strs, st.budget, take(), &mut st.st.tmp_a)?;
                utf16_len(s)
            };
            Ok(Val::Num(n as f64))
        }
        B_LOWER | B_UPPER => {
            if pcount == 0 { return Ok(Val::Uninit); }
            let hay = copy_val(st.st, strs, take())?;
            let (max_str, b) = (st.st.limits.max_str, st.budget.clone());
            let mut out = KBytes::new_in(&b);
            convert_case(hay.as_slice(), bid == B_UPPER, max_str, &b, &mut out, st.runner)?;
            slot_val(st.st, out.as_slice())
        }
        B_SUBSTR => {
            if pcount < 2 { return Ok(Val::Uninit); }
            let hay = copy_val(st.st, strs, take())?;
            let start = to_num(st.st, st.prog, take());
            let len = if pcount >= 3 { Some(to_num(st.st, st.prog, take())) } else { None };
            let mut out = KBytes::new_in(st.budget);
            substr_utf16(hay.as_slice(), start, len, &mut out)?;
            slot_val(st.st, out.as_slice())
        }
        B_INDEX => {
            if pcount < 2 { return Ok(Val::Num(0.0)); }
            let hay = copy_val(st.st, strs, take())?;
            let needle = copy_val(st.st, strs, take())?;
            if needle.is_empty() { return Ok(Val::Num(1.0)); }
            let at = find_from(hay.as_slice(), 0, needle.as_slice(), &mut KVec::new_in(st.budget), st.runner)?;
            Ok(Val::Num(at.map_or(0.0, |i| (1 + utf16_len(&hay[..i])) as f64)))
        }
        B_SPLIT => {
            if pcount < 2 { return Ok(Val::Num(0.0)); }
            let hay = copy_val(st.st, strs, take())?;
            let Some(Expr::Var(vid)) = e1 else { return Ok(Val::Num(0.0)); };
            let is_re = matches!(e2, Some(Expr::Regex(_)));
            let sep = if pcount >= 3 {
                let tv = if is_re { None } else { Some(take()) };
                pat_of(st, e2, tv)?
            } else { copy_val(st.st, strs, st.st.vars[VAR_FS])? };
            let aid = st.st.aid(vid);
            Ok(Val::Num(do_split(st.st, aid, hay.as_slice(), sep.as_slice(), is_re, st.runner)?))
        }
        B_MATCH => {
            if pcount < 2 { return Ok(Val::Num(0.0)); }
            let hay = copy_val(st.st, strs, take())?;
            let tv = if matches!(e1, Some(Expr::Regex(_))) { None } else { Some(take()) };
            let pat = pat_of(st, e1, tv)?;
            Ok(Val::Num(do_match(st.st, hay.as_slice(), pat.as_slice(), st.runner)?))
        }
        _ => {
            if pcount < 3 { return Ok(Val::Uninit); }
            let tv = if matches!(e0, Some(Expr::Regex(_))) { None } else { Some(take()) };
            let pat = pat_of(st, e0, tv)?;
            let repl = copy_val(st.st, strs, take())?;
            let how = copy_val(st.st, strs, take())?;
            let hay = if pcount >= 4 { copy_val(st.st, strs, take())? } else { copy_val(st.st, strs, st.st.read_field(0.0))? };
            let (out, _, _) = do_replace(st.st, hay.as_slice(), pat.as_slice(), repl.as_slice(), gensub_mode(how.as_slice()), true, st.runner)?;
            slot_val(st.st, out.as_slice())
        }
    }
}

pub(super) fn eval_builtin(st: &mut Ctx<'_>, vals: &mut KVec<Val>, bid: u8, pstart: u32, pcount: u16) -> ERes<()> {
    if bid == B_SPRINTF {
        let base = vals.len().saturating_sub(pcount as usize);
        let r = super::fmt_printf(st.st, st.prog, st.runner, &vals.as_slice()[base..]);
        for &v in &vals.as_slice()[base..] { st.st.drop_val(v); }
        vals.truncate(base);
        let mut out = st.res(r)?;
        let sv = slot_val(st.st, out.as_slice());
        super::rel_bytes(&mut out);
        core::mem::forget(out);
        let sv = st.res(sv)?;
        return st.push_v(vals, sv);
    }
    let mut ev = 0usize;
    for j in 0..pcount.min(4) {
        if let Some(expr) = arg_expr(st, pstart, pcount, j) {
            if need_eval(bid, j, expr) || (matches!(bid, B_SUB | B_GSUB) && j == 2 && matches!(expr, Expr::Field(_))) { ev += 1; }
        }
    }
    let mut av = [Val::Uninit; 4];
    let base = vals.len().saturating_sub(ev);
    for (i, slot) in av.iter_mut().take(ev).enumerate() { *slot = vals[base + i]; }
    vals.truncate(base);
    let r = if bid >= B_INT { Ok(Val::Num(run_math(st.st, st.prog, bid, pcount, &av[..ev]))) }
        else { run_builtin(st, vals, bid, pstart, pcount, &av[..ev]) };
    for &v in &av[..ev] { st.st.drop_val(v); }
    let out = st.res(r)?;
    st.push_v(vals, out)
}

#[cfg(test)]
mod tests {
    use super::sincos_f64;

    #[test]
    fn sincos_large_args_match_oracle() -> Result<(), String> {
        // (x, sin, cos) from just-bash 3.6.0 (V8 Math.sin/cos), incl. review-413-r1 B1 values.
        let cases: &[(f64, f64, f64)] = &[
            (8389905.0, -0.7984704998945319, 0.602033936583459),
            (1e9, 0.5458434494486996, 0.8378871813639024),
            (1e12, -0.6112387023768895, 0.7914463018528903),
            (1e15, 0.8582727931702359, -0.5131937377869702),
            (9007199254740992.0, -0.848925964814655, -0.5285117844130887),
            (1e16, 0.7796880066069788, -0.6261681981330862),
            (1e18, -0.9929693207404051, 0.11837199021871073),
            (1e22, -0.8522008497671888, 0.523214785395139),
            (1e50, -0.48050014349375886, 0.8769946477045781),
            (1e300, -0.8178819121159085, -0.5753861119575491),
            (f64::MAX, 0.004961954789184062, -0.9999876894265599),
            (-1e12, 0.6112387023768895, 0.7914463018528903),
            (-1e300, 0.8178819121159085, -0.5753861119575491),
        ];
        for &(x, s, c) in cases {
            let (gs, gc) = (sincos_f64(x, false), sincos_f64(x, true));
            if !((gs - s).abs() < 1e-12 && gs.abs() <= 1.0) { return Err(format!("sin({x}) = {gs}")); }
            if !((gc - c).abs() < 1e-12 && gc.abs() <= 1.0) { return Err(format!("cos({x}) = {gc}")); }
        }
        if sincos_f64(0.0, false) != 0.0 || sincos_f64(0.0, false).is_sign_negative() { return Err("sin(0)".into()); }
        if !sincos_f64(-0.0, false).is_sign_negative() { return Err("sin(-0) sign".into()); }
        if sincos_f64(-0.0, true) != 1.0 { return Err("cos(-0)".into()); }
        if !sincos_f64(f64::NAN, false).is_nan() { return Err("sin(NaN)".into()); }
        if !sincos_f64(f64::INFINITY, true).is_nan() { return Err("cos(Inf)".into()); }
        if !sincos_f64(f64::NEG_INFINITY, false).is_nan() { return Err("sin(-Inf)".into()); }
        Ok(())
    }

    #[test]
    fn sincos_near_pi_multiple_relative() -> Result<(), String> {
        // Relative tolerance: results near a multiple of pi/2 are tiny, so an absolute
        // tolerance cannot detect cancellation (review-413-r2 B1a). Values from just-bash 3.6.0.
        let pi = core::f64::consts::PI;
        let cases: &[(bool, f64, f64)] = &[
            (true, 14461176.67027838, -1.6985038298986004e-18),
            (false, 28922353.34055676, 3.3970076597972008e-18),
            (false, 3587785776203.0, 3.5948402649069796e-13),
            (false, 8958937768937.0, -2.2019812105637777e-14),
            (false, 6134899525417045.0, 9.495905770584396e-17),
            (false, 2717817.0 * pi, 6.079734012674402e-16),
        ];
        for &(is_cos, x, want) in cases {
            let got = sincos_f64(x, is_cos);
            if !((got - want).abs() / want.abs() < 1e-6) { return Err(format!("rel sincos({x}) cos={is_cos} = {got} want {want}")); }
        }
        Ok(())
    }
}
