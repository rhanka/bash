//! L16d S2. R5 supplies a line or, with -U, the complete input. Keep it unchanged
//! across polls. A false poll result means yield, including with zero fuel.
use crate::cmd::{support, CmdCtx};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::{Budget, KBytes, KVec};
use crate::regex::{
    char_matches_icase, decode_scalar, Captures, CompileLimits, CompiledRegex, MatchError,
    PikeSearch, RegexError, RegexFlags, RegexMode, Span,
};
use crate::util::bytes_in;

const WINDOW: usize = 16 * 1024;

#[derive(Default, Clone, Copy)]
pub struct Policy {
    pub fixed: bool,
    pub whole_word: bool,
    pub whole_line: bool,
    pub multiline: bool,
    /// None selects smart case. Some(true) forces folding and Some(false) exact case.
    pub ignore_case: Option<bool>,
}

enum Pattern {
    Literal(KBytes, bool),
    Regex { re: CompiledRegex, width: usize, line_local: bool },
}

pub struct Matcher {
    patterns: KVec<Pattern>,
    policy: Policy,
}

impl Matcher {
    pub fn new(policy: Policy, b: &Budget) -> Self {
        Self { patterns: KVec::new_in(b), policy }
    }

    /// Compile one operand per step. False leaves the offending slice with the
    /// caller for "rg: invalid regex: <pattern>\n" and status 2.
    pub fn push(&mut self, ctx: &mut CmdCtx<'_>, pat: &[u8]) -> Result<bool, Fail> {
        if self.patterns.len() as u64 >= ctx.limits().vals[I_ARRAY_ELEMENTS] {
            return Err(Fail::Elements);
        }
        if pat.len() > WINDOW { return Err(Fail::Work); }
        charge(ctx, pat.len())?;
        let p = self.policy;
        let fold = p.ignore_case.unwrap_or_else(|| !pat.iter().any(u8::is_ascii_uppercase));
        let plain = p.fixed || !pat.iter().any(|ch| br"\.^$*+?()[]{}|".contains(ch));
        let b = ctx.live_budget();
        let pattern = if plain && !p.whole_word && !p.whole_line {
            Pattern::Literal(bytes_in(pat, b)?, fold)
        } else {
            let flags = RegexFlags {
                ignore_case: fold, multiline: p.multiline, whole_word: p.whole_word,
                line_regexp: p.whole_line, ..RegexFlags::default()
            };
            let mode = if p.fixed { RegexMode::Fixed } else { RegexMode::Extended };
            let re = match CompiledRegex::compile(pat, mode, flags, CompileLimits::default(), b) {
                Ok(re) => re,
                Err(RegexError::Syntax(_)) => return Ok(false),
                Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
                Err(RegexError::CompileCap(_)) => return Err(Fail::Work),
            };
            // Without repetitions each source byte consumes at most one scalar.
            let width = if !p.fixed && pat.iter().any(|c| b"*+{".contains(c)) {
                usize::MAX
            } else {
                pat.len() * 4
            };
            // A dot stops at LF. Escapes and classes may include it.
            let line_local = !pat.iter().any(|ch| b"\n\\[".contains(ch));
            Pattern::Regex { re, width, line_local }
        };
        self.patterns.try_push(pattern)?;
        Ok(true)
    }
}

fn charge(ctx: &mut CmdCtx<'_>, bytes: usize) -> Result<(), Fail> {
    ctx.charge_work(bytes.div_ceil(BYTE_CHUNK).max(1) as u64)
}

struct Hit {
    span: Span,
    pattern: usize,
    groups: Option<Captures>,
}

/// Create a fresh scan for each input, reusing the compiled matcher.
pub struct Matches {
    hits: KVec<Hit>,
    best: Option<Hit>,
    at: usize,
    pattern: usize,
    cursor: usize,
    compared: (usize, usize),
    search: Option<PikeSearch>,
    done: bool,
}

impl Matches {
    pub fn new(b: &Budget) -> Self {
        Self {
            hits: KVec::new_in(b), best: None, at: 0, pattern: 0,
            cursor: 0, compared: (0, 0), search: None, done: false,
        }
    }

    pub fn len(&self) -> usize { self.hits.len() }

    pub fn selected(&self, invert: bool) -> bool { self.hits.is_empty() == invert }

    pub fn pattern(&self, i: usize) -> Option<usize> {
        self.hits.get(i).map(|hit| hit.pattern)
    }

    pub fn span(&self, i: usize) -> Option<Span> {
        self.hits.get(i).map(|hit| hit.span)
    }

    pub fn capture(&self, i: usize, group: usize) -> Option<Span> {
        let hit = self.hits.get(i)?;
        if group == 0 { Some(hit.span) } else { hit.groups.as_ref()?.group(group) }
    }
}

impl Matches {
    /// Commit the first of equal starts only after checking earlier patterns.
    fn finish_round(&mut self, ctx: &CmdCtx<'_>, input: &[u8]) -> Result<(), Fail> {
        let Some(hit) = self.best.take() else {
            self.done = true;
            return Ok(());
        };
        if self.hits.len() as u64 >= ctx.limits().vals[I_ARRAY_ELEMENTS] {
            return Err(Fail::Elements);
        }
        let Span { start, end } = hit.span;
        self.hits.try_push(hit)?;
        self.at = end;
        if start == end {
            if end >= input.len() {
                self.done = true;
            } else {
                self.at += decode_scalar(input, end).1;
            }
        }
        self.cursor = self.at;
        self.pattern = 0;
        Ok(())
    }

    // Skip a candidate only at scalar boundaries. Compare folded scalars using
    // L8a since matching case variants need not have the same encoded length.
    fn literal(&mut self, ctx: &mut CmdCtx<'_>, input: &[u8], pat: &[u8], fold: bool)
        -> Result<Option<Span>, Fail>
    {
        let stop = self.best.as_ref().map_or(input.len() + 1, |h| h.span.start);
        if !fold && pat.is_ascii() && !pat.is_empty() {
            let count = (WINDOW / pat.len()).min(stop - self.cursor);
            let end = input.len().min(self.cursor + count + pat.len() - 1);
            charge(ctx, count * pat.len())?;
            let bytes = input.get(self.cursor..end).ok_or(Fail::Input)?;
            let found = support::fields::find_subslice(bytes, pat);
            let base = self.cursor;
            self.cursor += count;
            return Ok(found.map(|i| Span { start: base + i, end: base + i + pat.len() }));
        }
        let mut left = WINDOW;
        while self.cursor < stop && left > 0 {
            let (mut p, mut end) = (self.compared.0, self.cursor + self.compared.1);
            while p < pat.len() && end < input.len() {
                if left < 4 {
                    self.compared = (p, end - self.cursor);
                    charge(ctx, WINDOW)?;
                    return Ok(None);
                }
                let (ch, n) = decode_scalar(input, end);
                let (want, m) = decode_scalar(pat, p);
                left -= n;
                if ch != want && !(fold && char_matches_icase(want, ch)) { break; }
                p += m;
                end += n;
            }
            self.compared = (0, 0);
            if p == pat.len() {
                charge(ctx, WINDOW - left)?;
                return Ok(Some(Span { start: self.cursor, end }));
            }
            if self.cursor >= input.len() { self.cursor = stop; break; }
            self.cursor += decode_scalar(input, self.cursor).1;
        }
        charge(ctx, WINDOW - left)?;
        Ok(None)
    }
}

fn match_error(e: MatchError) -> Fail {
    match e {
        MatchError::Mem(e) => Fail::Mem(e),
        _ => Fail::Work,
    }
}

impl Matches {
    /// The L8a window API preserves Pike state but returns only a boolean.
    /// For captures, keep the original left context and enough lookahead
    /// for every atom plus a boundary assertion. Never treat a cut as EOF.
    fn regex(&mut self, ctx: &mut CmdCtx<'_>, input: &[u8], re: &mut CompiledRegex,
             width: usize, line_local: bool) -> Result<Option<Captures>, Fail> {
        let b = ctx.live_budget().clone();
        let mut end = input.len();
        let mut next = end + 1;
        if end - self.cursor > WINDOW {
            let window = input.get(self.cursor..self.cursor + WINDOW).ok_or(Fail::Input)?;
            charge(ctx, WINDOW)?;
            if width < WINDOW / 2 {
                end = self.cursor + WINDOW;
                next = end - width - 8;
                // Decode from a known scalar boundary, including malformed bytes.
                let mut pos = self.cursor;
                while pos < next { pos += decode_scalar(input, pos).1; }
                next = pos;
            } else if let Some(lf) = line_local.then(|| window.iter().rposition(|&c| c == b'\n')).flatten() {
                end = self.cursor + lf + 1;
                next = end;
            } else {
                // No safe cut for a greedy, potentially unbounded capture.
                // A resumable negative proof still handles arbitrary misses.
                if self.search.is_none() { self.search = Some(re.start_match(&b)?); }
                let state = self.search.as_mut().ok_or(Fail::Work)?;
                let mut fuel = |u| ctx.charge_work(u).map_err(|_| ());
                match re.is_match_window(input, state, WINDOW, &b, &mut fuel).map_err(match_error)? {
                    None => return Ok(None),
                    Some(false) => self.cursor = input.len() + 1,
                    Some(true) => return Err(Fail::Work),
                }
                return Ok(None);
            }
        }
        let bytes = input.get(..end).ok_or(Fail::Input)?;
        charge(ctx, end - self.cursor)?;
        let mut fuel = |u| ctx.charge_work(u).map_err(|_| ());
        let caps = re.captures_at(bytes, self.cursor, &b, &mut fuel).map_err(match_error)?;
        self.cursor = next;
        Ok(caps.filter(|c| c.full().start < next))
    }

    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, matcher: &mut Matcher, input: &[u8])
        -> Result<bool, Fail>
    {
        while !self.done {
            let Some(pattern) = matcher.patterns.get_mut(self.pattern) else {
                self.finish_round(ctx, input)?;
                if !self.done && ctx.should_yield() { return Ok(false); }
                continue;
            };
            let stop = self.best.as_ref().map_or(input.len() + 1, |h| h.span.start);
            let hit = match pattern {
                Pattern::Literal(pat, fold) => self.literal(ctx, input, pat, *fold)?
                    .map(|span| Hit { span, pattern: self.pattern, groups: None }),
                Pattern::Regex { re, width, line_local } => {
                    self.regex(ctx, input, re, *width, *line_local)?.map(|caps| Hit {
                        span: caps.full(), pattern: self.pattern, groups: Some(caps),
                    })
                }
            };
            if hit.is_some() || self.cursor >= stop {
                self.search = None;
                self.cursor = self.at;
                self.pattern += 1;
                if let Some(candidate) = hit.filter(|h| h.span.start < stop) {
                    let earliest = candidate.span.start == self.at;
                    self.best = Some(candidate);
                    if earliest { self.finish_round(ctx, input)?; }
                }
            }
            if !self.done && ctx.should_yield() { return Ok(false); }
        }
        Ok(true)
    }
}
