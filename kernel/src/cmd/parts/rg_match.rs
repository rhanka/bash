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

impl Policy {
    // Mirror L8a assertions without splitting a fixed -U needle at LF.
    fn accepts(self, input: &[u8], start: usize, end: usize) -> bool {
        let prev = start.checked_sub(1).and_then(|i| input.get(i));
        let next = input.get(end);
        let word = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_';
        let edge = |c: Option<&u8>| c.is_none() || (self.multiline && c == Some(&b'\n'));
        let boundary = |i: usize| {
            i.checked_sub(1).and_then(|j| input.get(j)).is_some_and(word)
                != input.get(i).is_some_and(word)
        };
        (!self.whole_word || (boundary(start) && boundary(end)))
            && (!self.whole_line || (edge(prev) && edge(next)))
    }
}

enum Pattern {
    Literal(KBytes, bool),
    Regex(CompiledRegex, usize),
}

pub struct Matcher {
    patterns: KVec<Pattern>,
    policy: Policy,
    groups: usize,
}

impl Matcher {
    pub fn new(policy: Policy, b: &Budget) -> Self {
        Self { patterns: KVec::new_in(b), policy, groups: 0 }
    }

    /// Compile one operand per step. False leaves the offending slice with the
    /// caller for "rg: invalid regex: <pattern>\n" and status 2.
    #[inline(never)]
    pub fn push(&mut self, ctx: &mut CmdCtx<'_>, pat: &[u8]) -> Result<bool, Fail> {
        if self.patterns.len() as u64 >= ctx.limits().vals[I_ARRAY_ELEMENTS] {
            return Err(Fail::Elements);
        }
        charge(ctx, pat.len())?;
        let p = self.policy;
        let fold = p.ignore_case.unwrap_or_else(|| !pat.iter().any(u8::is_ascii_uppercase));
        let plain = p.fixed || !pat.iter().any(|ch| br"\.^$*+?()[]{}|".contains(ch));
        let b = ctx.live_budget();
        let pattern = if plain {
            Pattern::Literal(bytes_in(pat, b)?, fold)
        } else {
            let flags = RegexFlags {
                ignore_case: fold, multiline: p.multiline, whole_word: p.whole_word,
                line_regexp: p.whole_line, ..RegexFlags::default()
            };
            let mode = RegexMode::Rg;
            let mut re = match CompiledRegex::compile(pat, mode, flags, CompileLimits::default(), b) {
                Ok(re) => re,
                Err(RegexError::Syntax(_)) => return Ok(false),
                Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
                Err(RegexError::CompileCap(_)) => return Err(Fail::Work),
            };
            if p.whole_word { re.use_word_boundaries(); }
            Pattern::Regex(re, self.groups)
        };
        let extra = match &pattern {
            Pattern::Regex(re, _) => re.capture_count(),
            _ => 0,
        };
        self.patterns.try_push(pattern)?;
        self.groups += extra;
        Ok(true)
    }
}

fn charge(ctx: &mut CmdCtx<'_>, bytes: usize) -> Result<(), Fail> {
    ctx.charge_work(bytes.div_ceil(BYTE_CHUNK).max(1) as u64)
}

struct Hit {
    span: Span,
    pattern: usize,
    groups: Option<(usize, Captures)>,
}

/// Create a fresh scan for each input, reusing the compiled matcher.
pub struct Matches {
    hits: KVec<Hit>,
    groups: usize,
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
            hits: KVec::new_in(b), groups: 0, best: None, at: 0, pattern: 0,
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

    fn named(&self, matcher: &Matcher, i: usize, name: &[u8]) -> Option<Span> {
        let Pattern::Regex(re, base) = matcher.patterns.get(self.pattern(i)?)? else { return None; };
        self.capture(i, *base + re.group_index(name)?)
    }

    pub fn capture(&self, i: usize, group: usize) -> Option<Span> {
        let hit = self.hits.get(i)?;
        if group == 0 { return Some(hit.span); }
        let (base, caps) = hit.groups.as_ref()?;
        // Repeated -e operands form one ordered alternation for replacement.
        if group <= *base { return None; }
        caps.group(group - base)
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
    fn literal(&mut self, ctx: &mut CmdCtx<'_>, input: &[u8], pat: &[u8], fold: bool, policy: Policy)
        -> Result<Option<Span>, Fail>
    {
        let stop = self.best.as_ref().map_or(input.len() + 1, |h| h.span.start);
        if !fold && !policy.whole_line && !policy.whole_word
            && (1..=WINDOW).contains(&pat.len()) && pat.is_ascii() {
            let count = (WINDOW / pat.len()).min(stop.saturating_sub(self.cursor));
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
            if p == pat.len() && policy.accepts(input, self.cursor, end) {
                charge(ctx, WINDOW - left)?;
                return Ok(Some(Span { start: self.cursor, end }));
            }
            if self.cursor >= input.len() { self.cursor = stop; break; }
            if pat.is_empty() { left = left.saturating_sub(4); }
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
    #[inline(never)]
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, matcher: &mut Matcher, input: &[u8])
        -> Result<bool, Fail>
    {
        self.groups = matcher.groups;
        while !self.done {
            let Some(pattern) = matcher.patterns.get_mut(self.pattern) else {
                self.finish_round(ctx, input)?;
                if !self.done && ctx.should_yield() { return Ok(false); }
                continue;
            };
            let stop = self.best.as_ref().map_or(input.len() + 1, |h| h.span.start);
            let hit = match pattern {
                Pattern::Literal(pat, fold) => self.literal(ctx, input, pat, *fold, matcher.policy)?
                    .map(|span| Hit { span, pattern: self.pattern, groups: None }),
                Pattern::Regex(re, base) => {
                    let b = ctx.live_budget().clone();
                    let mut fuel = |u| ctx.charge_work(u).map_err(|_| ());
                    let result = re.poll_captures(input, self.at, &mut self.search, &b, &mut fuel)
                        .map_err(match_error)?;
                    match result {
                        core::task::Poll::Pending => None,
                        core::task::Poll::Ready(caps) => {
                            self.cursor = stop;
                            caps.map(|c| Hit {
                                span: c.full(), pattern: self.pattern, groups: Some((*base, c)),
                            })
                        }
                    }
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

/// Replace on the original bytes. The input cursor does not follow the
/// empty-match search advance, so no intervening scalar is discarded.
#[derive(Default)]
pub struct Replacement {
    index: usize,
    pos: usize,
    template: Option<usize>,
    pending: Option<Span>,
    reference: Option<Reference>,
    no_more_angles: bool,
    offset: Option<usize>,
    counted: usize,
    utf16: u64,
    done: bool,
}

enum Reference {
    Number(usize),
    Name,
    Angle(usize),
}

impl Replacement {
    /// Pass the matcher that produced these hits for named capture lookup.
    #[inline(never)]
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, matcher: &Matcher, hits: &Matches, input: &[u8],
                template: &[u8], out: &mut KBytes) -> Result<bool, Fail> {
        while !self.done {
            ctx.charge_work(1)?;
            if let Some(start) = self.offset {
                // The oracle exposes the JS callback offset in UTF-16 code units.
                let stop = start.min(self.counted.saturating_add(BYTE_CHUNK));
                while self.counted < stop {
                    let (_, width) = decode_scalar(input, self.counted);
                    self.counted += width;
                    self.utf16 += if width == 4 { 2 } else { 1 };
                }
                if self.counted == start {
                    append(ctx, out, support::fmt_u64(self.utf16, &mut [0; 20]))?;
                    self.offset = None;
                }
            } else if let Some(span) = &mut self.pending {
                let end = span.end.min(span.start.saturating_add(BYTE_CHUNK));
                let bytes = input.get(span.start..end).ok_or(Fail::Input)?;
                append(ctx, out, bytes)?;
                if end == span.end { self.pending = None; } else { span.start = end; }
            } else if let Some(at) = self.template {
                let rest = template.get(at..).ok_or(Fail::Input)?;
                if let Some(mut token) = self.reference.take() {
                    let mut n = 0;
                    for &ch in rest.iter().take(BYTE_CHUNK) {
                        match &mut token {
                            Reference::Number(g) if ch.is_ascii_digit() => {
                                *g = g.saturating_mul(10).saturating_add(usize::from(ch - b'0'));
                            }
                            Reference::Angle(_) if ch != b'>' => {}
                            Reference::Name if ch.is_ascii_alphanumeric() || ch == b'_' => {}
                            _ => break,
                        }
                        n += 1;
                    }
                    self.template = Some(at + n);
                    if n == BYTE_CHUNK {
                        self.reference = Some(token);
                    } else if let Reference::Angle(start) = token {
                        let end = at + n;
                        if rest.get(n) == Some(&b'>') {
                            let name = template.get(start..end).ok_or(Fail::Input)?;
                            self.pending = hits.named(matcher, self.index, name);
                            self.template = Some(end + 1);
                        } else {
                            // No closing '>' remains. Replay nested dollars without rescanning the suffix.
                            self.no_more_angles = true;
                            append(ctx, out, b"$<")?;
                            self.template = Some(start);
                        }
                    } else if let Reference::Number(group) = token {
                        if group == hits.groups + 1 {
                            self.offset = hits.span(self.index).map(|s| s.start);
                        } else if group == hits.groups + 2 {
                            self.pending = Some(Span { start: 0, end: input.len() });
                        } else {
                            self.pending = hits.capture(self.index, group);
                        }
                    }
                } else if rest.is_empty() {
                    self.template = None;
                    self.index += 1;
                } else if rest.first() == Some(&b'$') {
                    self.template = Some(at + 1);
                    match rest.get(1) {
                        Some(b'<') if !self.no_more_angles && rest.get(2) != Some(&b'>') => {
                            self.reference = Some(Reference::Angle(at + 2));
                            self.template = Some(at + 2);
                        }
                        Some(b'&') => {
                            self.pending = hits.span(self.index);
                            self.template = Some(at + 2);
                        }
                        Some(b'0'..=b'9') => self.reference = Some(Reference::Number(0)),
                        Some(b'a'..=b'z' | b'A'..=b'Z' | b'_') => self.reference = Some(Reference::Name),
                        _ => append(ctx, out, b"$")?,
                    }
                } else {
                    let n = rest.iter().take(BYTE_CHUNK).take_while(|&&c| c != b'$').count();
                    append(ctx, out, rest.get(..n).ok_or(Fail::Input)?)?;
                    self.template = Some(at + n);
                }
            } else if let Some(span) = hits.span(self.index) {
                self.pending = Some(Span { start: self.pos, end: span.start });
                self.pos = span.end;
                self.no_more_angles = false;
                self.template = Some(0);
            } else if self.pos < input.len() {
                self.pending = Some(Span { start: self.pos, end: input.len() });
                self.pos = input.len();
            } else {
                self.done = true;
            }
            if !self.done && ctx.should_yield() { return Ok(false); }
        }
        Ok(true)
    }
}

fn append(ctx: &CmdCtx<'_>, out: &mut KBytes, bytes: &[u8]) -> Result<(), Fail> {
    let len = out.len().checked_add(bytes.len()).ok_or(Fail::Output)?;
    support::check_out_len(ctx, "rg", len as u64)?;
    out.try_extend_from_slice(bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fiber::{Fiber, Opts};
    use crate::fs::Vfs;
    use crate::mem::{KRc, LimitId};
    use crate::shell::{Config, Shell};

    fn spawn(overrides: &[(&str, u64)]) -> Result<Fiber, Fail> {
        let ceiling = 1 << 30;
        crate::mem::testing::reset(ceiling);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX)?;
        let root = Vfs::create(8 << 20, LimitId(30))?;
        let vfs = KRc::try_new_in(root, &meta).map_err(|(_, e)| e)?;
        let cfg = Config { profile: 1, overrides, ..Config::default() };
        let shell = Shell::create(vfs, &cfg, ceiling).map_err(|_| Fail::Input)?;
        let sh = KRc::try_new_in(shell, &meta).map_err(|(_, e)| e)?;
        Ok(Fiber::spawn(sh, None, &Opts::default())?)
    }

    // A freshly spawned fiber has no fuel. Every yield check forces resumption.
    fn scan(ctx: &mut CmdCtx<'_>, m: &mut Matcher, input: &[u8]) -> Result<Matches, Fail> {
        let mut hits = Matches::new(ctx.live_budget());
        for _ in 0..10000 {
            if hits.poll(ctx, m, input)? { return Ok(hits); }
        }
        Err(Fail::Work)
    }

    fn replace(ctx: &mut CmdCtx<'_>, matcher: &Matcher, hits: &Matches, input: &[u8], template: &[u8])
        -> Result<KBytes, Fail>
    {
        let mut state = Replacement::default();
        let mut out = KBytes::new_in(ctx.live_budget());
        for _ in 0..10000 {
            if state.poll(ctx, matcher, hits, input, template, &mut out)? { return Ok(out); }
        }
        Err(Fail::Work)
    }

    fn compile(ctx: &mut CmdCtx<'_>, pats: &[&[u8]]) -> Result<Matcher, Fail> {
        let mut m = Matcher::new(Policy::default(), ctx.live_budget());
        for pat in pats {
            if !m.push(ctx, pat)? { return Err(Fail::Input); }
        }
        Ok(m)
    }

    #[test]
    fn order_and_capture_indices() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut m = compile(ctx, &[b"end", b"f(o+)", b"food"])?;
        let input = b"FOOd end";
        let hits = scan(ctx, &mut m, input)?;
        if hits.len() != 2 || hits.pattern(0) != Some(1) || hits.pattern(1) != Some(0)
            || hits.capture(0, 1) != Some(Span { start: 1, end: 3 })
            || hits.capture(1, 1).is_some() || hits.span(2).is_some() { return Err(Fail::Input); }
        let out = replace(ctx, &m, &hits, input, b"<$0:$1>")?;
        if &*out != b"<FOO:OO>d <end:>" { return Err(Fail::Input); }
        let mut reverse = compile(ctx, &[b"food", b"foo"])?;
        if scan(ctx, &mut reverse, input)?.span(0) != Some(Span { start: 0, end: 4 }) {
            return Err(Fail::Input);
        }
        Ok(())
    }

    #[test]
    fn dollar_references_span_chunks() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut m = compile(ctx, &[b"f(o+)"])?;
        let input = b"foo food";
        let hits = scan(ctx, &mut m, input)?;
        let mut t = bytes_in(b"$", ctx.live_budget())?;
        t.try_resize(BYTE_CHUNK + 20, b'0')?;
        t.try_extend_from_slice(b"1|$123456789012345678901|$$|$$1|$$$1|$x|a$b|$&")?;
        let out = replace(ctx, &m, &hits, input, &t)?;
        if &*out != b"oo||$$|$oo|$$oo||a|foo oo||$$|$oo|$$oo||a|food" {
            return Err(Fail::Output);
        }
        Ok(())
    }

    #[test]
    fn replacement_argument_indices_and_utf16_offsets() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut m = compile(ctx, &[b"f(o+)"])?;
        let input = "é🤝foo".as_bytes();
        let h = scan(ctx, &mut m, input)?;
        if &*replace(ctx, &m, &h, input, b"<$2>")? != "é🤝<3>".as_bytes() {
            return Err(Fail::Output);
        }
        let mut m = compile(ctx, &[b"end", b"f(o+)", b"food"])?;
        let input = b"FOOd end";
        let h = scan(ctx, &mut m, input)?;
        if &*replace(ctx, &m, &h, input, b"<$0:$1:$2:$3>")? != b"<FOO:OO:0:FOOd end>d <end::5:FOOd end>" {
            return Err(Fail::Output);
        }
        Ok(())
    }

    #[test]
    fn empty_and_binary() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let input = b"x\xc3\xa9\xff\0";
        let mut m = compile(ctx, &[b"()"])?;
        let hits = scan(ctx, &mut m, input)?;
        if hits.len() != 5 || hits.span(2) != Some(Span { start: 3, end: 3 })
            || &*replace(ctx, &m, &hits, input, b"|")? != b"|x|\xc3\xa9|\xff|\0|" {
            return Err(Fail::Input);
        }
        if scan(ctx, &mut m, b"")?.len() != 1 { return Err(Fail::Input); }
        let mut dots = compile(ctx, &[br"\w.\d"])?;
        if scan(ctx, &mut dots, b"x\n1")?.len() != 0
            || scan(ctx, &mut dots, b"x\x001")?.len() != 1 { return Err(Fail::Input); }
        Ok(())
    }

    // Decode the LF-only text fields of the recorded fixtures. Node validates
    // the complete JSON and the hashes, including the ordered script list.
    fn field<'a>(row: &'a str, key: &str) -> Result<&'a str, Fail> {
        row.split_once(key).and_then(|(_, s)| s.split_once('"')).map(|(s, _)| s).ok_or(Fail::Input)
    }

    fn probe(ctx: &mut CmdCtx<'_>, input: &[u8], pat: &[u8], flags: &[u8], tpl: &[u8], row: &str)
        -> Result<(), Fail>
    {
        let policy = Policy {
            ignore_case: if flags.contains(&b'i') { Some(true) }
                else if flags.contains(&b's') { Some(false) } else { None },
            whole_line: flags.contains(&b'x'), whole_word: flags.contains(&b'w'),
            fixed: flags.contains(&b'F'), multiline: flags.contains(&b'U'),
        };
        let mut m = Matcher::new(policy, ctx.live_budget());
        let mut out = KBytes::new_in(ctx.live_budget());
        let mut err = KBytes::new_in(ctx.live_budget());
        let mut status = b'1';
        if !m.push(ctx, pat)? {
            status = b'2';
            err.try_extend_from_slice(b"rg: invalid regex: ")?;
            err.try_extend_from_slice(pat)?;
            err.try_push(b'\n')?;
        } else {
            if flags.contains(&b'e') && !m.push(ctx, b"food")? { return Err(Fail::Input); }
            let body = input.strip_suffix(b"\n").ok_or(Fail::Input)?;
            for line in body.split(|&c| !policy.multiline && c == b'\n') {
                let hits = scan(ctx, &mut m, line)?;
                if !hits.selected(flags.contains(&b'v')) { continue; }
                status = b'0';
                if policy.multiline || flags.contains(&b'o') {
                    for i in 0..hits.len() {
                        let s = hits.span(i).ok_or(Fail::Input)?;
                        out.try_extend_from_slice(line.get(s.start..s.end).ok_or(Fail::Input)?)?;
                        out.try_push(b'\n')?;
                    }
                } else {
                    if flags.contains(&b'r') {
                        out.try_extend_from_slice(&replace(ctx, &m, &hits, line, tpl)?)?;
                    } else {
                        out.try_extend_from_slice(line)?;
                    }
                    out.try_push(b'\n')?;
                }
            }
        }
        if row.as_bytes().first() != Some(&status)
            || field(row, "\"stdout\": \"")?.replace("\\n", "\n").as_bytes() != &*out
            || field(row, "\"stderr\": \"")?.replace("\\n", "\n").as_bytes() != &*err {
            return Err(Fail::Output);
        }
        Ok(())
    }

    fn replay(case: &str, snap: &str, probes: &[(&[u8], &[u8])]) -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let input = field(case, "\"/src/a.js\":\"")?.replace("\\n", "\n");
        let mut rows = snap.split("\"exitCode\": ").skip(1);
        for &(pat, flags) in probes {
            probe(ctx, input.as_bytes(), pat, flags, b"x$1", rows.next().ok_or(Fail::Input)?)?;
        }
        if rows.next().is_some() { return Err(Fail::Input); }
        Ok(())
    }

    #[test]
    fn oracle_03_case() -> Result<(), Fail> {
        replay(include_str!("../../../../test/cases/l16d-s2/03-case.case.json"),
               include_str!("../../../../test/cases/l16d-s2/03-case.snap.json"), &[
            (b"foo", b""), (b"FOO", b""), (b"FOO", b"i"), (b"foo", b"S"),
            (b"foo", b"s"), (b"foo", b"Sw"), (b"foo", b"x"), (b".", b"F"), (b"foo", b"v"),
        ])
    }

    #[test]
    fn oracle_04_pattern() -> Result<(), Fail> {
        replay(include_str!("../../../../test/cases/l16d-s2/04-pattern.case.json"),
               include_str!("../../../../test/cases/l16d-s2/04-pattern.snap.json"), &[
            (b"(", b""), (b"f.o+", b""), (b"f(o+)", b"o"), (b"f(o+)", b"r"),
            (br"nil\nfoo", b"U"), (b"^", b""), (b"foo", b"eo"),
        ])
    }

    const BRANCHING: &[&[u8]] = &[
        b"(a|aa)+b", b"(a|aa|aaa)+b", b"(a|b|c|d|e|f|g|h|i|j|k|l|m|n|o|p|q|r|s|t)+b",
    ];

    #[test]
    fn oracle_14_review() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let case = include_str!("../../../../test/cases/l16d-s2/14-review.case.json");
        let snap = include_str!("../../../../test/cases/l16d-s2/14-review.snap.json");
        let mut rows = snap.split("\"exitCode\": ").skip(1);
        let mut check = |file: &str, pat: &[u8], flags: &[u8], tpl: &[u8]| {
            let (_, src) = case.split_once(file).ok_or(Fail::Input)?;
            let input = field(src, "\":\"")?.replace("\\n", "\n");
            let operand = if flags == b"f" { input.trim_end().as_bytes() } else { pat };
            probe(ctx, input.as_bytes(), operand, flags, tpl, rows.next().ok_or(Fail::Input)?)
        };
        check("/src/long", b"a+b", b"o", b"")?;
        check("/src/long", b"(a+)b", b"o", b"")?;
        check("/src/pat", b"", b"f", b"")?;
        for &pat in BRANCHING {
            check("/src/branch", pat, b"o", b"")?;
        }
        check("/src/edge", b".foo", b"wo", b"")?;
        check("/src/edge", b"foo.", b"wo", b"")?;
        check("/src/dash", b"-foo", b"wo", b"")?;
        check("/src/dash", b"-foo", b"Fwo", b"")?;
        check("/src/alt", b"foo|foobar", b"wo", b"")?;
        for pat in [b"a**".as_slice(), b"a*+", b"a+*", b"a?*", b"a{2}*", b"a?+"] {
            check("/src/small", pat, b"", b"")?;
        }
        check("/src/small", b"a*?a", b"o", b"")?;
        check("/src/small", b"(a*)*", b"", b"")?;
        for tpl in [b"$1234".as_slice(), b"$$", b"$$1", b"$$$1", b"$x", b"a$b", b"$&",
                    b"$01|$9|${1}|$0", b"<$2>|<$3>"] {
            check("/src/words", b"f(o+)", b"r", tpl)?;
        }
        check("/src/words", b"foo", b"r", b"<$1>")?;
        if rows.next().is_some() { return Err(Fail::Input); }
        Ok(())
    }

    #[test]
    fn oracle_15_names() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut m = compile(ctx, &[b"(z)", b"(?<x>a+)"])?;
        let hits = scan(ctx, &mut m, b"z aa")?;
        if &*replace(ctx, &m, &hits, b"z aa", b"<$<x>>")? != b"<> <aa>" {
            return Err(Fail::Output);
        }
        let case = include_str!("../../../../test/cases/l16d-s2/15-names.case.json");
        let snap = include_str!("../../../../test/cases/l16d-s2/15-names.snap.json");
        let mut rows = snap.split("\"exitCode\": ").skip(1);
        // Each case uses rg -r 'template' 'pattern' file, including long names.
        for step in case.split("\"script\":\"rg -r '").skip(1) {
            let (tpl, rest) = step.split_once("' '").ok_or(Fail::Input)?;
            let (pat, rest) = rest.split_once("' ").ok_or(Fail::Input)?;
            let (file, _) = rest.split_once('"').ok_or(Fail::Input)?;
            let (_, src) = case.split_once(file).ok_or(Fail::Input)?;
            let input = field(src, "\":\"")?.replace("\\n", "\n");
            probe(ctx, input.as_bytes(), pat.as_bytes(), b"r", tpl.as_bytes(), rows.next().ok_or(Fail::Input)?)?;
        }
        if rows.next().is_some() { return Err(Fail::Input); }
        Ok(())
    }

    #[test]
    fn exact_caps_and_one_over() -> Result<(), Fail> {
        let mut f = spawn(&[("maxArrayElements", 2), ("maxOutputSize", 4)])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut m = compile(ctx, &[b"a", b"b"])?;
        if !matches!(m.push(ctx, b"c"), Err(Fail::Elements)) { return Err(Fail::Input); }
        let hits = scan(ctx, &mut m, b"ab")?;
        if hits.len() != 2 || !matches!(scan(ctx, &mut m, b"aba"), Err(Fail::Elements)) {
            return Err(Fail::Input);
        }
        if &*replace(ctx, &m, &hits, b"ab", b"$0$0")? != b"aabb" { return Err(Fail::Input); }
        let trailing = scan(ctx, &mut m, b"ab!")?;
        if !matches!(replace(ctx, &m, &trailing, b"ab!", b"$0$0"),
            Err(Fail::CmdLimit { limit: "maxOutputSize", .. })) { return Err(Fail::Input); }
        let b = ctx.live_budget().child(LimitId(50), 0)?;
        let mut empty = Matches::new(&b);
        if !matches!(empty.poll(ctx, &mut m, b"a"),
            Err(Fail::Mem(crate::mem::MemError::Limit(LimitId(50))))) {
            return Err(Fail::Input);
        }
        Ok(())
    }

    #[test]
    fn fuel_and_cancellation() -> Result<(), Fail> {
        let mut f = spawn(&[("maxWorkUnits", 1)])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut m = compile(ctx, &[b"a"])?;
        if !matches!(scan(ctx, &mut m, b"a"), Err(Fail::Work)) { return Err(Fail::Input); }
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let b = ctx.live_budget().clone();
        let mut input = KBytes::new_in(&b);
        input.try_resize(WINDOW + 100, b'a')?;
        let mut m = compile(ctx, &[b"z.*"])?;
        let before = b.used();
        let mut pending = Matches::new(&b);
        if pending.poll(ctx, &mut m, &input)? { return Err(Fail::Input); }
        drop(pending);
        if b.used() != before || scan(ctx, &mut m, &input)?.len() != 0 { return Err(Fail::Input); }
        if f.cancel(crate::fiber::CancelReason::Aborted).exit != 124 { return Err(Fail::Input); }
        Ok(())
    }

    #[test]
    fn long_and_branching_captures_resume() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut input = KBytes::new_in(ctx.live_budget());
        input.try_resize(20000, b'a')?;
        input.try_push(b'b')?;
        for pat in [b"a+b".as_slice(), b"(a+)b", b"[a-z]+"] {
            let mut m = compile(ctx, &[pat])?;
            let mut hits = Matches::new(ctx.live_budget());
            if hits.poll(ctx, &mut m, &input)? || hits.len() != 0 { return Err(Fail::Input); }
            while !hits.poll(ctx, &mut m, &input)? {}
            if hits.span(0) != Some(Span { start: 0, end: 20001 })
                || (pat == b"(a+)b" && hits.capture(0, 1) != Some(Span { start: 0, end: 20000 })) {
                return Err(Fail::Input);
            }
        }
        let long = input.get(..17000).ok_or(Fail::Input)?;
        for ignore_case in [None, Some(false)] {
            let mut m = Matcher::new(Policy { ignore_case, ..Policy::default() }, ctx.live_budget());
            if !m.push(ctx, long)? || scan(ctx, &mut m, long)?.span(0) != Some(Span { start: 0, end: 17000 }) {
                return Err(Fail::Input);
            }
        }
        let tail = input.get(4000..).ok_or(Fail::Input)?;
        for &pat in BRANCHING {
            let mut m = compile(ctx, &[pat])?;
            let hits = scan(ctx, &mut m, tail)?;
            if hits.span(0) != Some(Span { start: 0, end: 16001 })
                || hits.capture(0, 1) != Some(Span { start: 15999, end: 16000 }) {
                return Err(Fail::Input);
            }
        }
        let mut limited = spawn(&[("maxWorkUnits", 100)])?;
        let ctx = &mut CmdCtx { fiber: &mut limited, xpg_echo: false };
        let mut m = compile(ctx, &[b"(a|aa)+b"])?;
        if !matches!(scan(ctx, &mut m, tail), Err(Fail::Work)) { return Err(Fail::Input); }
        Ok(())
    }

    #[test]
    fn window_edges_and_greedy_captures() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut input = KBytes::new_in(ctx.live_budget());
        input.try_resize(WINDOW - 1, b'z')?;
        input.try_extend_from_slice(b"foood")?;
        let mut m = compile(ctx, &[b"^foo", b"z$", b"f(o+)"])?;
        let hits = scan(ctx, &mut m, &input)?;
        if hits.len() != 1 || hits.capture(0, 1) != Some(Span { start: WINDOW, end: WINDOW + 3 }) {
            return Err(Fail::Input);
        }
        let mut finite = compile(ctx, &[b"f.o"])?;
        if scan(ctx, &mut finite, &input)?.span(0) != Some(Span { start: WINDOW - 1, end: WINDOW + 2 }) {
            return Err(Fail::Input);
        }
        let mut greedy = compile(ctx, &[b"(z+)"])?;
        let hits = scan(ctx, &mut greedy, &input)?;
        if hits.capture(0, 1) != Some(Span { start: 0, end: WINDOW - 1 }) { return Err(Fail::Input); }
        if &*replace(ctx, &greedy, &hits, &input, b"$1")? != &*input { return Err(Fail::Output); }
        Ok(())
    }

    #[test]
    fn reject_stacked_postfix_but_preserve_lazy_and_grouped_repeats() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut m = Matcher::new(Policy::default(), ctx.live_budget());
        // Compile caps remain typed limits. R5 owns their command diagnostics.
        if !m.push(ctx, b"a{1000}")? || !matches!(m.push(ctx, b"a{1008}"), Err(Fail::Work)) {
            return Err(Fail::Input);
        }
        for pat in [b"a*??".as_slice(), b"a{2}{3}", br"(a)\1", b"a{2,1}"] {
            if m.push(ctx, pat)? { return Err(Fail::Input); }
        }
        for pat in [b"(a*)*".as_slice(), br"\**", b"[+*]+", b"a??", b"(?:aa)", b"(?<x>a+)",
                    b"(?P<x>a+)", br"\x61"] {
            if !m.push(ctx, pat)? { return Err(Fail::Input); }
        }
        for pat in [b"a*?a".as_slice(), b"a+?"] {
            let mut lazy = compile(ctx, &[pat])?;
            if scan(ctx, &mut lazy, b"aa")?.len() != 2 { return Err(Fail::Input); }
        }
        Ok(())
    }

    #[test]
    fn word_edges_include_punctuation_and_retry_alternatives() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        for (pat, fixed, input, start, end) in [
            (b".foo".as_slice(), false, b".foo xfoo".as_slice(), 5, 9),
            (b"foo.", false, b"foo. fooa", 5, 9),
            (b"-foo", false, b"-foo- x-foo-", 7, 11),
            (b"-foo", true, b"-foo- x-foo-", 7, 11),
            (b"foo|foobar", false, b"foobar", 0, 6),
            (b"foo.?", false, b"foo.", 0, 3),
        ] {
            let policy = Policy { whole_word: true, fixed, ..Policy::default() };
            let mut m = Matcher::new(policy, ctx.live_budget());
            if !m.push(ctx, pat)? { return Err(Fail::Input); }
            let hits = scan(ctx, &mut m, input)?;
            if hits.len() != 1 || hits.span(0) != Some(Span { start, end }) {
                return Err(Fail::Input);
            }
        }
        Ok(())
    }

    #[test]
    fn literal_boundaries_across_lf_and_scalars() -> Result<(), Fail> {
        let mut f = spawn(&[])?;
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let flags = Policy { whole_word: true, ..Policy::default() };
        let mut word = Matcher::new(flags, ctx.live_budget());
        if !word.push(ctx, b"foo")? { return Err(Fail::Input); }
        let hits = scan(ctx, &mut word, b"food xfoo foo_ foo")?;
        if hits.len() != 1 || hits.span(0) != Some(Span { start: 15, end: 18 }) {
            return Err(Fail::Input);
        }
        let flags = Policy { fixed: true, multiline: true, whole_line: true, ..Policy::default() };
        let mut fixed = Matcher::new(flags, ctx.live_budget());
        if !fixed.push(ctx, b".\nk")? { return Err(Fail::Input); }
        let hits = scan(ctx, &mut fixed, "x\n.\nK\n.\n".as_bytes())?;
        if hits.len() != 1 || hits.span(0) != Some(Span { start: 2, end: 7 }) {
            return Err(Fail::Input);
        }
        let mut exact = Matcher::new(Policy { fixed: true, ..Policy::default() }, ctx.live_budget());
        if !exact.push(ctx, b".X")? || scan(ctx, &mut exact, b".x.X")?.len() != 1 {
            return Err(Fail::Input);
        }
        Ok(())
    }
}
