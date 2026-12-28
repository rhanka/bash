//! Execution engines for `kernel::regex`:
//! - Ordered Thompson NFA / PikeVM (`O(|haystack| * |insts|)`, zero backtracking).
//! - On-demand byte-capped lazy DFA (`<= max_dfa_cache_bytes`, flushing cleanly on cap)
//!   for capture-free ASCII scans.
//! - Fuel-charged bounded backtracker (`KVec<BtFrame>`, zero Rust recursion) for `\1`..`\9`.
//! - Match iteration (`EmptyAdvance`) and replacement formatting (`ReplaceStyle`).

use super::compiler::Inst;
use super::parser::{AssertKind, CharClass};
use super::{
    EmptyAdvance, MatchError, Prefilter, ReplaceFail, ReplaceMode, ReplaceStyle, Span,
    MAX_BACKREF_VISITED_STATES,
};
use crate::mem::{Budget, KBytes, KMap, KVec, MemError, MemResult, TryClone};

/// Sentinel base for raw invalid UTF-8 bytes so they never collide with valid Unicode scalars.
pub(crate) const RAW_BYTE_BASE: u32 = 0x11_0000;

/// Hard per-match step ceiling for the bounded backtracker (EVOL D12 / S9).
const MAX_BACKREF_STEPS: u64 = 4_000_000;

/// Decode one Unicode scalar at `pos`, or a single raw byte `(RAW_BYTE_BASE | b, 1)` on invalid UTF-8.
pub(crate) fn decode_scalar(input: &[u8], pos: usize) -> (u32, usize) {
    let b0 = input[pos];
    if b0 < 0x80 {
        return (b0 as u32, 1);
    }
    let rest = &input[pos..];
    let len = if b0 & 0xE0 == 0xC0 {
        2
    } else if b0 & 0xF0 == 0xE0 {
        3
    } else if b0 & 0xF8 == 0xF0 {
        4
    } else {
        return (RAW_BYTE_BASE | (b0 as u32), 1);
    };
    if rest.len() >= len {
        if let Ok(s) = core::str::from_utf8(&rest[..len]) {
            if let Some(c) = s.chars().next() {
                return (c as u32, len);
            }
        }
    }
    (RAW_BYTE_BASE | (b0 as u32), 1)
}

pub(crate) fn is_word_scalar(ch: u32) -> bool {
    matches!(ch, 0x30..=0x39 | 0x41..=0x5A | 0x5F | 0x61..=0x7A)
}

#[inline]
fn fold_char_lower(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

#[inline]
fn fold_char_upper(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_uppercase()
    } else {
        c.to_uppercase().next().unwrap_or(c)
    }
}

pub(crate) fn char_matches_icase(pat_ch: u32, hay_ch: u32) -> bool {
    if pat_ch == hay_ch {
        return true;
    }
    if pat_ch < 0x80 && hay_ch < 0x80 {
        return (pat_ch as u8).to_ascii_lowercase() == (hay_ch as u8).to_ascii_lowercase();
    }
    let (Some(p), Some(h)) = (char::from_u32(pat_ch), char::from_u32(hay_ch)) else {
        return false;
    };
    fold_char_lower(p) == fold_char_lower(h) || fold_char_upper(p) == fold_char_upper(h)
}

fn class_contains_scalar(class: &CharClass, ch: u32) -> bool {
    let mut hit = ranges_contain(class.ranges.as_slice(), ch);
    if !hit && class.icase {
        if ch < 0x80 {
            let b = ch as u8;
            let alt = if b.is_ascii_lowercase() {
                b.to_ascii_uppercase() as u32
            } else if b.is_ascii_uppercase() {
                b.to_ascii_lowercase() as u32
            } else {
                ch
            };
            if alt != ch {
                hit = ranges_contain(class.ranges.as_slice(), alt);
            }
        } else if let Some(c) = char::from_u32(ch) {
            let lo = fold_char_lower(c) as u32;
            let hi = fold_char_upper(c) as u32;
            hit = (lo != ch && ranges_contain(class.ranges.as_slice(), lo))
                || (hi != ch && ranges_contain(class.ranges.as_slice(), hi));
        }
    }
    if class.neg { !hit } else { hit }
}

fn ranges_contain(ranges: &[(u32, u32)], ch: u32) -> bool {
    for &(lo, hi) in ranges {
        if ch >= lo && ch <= hi {
            return true;
        }
    }
    false
}

/// 2-bit boundary class for assertions.
const CLS_EDGE: u8 = 0; // StartOfText (for prev) or EndOfText (for next)
const CLS_NL: u8 = 1; // '\n'
const CLS_WORD: u8 = 2; // [A-Za-z0-9_]
const CLS_OTHER: u8 = 3; // any other scalar/byte

#[inline]
fn byte_class(b: u8) -> u8 {
    if b == b'\n' {
        CLS_NL
    } else if b.is_ascii_alphanumeric() || b == b'_' {
        CLS_WORD
    } else {
        CLS_OTHER
    }
}

#[inline]
fn scalar_class(ch: u32) -> u8 {
    if ch == b'\n' as u32 {
        CLS_NL
    } else if is_word_scalar(ch) {
        CLS_WORD
    } else {
        CLS_OTHER
    }
}

#[inline]
fn check_assert(kind: AssertKind, prev_cls: u8, next_cls: u8) -> bool {
    match kind {
        AssertKind::StartText => prev_cls == CLS_EDGE,
        AssertKind::EndText => next_cls == CLS_EDGE,
        AssertKind::StartLine => prev_cls == CLS_EDGE || prev_cls == CLS_NL,
        AssertKind::EndLine => next_cls == CLS_EDGE || next_cls == CLS_NL,
        AssertKind::WordBound => (prev_cls == CLS_WORD) != (next_cls == CLS_WORD),
        AssertKind::NotWordBound => (prev_cls == CLS_WORD) == (next_cls == CLS_WORD),
        AssertKind::WordStart => prev_cls != CLS_WORD && next_cls == CLS_WORD,
        AssertKind::WordEnd => prev_cls == CLS_WORD && next_cls != CLS_WORD,
        AssertKind::PrevNotWord => prev_cls != CLS_WORD,
        AssertKind::NextNotWord => next_cls != CLS_WORD,
    }
}

fn prev_class_at(haystack: &[u8], pos: usize) -> u8 {
    if pos == 0 {
        CLS_EDGE
    } else {
        // UTF-8 continuation bytes are >= 0x80 so checking the previous byte is exact
        // for `\n` (0x0A) and ASCII word bytes (`[A-Za-z0-9_]`).
        byte_class(haystack[pos - 1])
    }
}

fn next_class_at(haystack: &[u8], pos: usize) -> u8 {
    if pos >= haystack.len() {
        CLS_EDGE
    } else {
        byte_class(haystack[pos])
    }
}

/// Appends `bytes` unless the logical result would exceed `max` (`BR13-EX1`).
fn push_span(out: &mut KVec<u8>, bytes: &[u8], max: usize) -> Result<(), ReplaceFail> {
    // Each byte buffer is at most isize::MAX long, so the sum fits in usize.
    if out.len() + bytes.len() > max {
        return Err(ReplaceFail::TooLarge);
    }
    out.try_extend_from_slice(bytes)?;
    Ok(())
}

fn should_replace(mode: ReplaceMode, match_num: usize) -> bool {
    match mode {
        ReplaceMode::All => true,
        ReplaceMode::First => match_num == 1,
        ReplaceMode::Nth(k) => match_num == k,
        ReplaceMode::From(k) => match_num >= k,
    }
}

fn find_bytes(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    let Some((&first, suffix)) = needle.split_first() else { return Some(start) };
    let candidate_count = haystack.len().checked_sub(needle.len())?.checked_sub(start)? + 1;
    let mut offset = start;
    let mut tail = haystack.get(start..)?;
    for _ in 0..candidate_count {
        let (&byte, rest) = tail.split_first()?;
        if byte == first && rest.starts_with(suffix) {
            return Some(offset);
        }
        offset += 1;
        tail = rest;
    }
    None
}

// ---------------------------------------------------------------------------
// Byte-capped Lazy DFA (ASCII fast path for capture-free `is_match`)

const DFA_UNCOMPUTED: u32 = u32::MAX;
const DFA_DEAD: u32 = u32::MAX - 1;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct DfaKey {
    prev_cls: u8,
    pcs: KVec<u32>,
}

struct DfaState {
    prev_cls: u8,
    pcs: KVec<u32>,
    /// Bit `nc` (0..4) is set iff epsilon-closure with `(prev_cls, nc)` reaches `Inst::Match`.
    match_mask: u8,
    trans: [u32; 128],
}

pub(crate) struct DfaCache {
    states: KVec<DfaState>,
    index: KMap<DfaKey, u32>,
    cached_bytes: usize,
    max_bytes: usize,
    generation: u64,
    budget: Budget,
}

impl DfaCache {
    pub(crate) fn new_in(max_bytes: usize, b: &Budget) -> Self {
        Self {
            states: KVec::new_in(b),
            index: KMap::new_in(b),
            cached_bytes: 0,
            max_bytes,
            generation: 0,
            budget: b.clone(),
        }
    }

    pub(crate) fn cached_bytes(&self) -> usize {
        self.cached_bytes
    }

    fn clear(&mut self) {
        self.states.clear();
        self.index.clear();
        self.cached_bytes = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    fn state_footprint(pcs_len: usize) -> usize {
        core::mem::size_of::<DfaState>() + pcs_len * 2 * core::mem::size_of::<u32>() + 64
    }

    /// Inserts or looks up a DFA state. Returns `Ok(None)` if a single state cannot fit in `max_bytes`.
    fn intern(
        &mut self,
        prev_cls: u8,
        pcs: KVec<u32>,
        insts: &[Inst],
        scratch_b: &Budget,
    ) -> MemResult<Option<u32>> {
        let key = DfaKey { prev_cls, pcs };
        if let Some(&id) = self.index.get(&key) {
            return Ok(Some(id));
        }
        let cost = Self::state_footprint(key.pcs.len());
        if cost > self.max_bytes {
            return Ok(None);
        }
        if self.cached_bytes.saturating_add(cost) > self.max_bytes {
            self.clear();
        }
        // Compute match_mask across all 4 possible next_cls values.
        let mut match_mask = 0u8;
        let mut seen = KVec::with_capacity_in(insts.len(), scratch_b)?;
        for _ in 0..insts.len() {
            seen.try_push(0u8)?;
        }
        let mut stack = KVec::new_in(scratch_b);
        for nc in 0..4u8 {
            let tag = nc + 1;
            stack.clear();
            for &pc in key.pcs.as_slice() {
                stack.try_push(pc)?;
            }
            while let Some(pc) = stack.pop() {
                let idx = pc as usize;
                if seen.as_slice()[idx] == tag {
                    continue;
                }
                seen.as_mut_slice()[idx] = tag;
                match insts[idx] {
                    Inst::Match => {
                        match_mask |= 1 << nc;
                        break;
                    }
                    Inst::Jump(t) => stack.try_push(t)?,
                    Inst::Save(_) | Inst::Keep => stack.try_push(pc + 1)?,
                    Inst::Split(a, b_pc) => {
                        stack.try_push(b_pc)?;
                        stack.try_push(a)?;
                    }
                    Inst::Assert(kind) => {
                        if check_assert(kind, prev_cls, nc) {
                            stack.try_push(pc + 1)?;
                        }
                    }
                    _ => {}
                }
            }
        }

        let id = self.states.len() as u32;
        let mut pcs_copy = KVec::with_capacity_in(key.pcs.len(), &self.budget)?;
        pcs_copy.try_extend_from_slice(key.pcs.as_slice())?;
        let state = DfaState {
            prev_cls,
            pcs: pcs_copy,
            match_mask,
            trans: [DFA_UNCOMPUTED; 128],
        };
        let mut key_copy_pcs = KVec::with_capacity_in(key.pcs.len(), &self.budget)?;
        key_copy_pcs.try_extend_from_slice(key.pcs.as_slice())?;
        let key_copy = DfaKey {
            prev_cls,
            pcs: key_copy_pcs,
        };
        self.states.try_push(state)?;
        self.index.try_insert(key_copy, id)?;
        self.cached_bytes = self.cached_bytes.saturating_add(cost);
        Ok(Some(id))
    }
}

// ---------------------------------------------------------------------------
// Execution context

pub(crate) struct ExecCtx<'a> {
    pub insts: &'a [Inst],
    pub classes: &'a [CharClass],
    pub names: &'a [(KBytes, u32)],
    pub prefilter: Prefilter<'a>,
    pub groups: u32,
    pub has_backrefs: bool,
    pub haystack: &'a [u8],
    pub dfa: &'a mut DfaCache,
    pub b: &'a Budget,
    pub work: &'a mut dyn FnMut(u64) -> Result<(), ()>,
}

struct PikeThread {
    pc: u32,
    start: usize,
    keep: Option<usize>,
    slots: KVec<Option<usize>>,
}

struct MatchSlots {
    raw_start: usize,
    reported_start: usize,
    end: usize,
    slots: KVec<Option<usize>>,
}

pub(crate) struct PikeSearch {
    pos: usize,
    seen: KVec<u32>,
    generation: u32,
    curr: KVec<PikeThread>,
    next: KVec<PikeThread>,
    best: Option<MatchSlots>,
    work_steps: u64,
}

impl PikeSearch {
    pub(crate) fn new(pos: usize, insts: usize, budget: &Budget) -> MemResult<Self> {
        let mut seen = KVec::new_in(budget);
        seen.try_resize(insts, 0)?;
        Ok(Self {
            pos, seen, generation: 0, curr: KVec::new_in(budget), next: KVec::new_in(budget),
            best: None, work_steps: 0,
        })
    }
}

impl<'a> ExecCtx<'a> {
    fn charge(&mut self, units: u64) -> Result<(), MatchError> {
        if units == 0 {
            return Ok(());
        }
        (self.work)(units).map_err(|()| MatchError::FuelExhausted)
    }

    pub(crate) fn is_match(&mut self) -> Result<bool, MatchError> {
        self.charge(1)?;
        if self.has_backrefs {
            return Ok(self.backref_search(0)?.is_some());
        }
        if self.prefilter_at(0).is_none() {
            return Ok(false);
        }
        // Try lazy DFA for ASCII haystacks.
        if let Some(res) = self.dfa_is_match(0)? {
            return Ok(res);
        }
        Ok(self.pikevm_search(0, false)?.is_some())
    }

    #[cfg(test)]
    pub(crate) fn is_match_pikevm_only(&mut self) -> Result<bool, MatchError> {
        self.charge(1)?;
        Ok(self.pikevm_search(0, false)?.is_some())
    }

    #[cfg(test)]
    pub(crate) fn is_match_dfa_only(&mut self) -> Result<Option<bool>, MatchError> {
        self.charge(1)?;
        self.dfa_is_match(0)
    }

    pub(crate) fn find_at(&mut self, at: usize) -> Result<Option<Span>, MatchError> {
        Ok(self.match_full_at(at, false)?.map(|m| Span {
            start: m.reported_start,
            end: m.end,
        }))
    }

    pub(crate) fn captures_at(&mut self, at: usize) -> Result<Option<KVec<Option<Span>>>, MatchError> {
        let m = self.match_full_at(at, true)?;
        self.capture_slots(m)
    }

    #[inline]
    fn capture_slots(&self, m: Option<MatchSlots>) -> Result<Option<KVec<Option<Span>>>, MatchError> {
        let Some(m) = m else { return Ok(None) };
        let count = (self.groups as usize) + 1;
        let mut out = KVec::with_capacity_in(count, self.b)?;
        out.try_push(Some(Span {
            start: m.reported_start,
            end: m.end,
        }))?;
        for g in 1..count {
            out.try_push(self.group_span(&m, g))?;
        }
        Ok(Some(out))
    }

    pub(crate) fn find_all(&mut self, policy: EmptyAdvance) -> Result<KVec<Span>, MatchError> {
        let mut out = KVec::new_in(self.b);
        let mut pos = 0usize;
        let mut last_nonempty = false;
        while let Some(m) = self.next_match(&mut pos, &mut last_nonempty, policy, false)? {
            out.try_push(Span {
                start: m.reported_start,
                end: m.end,
            })?;
        }
        Ok(out)
    }

    pub(crate) fn replace_all(
        &mut self,
        replacement: &[u8],
        style: ReplaceStyle,
        nth: Option<usize>,
        policy: EmptyAdvance,
    ) -> Result<(KVec<u8>, bool), MatchError> {
        let mode = match nth {
            None => ReplaceMode::All,
            Some(k) => ReplaceMode::Nth(k),
        };
        let mut out = KVec::new_in(self.b);
        let copy_from = match self.replace_with(&mut out, replacement, style, mode, policy, usize::MAX, false) {
            Ok(pos) => pos,
            Err(ReplaceFail::Match(err)) => return Err(err),
            Err(ReplaceFail::TooLarge) => return Err(MatchError::Mem(MemError::Ceiling)),
        };
        let tail = self.haystack.get(copy_from.unwrap_or(0)..).unwrap_or(b"");
        out.try_extend_from_slice(tail).map_err(MatchError::Mem)?;
        Ok((out, copy_from.is_some()))
    }

    /// The bounded `sed` form (`BR13-EX1`), with `max` on the logical result and `\0`
    /// expanding to the whole match instead of a literal `0`.
    pub(crate) fn replace_sed(
        &mut self,
        replacement: &[u8],
        mode: ReplaceMode,
        policy: EmptyAdvance,
        max: u64,
    ) -> Result<Option<KVec<u8>>, ReplaceFail> {
        let max = usize::try_from(max).unwrap_or(usize::MAX);
        let mut out = KVec::new_in(self.b);
        let copy_from = match self.prefilter {
            Prefilter::Exact(lit)
                if mode != ReplaceMode::Nth(0)
                    && self.is_sed_literal(lit)
                    && !replacement.iter().any(|&byte| matches!(byte, b'\\' | b'&')) =>
            {
                self.replace_sed_literal(&mut out, lit, replacement, mode, max)?
            }
            _ => self.replace_with(&mut out, replacement, ReplaceStyle::Sed, mode, policy, max, true)?,
        };
        if let Some(pos) = copy_from {
            push_span(&mut out, self.haystack.get(pos..).unwrap_or(b""), max)?;
            Ok(Some(out))
        } else if self.haystack.len() > max {
            Err(ReplaceFail::TooLarge)
        } else {
            Ok(None)
        }
    }

    fn is_sed_literal(&self, lit: &[u8]) -> bool {
        let [chars @ .., Inst::Match] = self.insts else { return false };
        if self.groups != 0 || self.has_backrefs || lit.is_empty() || chars.len() != lit.len() {
            return false;
        }
        // The exact prefilter can be a prefix. Require one ASCII byte per instruction.
        for (i, &byte) in lit.iter().enumerate() {
            if !byte.is_ascii()
                || !matches!(chars.get(i), Some(Inst::Char { ch, icase: false }) if *ch == u32::from(byte))
            {
                return false;
            }
        }
        true
    }

    fn replace_sed_literal(
        &mut self,
        out: &mut KVec<u8>,
        lit: &[u8],
        replacement: &[u8],
        mode: ReplaceMode,
        max: usize,
    ) -> Result<Option<usize>, ReplaceFail> {
        let mut pos = 0;
        let mut copy_from = 0;
        let mut match_num = 0;
        loop {
            self.charge(1)?;
            let Some(start) = find_bytes(self.haystack, pos, lit) else { break };
            // Account for consuming long literals in addition to the search charge.
            self.charge((lit.len() as u64) / 32)?;
            pos = start + lit.len();
            match_num += 1;
            if should_replace(mode, match_num) {
                push_span(out, self.haystack.get(copy_from..start).unwrap_or(b""), max)?;
                push_span(out, replacement, max)?;
                copy_from = pos;
                if matches!(mode, ReplaceMode::Nth(_)) {
                    break;
                }
            }
        }
        // A nonempty literal always ends after byte zero.
        Ok((copy_from != 0).then_some(copy_from))
    }

    fn replace_with(
        &mut self,
        out: &mut KVec<u8>,
        replacement: &[u8],
        style: ReplaceStyle,
        mode: ReplaceMode,
        policy: EmptyAdvance,
        max: usize,
        sed_zero: bool,
    ) -> Result<Option<usize>, ReplaceFail> {
        if mode == ReplaceMode::Nth(0) {
            return Ok(None);
        }
        let need_caps = !matches!(style, ReplaceStyle::Literal);
        let mut copy_from = None;
        let mut pos = 0usize;
        let mut match_num = 0usize;
        let mut last_nonempty = false;

        while let Some(m) = self.next_match(&mut pos, &mut last_nonempty, policy, need_caps)? {
            match_num += 1;
            if should_replace(mode, match_num) {
                let head = copy_from.unwrap_or(0).min(m.reported_start);
                push_span(out, self.haystack.get(head..m.reported_start).unwrap_or(b""), max)?;
                self.expand_replacement(out, replacement, style, &m, max, sed_zero)?;
                copy_from = Some(m.end);
                if matches!(mode, ReplaceMode::Nth(_)) {
                    break;
                }
            }
        }
        Ok(copy_from)
    }

    fn next_match(
        &mut self,
        pos: &mut usize,
        last_nonempty: &mut bool,
        policy: EmptyAdvance,
        need_caps: bool,
    ) -> Result<Option<MatchSlots>, MatchError> {
        while *pos <= self.haystack.len() {
            let Some(m) = self.match_full_at(*pos, need_caps)? else { break };
            let empty = m.end == m.raw_start;
            let skip = *last_nonempty && empty && m.end == *pos
                && (policy == EmptyAdvance::PosixSed
                    || (policy == EmptyAdvance::ShellExpansion && *pos == self.haystack.len()));
            *last_nonempty = !empty;
            *pos = if !empty {
                m.end
            } else if m.end < self.haystack.len() {
                m.end + decode_scalar(self.haystack, m.end).1
            } else {
                self.haystack.len() + 1
            };
            if !skip {
                return Ok(Some(m));
            }
        }
        Ok(None)
    }

    fn match_full_at(&mut self, at: usize, need_caps: bool) -> Result<Option<MatchSlots>, MatchError> {
        self.charge(1)?;
        if at > self.haystack.len() {
            return Ok(None);
        }
        if self.has_backrefs {
            return self.backref_search(at);
        }
        let Some(search_start) = self.prefilter_at(at) else { return Ok(None) };
        if let Some(false) = self.dfa_is_match(search_start)? {
            return Ok(None);
        }
        self.pikevm_search(search_start, need_caps)
    }

    fn prefilter_at(&self, at: usize) -> Option<usize> {
        match self.prefilter {
            Prefilter::Exact(lit) => find_bytes(self.haystack, at, lit),
            Prefilter::Substring(lit) => find_bytes(self.haystack, at, lit).map(|_| at),
            Prefilter::None => Some(at),
        }
    }

    fn expand_replacement(
        &self,
        out: &mut KVec<u8>,
        mut replacement: &[u8],
        style: ReplaceStyle,
        m: &MatchSlots,
        max: usize,
        sed_zero: bool,
    ) -> Result<(), ReplaceFail> {
        if style == ReplaceStyle::Literal {
            return push_span(out, replacement, max);
        }
        let sed = style == ReplaceStyle::Sed;
        let escape = if sed { b'\\' } else { b'$' };
        let whole = self.haystack.get(m.reported_start..m.end).unwrap_or(b"");
        while let Some((&first, tail)) = replacement.split_first() {
            replacement = tail;
            let mut byte = first;
            let mut span = core::slice::from_ref(&byte);
            if sed && first == b'&' {
                span = whole;
            } else if first == escape {
                if let Some((&next, rest)) = tail.split_first() {
                    match next {
                        b'1'..=b'9' => {
                            span = self.group_slice(m, (next - b'0') as usize);
                            replacement = rest;
                        }
                        b'0' if sed && sed_zero => {
                            span = whole;
                            replacement = rest;
                        }
                        b'&' if !sed => {
                            span = whole;
                            replacement = rest;
                        }
                        b'$' if !sed => replacement = rest,
                        b'{' if !sed => {
                            if let Some(end) = rest.iter().position(|&x| x == b'}') {
                                let (name, close) = rest.split_at(end);
                                span = match self.names.iter().find(|(n, _)| n.as_slice() == name) {
                                    Some((_, idx)) => self.group_slice(m, *idx as usize),
                                    None => b"",
                                };
                                replacement = close.get(1..).unwrap_or(b"");
                            }
                        }
                        _ if sed => {
                            byte = match next {
                                b'n' => b'\n',
                                b't' => b'\t',
                                b'r' => b'\r',
                                other => other,
                            };
                            span = core::slice::from_ref(&byte);
                            replacement = rest;
                        }
                        _ => {}
                    }
                }
            }
            push_span(out, span, max)?;
        }
        Ok(())
    }

    fn group_slice(&self, m: &MatchSlots, g: usize) -> &[u8] {
        self.group_span(m, g)
            .and_then(|span| self.haystack.get(span.start..span.end))
            .unwrap_or(b"")
    }

    fn group_span(&self, m: &MatchSlots, g: usize) -> Option<Span> {
        let [Some(start), Some(end)] = *m.slots.as_slice().get(g * 2..)?.first_chunk()? else { return None };
        if start <= end && end <= self.haystack.len() {
            Some(Span { start, end })
        } else {
            None
        }
    }

    // -----------------------------------------------------------------------
    // Byte-capped Lazy DFA (`is_match` on ASCII slices)

    fn dfa_is_match(&mut self, start_at: usize) -> Result<Option<bool>, MatchError> {
        if self.has_backrefs || !self.haystack[start_at..].is_ascii() {
            return Ok(None);
        }
        let init_prev = prev_class_at(self.haystack, start_at);
        let mut init_pcs = KVec::with_capacity_in(1, self.b)?;
        init_pcs.try_push(0u32)?;
        let Some(mut state_id) = self.dfa.intern(init_prev, init_pcs, self.insts, self.b)? else {
            return Ok(None);
        };

        let mut pos = start_at;
        let mut byte_steps = 0u64;
        let mut seen = KVec::with_capacity_in(self.insts.len(), self.b)?;
        for _ in 0..self.insts.len() {
            seen.try_push(0u32)?;
        }
        let mut gen_counter = 0u32;
        let mut eps_stack = KVec::new_in(self.b);

        loop {
            let next_cls = next_class_at(self.haystack, pos);
            if (self.dfa.states.as_slice()[state_id as usize].match_mask & (1 << next_cls)) != 0 {
                return Ok(Some(true));
            }
            if pos >= self.haystack.len() {
                return Ok(Some(false));
            }
            let b = self.haystack[pos];
            byte_steps += 1;
            if byte_steps & 255 == 0 {
                self.charge(1)?;
            }

            let cached = self.dfa.states.as_slice()[state_id as usize].trans[b as usize];
            if cached != DFA_UNCOMPUTED {
                if cached == DFA_DEAD {
                    return Ok(Some(false));
                }
                state_id = cached;
                pos += 1;
                continue;
            }

            // Compute transition for `(state_id, b)`.
            let cur_prev = self.dfa.states.as_slice()[state_id as usize].prev_cls;
            let nc = byte_class(b);
            gen_counter = gen_counter.wrapping_add(1);
            if gen_counter == 0 {
                for x in seen.as_mut_slice() {
                    *x = 0;
                }
                gen_counter = 1;
            }
            eps_stack.clear();
            for &pc in self.dfa.states.as_slice()[state_id as usize].pcs.as_slice() {
                eps_stack.try_push(pc)?;
            }
            let mut next_pcs = KVec::new_in(self.b);
            // Always keep unanchored start PC 0 in the next state so matches can begin at `pos + 1`.
            next_pcs.try_push(0u32)?;

            let ch = b as u32;
            while let Some(pc) = eps_stack.pop() {
                let idx = pc as usize;
                if seen.as_slice()[idx] == gen_counter {
                    continue;
                }
                seen.as_mut_slice()[idx] = gen_counter;
                match self.insts[idx] {
                    Inst::Char { ch: pat_ch, icase } => {
                        let matched = if icase {
                            char_matches_icase(pat_ch, ch)
                        } else {
                            pat_ch == ch
                        };
                        if matched {
                            next_pcs.try_push(pc + 1)?;
                        }
                    }
                    Inst::Dot { dot_all } => {
                        if dot_all || b != b'\n' {
                            next_pcs.try_push(pc + 1)?;
                        }
                    }
                    Inst::Class(cid) => {
                        if class_contains_scalar(&self.classes[cid as usize], ch) {
                            next_pcs.try_push(pc + 1)?;
                        }
                    }
                    Inst::Assert(kind) => {
                        if check_assert(kind, cur_prev, nc) {
                            eps_stack.try_push(pc + 1)?;
                        }
                    }
                    Inst::Jump(t) => eps_stack.try_push(t)?,
                    Inst::Split(a, b_pc) => {
                        eps_stack.try_push(b_pc)?;
                        eps_stack.try_push(a)?;
                    }
                    Inst::Save(_) | Inst::Keep => eps_stack.try_push(pc + 1)?,
                    Inst::Match | Inst::Backref { .. } => {}
                }
            }

            // Sort and deduplicate `next_pcs`.
            next_pcs.as_mut_slice().sort_unstable();
            dedup_u32(&mut next_pcs);

            let gen_before = self.dfa.generation;
            let Some(target_id) = self.dfa.intern(nc, next_pcs, self.insts, self.b)? else {
                return Ok(None);
            };
            // Only write back the transition if `intern` did not flush the cache.
            if self.dfa.generation == gen_before && (state_id as usize) < self.dfa.states.len() {
                self.dfa.states.as_mut_slice()[state_id as usize].trans[b as usize] = target_id;
            }
            state_id = target_id;
            pos += 1;
        }
    }

    // -----------------------------------------------------------------------
    // Ordered Thompson NFA / PikeVM (`O(|haystack| * |insts|)`)

    fn pikevm_search(
        &mut self,
        start_at: usize,
        track_caps: bool,
    ) -> Result<Option<MatchSlots>, MatchError> {
        let mut search = PikeSearch::new(start_at, self.insts.len(), self.b)?;
        self.pikevm_window(&mut search, track_caps, usize::MAX)?;
        Ok(search.best)
    }

    pub(crate) fn is_match_window(
        &mut self, search: &mut PikeSearch, bytes: usize,
    ) -> Result<Option<bool>, MatchError> {
        let end = search.pos.saturating_add(bytes);
        let done = self.pikevm_window(search, false, end)?;
        Ok(if search.best.is_some() { Some(true) } else { done.then_some(false) })
    }

    pub(super) fn captures_window(
        &mut self, search: &mut PikeSearch, bytes: usize,
    ) -> Result<core::task::Poll<Option<super::Captures>>, MatchError> {
        let end = search.pos.saturating_add(bytes);
        if !self.pikevm_window(search, true, end)? {
            return Ok(core::task::Poll::Pending);
        }
        let slots = self.capture_slots(search.best.take())?;
        Ok(core::task::Poll::Ready(slots.map(|slots| super::Captures { slots })))
    }

    fn pikevm_window(
        &mut self, search: &mut PikeSearch, track_caps: bool, end: usize,
    ) -> Result<bool, MatchError> {
        let num_slots = if track_caps {
            ((self.groups as usize) + 1) * 2
        } else {
            0
        };
        let PikeSearch { pos, seen, generation, curr, next, best, work_steps } = search;
        while *pos < end {
            let at = *pos;
            let prev_cls = prev_class_at(self.haystack, at);
            let next_cls = next_class_at(self.haystack, at);

            // Spawn unanchored start thread at lowest priority if no match has been found yet.
            if best.is_none() {
                let mut slots = KVec::with_capacity_in(num_slots, self.b)?;
                for _ in 0..num_slots {
                    slots.try_push(None)?;
                }
                curr.try_push(PikeThread {
                    pc: 0,
                    start: at,
                    keep: None,
                    slots,
                })?;
            }

            if curr.is_empty() {
                return Ok(true);
            }

            *generation = generation.wrapping_add(1);
            if *generation == 0 {
                for x in seen.as_mut_slice() {
                    *x = 0;
                }
                *generation = 1;
            }

            // Expand epsilon closures in strict priority order.
            let mut active: KVec<PikeThread> = KVec::new_in(self.b);
            let mut matched_here = false;
            let mut i = 0;
            while i < curr.len() {
                let th = core::mem::replace(
                    &mut curr.as_mut_slice()[i],
                    PikeThread {
                        pc: 0,
                        start: 0,
                        keep: None,
                        slots: KVec::new_in(self.b),
                    },
                );
                i += 1;
                if self.pike_add(
                    th,
                    at,
                    prev_cls,
                    next_cls,
                    track_caps,
                    seen,
                    *generation,
                    &mut active,
                    best,
                    work_steps,
                )? {
                    matched_here = true;
                    break;
                }
            }
            curr.clear();

            if at >= self.haystack.len() || (matched_here && active.is_empty()) {
                return Ok(true);
            }

            let (ch, step_len) = decode_scalar(self.haystack, at);
            next.clear();
            for j in 0..active.len() {
                *work_steps += 1;
                if *work_steps & 63 == 0 {
                    self.charge(1)?;
                }
                let th = core::mem::replace(
                    &mut active.as_mut_slice()[j],
                    PikeThread {
                        pc: 0,
                        start: 0,
                        keep: None,
                        slots: KVec::new_in(self.b),
                    },
                );
                let matched = match self.insts[th.pc as usize] {
                    Inst::Char { ch: pat_ch, icase } => {
                        if icase {
                            char_matches_icase(pat_ch, ch)
                        } else {
                            pat_ch == ch
                        }
                    }
                    Inst::Dot { dot_all } => dot_all || ch != (b'\n' as u32),
                    Inst::Class(cid) => class_contains_scalar(&self.classes[cid as usize], ch),
                    _ => false,
                };
                if matched {
                    next.try_push(PikeThread {
                        pc: th.pc + 1,
                        start: th.start,
                        keep: th.keep,
                        slots: th.slots,
                    })?;
                }
            }

            core::mem::swap(curr, next);
            *pos += step_len;
        }

        Ok(false)
    }

    #[allow(clippy::too_many_arguments)]
    fn pike_add(
        &mut self,
        initial: PikeThread,
        pos: usize,
        prev_cls: u8,
        next_cls: u8,
        track_caps: bool,
        seen: &mut KVec<u32>,
        gen_counter: u32,
        active: &mut KVec<PikeThread>,
        best: &mut Option<MatchSlots>,
        work_steps: &mut u64,
    ) -> Result<bool, MatchError> {
        // Explicit stack to avoid Rust call recursion on deeply nested groups/alternations.
        let mut stack: KVec<PikeThread> = KVec::new_in(self.b);
        stack.try_push(initial)?;

        while let Some(mut th) = stack.pop() {
            *work_steps += 1;
            if (*work_steps & 63) == 0 {
                self.charge(1)?;
            }
            let idx = th.pc as usize;
            if seen.as_slice()[idx] == gen_counter {
                continue;
            }
            seen.as_mut_slice()[idx] = gen_counter;

            match self.insts[idx] {
                Inst::Match => {
                    let reported_start = th.keep.unwrap_or(th.start);
                    *best = Some(MatchSlots {
                        raw_start: th.start,
                        reported_start,
                        end: pos,
                        slots: th.slots,
                    });
                    return Ok(true);
                }
                Inst::Jump(target) => {
                    th.pc = target;
                    stack.try_push(th)?;
                }
                Inst::Split(a, b_pc) => {
                    // Push lower-priority branch `b_pc` first so `a` pops first.
                    let slots_b = th.slots.try_clone()?;
                    stack.try_push(PikeThread {
                        pc: b_pc,
                        start: th.start,
                        keep: th.keep,
                        slots: slots_b,
                    })?;
                    th.pc = a;
                    stack.try_push(th)?;
                }
                Inst::Save(slot) => {
                    if track_caps && (slot as usize) < th.slots.len() {
                        th.slots.as_mut_slice()[slot as usize] = Some(pos);
                    }
                    th.pc += 1;
                    stack.try_push(th)?;
                }
                Inst::Keep => {
                    th.keep = Some(pos);
                    th.pc += 1;
                    stack.try_push(th)?;
                }
                Inst::Assert(kind) => {
                    if check_assert(kind, prev_cls, next_cls) {
                        th.pc += 1;
                        stack.try_push(th)?;
                    }
                }
                Inst::Char { .. } | Inst::Dot { .. } | Inst::Class(_) => {
                    active.try_push(th)?;
                }
                Inst::Backref { .. } => {}
            }
        }
        Ok(false)
    }

    // -----------------------------------------------------------------------
    // Fuel-charged bounded backtracker (only for `has_backrefs == true`)

    fn backref_search(&mut self, start_at: usize) -> Result<Option<MatchSlots>, MatchError> {
        let mut steps = 0u64;
        let mut pos = start_at;
        while pos <= self.haystack.len() {
            if let Some(m) = self.backref_at(pos, &mut steps)? {
                return Ok(Some(m));
            }
            if pos >= self.haystack.len() {
                break;
            }
            let (_, step) = decode_scalar(self.haystack, pos);
            pos += step;
        }
        Ok(None)
    }

    fn backref_at(
        &mut self,
        start_pos: usize,
        steps: &mut u64,
    ) -> Result<Option<MatchSlots>, MatchError> {
        enum BtOp {
            Eval {
                pc: u32,
                pos: usize,
            },
            RestoreSlot {
                slot: usize,
                prev: Option<usize>,
                prev_cap_id: u32,
            },
            RestoreKeep {
                prev: Option<usize>,
            },
        }

        let num_slots = ((self.groups as usize) + 1) * 2;
        let mut slots: KVec<Option<usize>> = KVec::with_capacity_in(num_slots, self.b)?;
        for _ in 0..num_slots {
            slots.try_push(None)?;
        }
        let mut keep: Option<usize> = None;

        // Intern active capture slot slices (`slots[2..]`) so `visited` keys on `(cap_id, pc, pos)`
        // and stays invariant when `Save` writes an unchanged value or `RestoreSlot` restores a prior state.
        let mut cap_intern: KMap<KVec<Option<usize>>, u32> = KMap::new_in(self.b);
        let mut init_key: KVec<Option<usize>> =
            KVec::with_capacity_in(num_slots.saturating_sub(2), self.b)?;
        init_key.try_extend_from_slice(&slots.as_slice()[2..])?;
        cap_intern.try_insert(init_key, 0u32)?;
        let mut next_cap_id = 1u32;
        let mut cap_id = 0u32;

        // Bounded visited table keyed by `(cap_id, pc, pos)`, capped at MAX_BACKREF_VISITED_STATES.
        let mut visited: KMap<(u32, u32, usize), ()> = KMap::new_in(self.b);
        let mut visited_count = 0usize;

        let mut stack: KVec<BtOp> = KVec::new_in(self.b);
        stack.try_push(BtOp::Eval {
            pc: 0,
            pos: start_pos,
        })?;

        while let Some(op) = stack.pop() {
            match op {
                BtOp::RestoreSlot {
                    slot,
                    prev,
                    prev_cap_id,
                } => {
                    slots.as_mut_slice()[slot] = prev;
                    cap_id = prev_cap_id;
                    continue;
                }
                BtOp::RestoreKeep { prev } => {
                    keep = prev;
                    continue;
                }
                BtOp::Eval { pc, pos } => {
                    *steps += 1;
                    if *steps > MAX_BACKREF_STEPS {
                        return Err(MatchError::BacktrackLimitExceeded);
                    }
                    if (*steps & 15) == 0 {
                        self.charge(1)?;
                    }
                    let key = (cap_id, pc, pos);
                    if visited.get(&key).is_some() {
                        continue;
                    }
                    if visited_count < MAX_BACKREF_VISITED_STATES {
                        visited.try_insert(key, ())?;
                        visited_count += 1;
                    }

                    match self.insts[pc as usize] {
                        Inst::Match => {
                            return Ok(Some(MatchSlots {
                                raw_start: start_pos,
                                reported_start: keep.unwrap_or(start_pos),
                                end: pos,
                                slots,
                            }));
                        }
                        Inst::Jump(t) => {
                            stack.try_push(BtOp::Eval { pc: t, pos })?;
                        }
                        Inst::Split(a, b_pc) => {
                            stack.try_push(BtOp::Eval { pc: b_pc, pos })?;
                            stack.try_push(BtOp::Eval { pc: a, pos })?;
                        }
                        Inst::Save(slot_u32) => {
                            let slot = slot_u32 as usize;
                            if slot >= 2 && slot < slots.len() {
                                let prev = slots.as_slice()[slot];
                                let next_val = Some(pos);
                                if prev != next_val {
                                    let prev_cap_id = cap_id;
                                    slots.as_mut_slice()[slot] = next_val;
                                    let active_slice = &slots.as_slice()[2..];
                                    cap_id = if let Some(&existing) = cap_intern.get(active_slice) {
                                        existing
                                    } else {
                                        let id = next_cap_id;
                                        next_cap_id = next_cap_id.wrapping_add(1);
                                        if cap_intern.len() < MAX_BACKREF_VISITED_STATES {
                                            let mut k =
                                                KVec::with_capacity_in(active_slice.len(), self.b)?;
                                            k.try_extend_from_slice(active_slice)?;
                                            cap_intern.try_insert(k, id)?;
                                        }
                                        id
                                    };
                                    stack.try_push(BtOp::RestoreSlot {
                                        slot,
                                        prev,
                                        prev_cap_id,
                                    })?;
                                }
                            }
                            stack.try_push(BtOp::Eval { pc: pc + 1, pos })?;
                        }
                        Inst::Keep => {
                            let prev = keep;
                            keep = Some(pos);
                            stack.try_push(BtOp::RestoreKeep { prev })?;
                            stack.try_push(BtOp::Eval { pc: pc + 1, pos })?;
                        }
                        Inst::Assert(kind) => {
                            let prev_cls = prev_class_at(self.haystack, pos);
                            let next_cls = next_class_at(self.haystack, pos);
                            if check_assert(kind, prev_cls, next_cls) {
                                stack.try_push(BtOp::Eval { pc: pc + 1, pos })?;
                            }
                        }
                        Inst::Char { ch: pat_ch, icase } => {
                            if pos < self.haystack.len() {
                                let (ch, step_len) = decode_scalar(self.haystack, pos);
                                let ok = if icase {
                                    char_matches_icase(pat_ch, ch)
                                } else {
                                    pat_ch == ch
                                };
                                if ok {
                                    stack.try_push(BtOp::Eval {
                                        pc: pc + 1,
                                        pos: pos + step_len,
                                    })?;
                                }
                            }
                        }
                        Inst::Dot { dot_all } => {
                            if pos < self.haystack.len() {
                                let (ch, step_len) = decode_scalar(self.haystack, pos);
                                if dot_all || ch != (b'\n' as u32) {
                                    stack.try_push(BtOp::Eval {
                                        pc: pc + 1,
                                        pos: pos + step_len,
                                    })?;
                                }
                            }
                        }
                        Inst::Class(cid) => {
                            if pos < self.haystack.len() {
                                let (ch, step_len) = decode_scalar(self.haystack, pos);
                                if class_contains_scalar(&self.classes[cid as usize], ch) {
                                    stack.try_push(BtOp::Eval {
                                        pc: pc + 1,
                                        pos: pos + step_len,
                                    })?;
                                }
                            }
                        }
                        Inst::Backref { group, icase } => {
                            let g = group as usize;
                            let s = slots.as_slice().get(g * 2).copied().flatten();
                            let e = slots.as_slice().get(g * 2 + 1).copied().flatten();
                            // Skip unset or in-progress captures (`a > b_end` when an outer loop
                            // re-enters group `g` and overwrites `slots[2*g]` before `Save(2*g+1)`).
                            if let (Some(a), Some(b_end)) = (s, e) {
                                if a <= b_end {
                                    if let Some(cap_slice) = self.haystack.get(a..b_end) {
                                        if let Some(new_pos) =
                                            match_slice_at(self.haystack, pos, cap_slice, icase)
                                        {
                                            stack.try_push(BtOp::Eval {
                                                pc: pc + 1,
                                                pos: new_pos,
                                            })?;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(None)
    }
}

fn match_slice_at(haystack: &[u8], pos: usize, needle: &[u8], icase: bool) -> Option<usize> {
    if !icase {
        if pos + needle.len() <= haystack.len() && &haystack[pos..pos + needle.len()] == needle {
            Some(pos + needle.len())
        } else {
            None
        }
    } else {
        let mut ni = 0;
        let mut hi = pos;
        while ni < needle.len() {
            if hi >= haystack.len() {
                return None;
            }
            let (nc, nl) = decode_scalar(needle, ni);
            let (hc, hl) = decode_scalar(haystack, hi);
            if !char_matches_icase(nc, hc) {
                return None;
            }
            ni += nl;
            hi += hl;
        }
        Some(hi)
    }
}

fn dedup_u32(v: &mut KVec<u32>) {
    if v.len() <= 1 {
        return;
    }
    let slice = v.as_mut_slice();
    let mut w = 1usize;
    for r in 1..slice.len() {
        if slice[r] != slice[w - 1] {
            slice[w] = slice[r];
            w += 1;
        }
    }
    v.truncate(w);
}

#[allow(dead_code)]
fn _keep_mem_err(_: MemError) {}
#[allow(dead_code)]
fn _keep_scalar_class(c: u32) -> u8 {
    scalar_class(c)
}
