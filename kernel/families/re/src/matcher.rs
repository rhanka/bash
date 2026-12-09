//! The pattern a `grep` run searches with, built from the kernel's regex engine.
//!
//! This is the kernel's own matcher, host-neutral: the same regex compilation, the same literal prefilter
//! the kernel derives from a pattern, and the same exact-ASCII shortcut, so a line is selected by the
//! family exactly as the monolith selects it. What differs is where the lines come from, not how they are
//! matched.

use crate::mem::{Budget, KBytes, KVec, MemResult};
use crate::regex::{BreDialect, CompileLimits, CompiledRegex, MatchError, RegexError, RegexFlags, RegexMode, Span};

use crate::argv::Mode;
use crate::bytes::{contains_icase, find_bytes};

/// The longest literal the prefilter keeps.
const MAX_NEEDLE: usize = 4096;

/// The compiled pattern of a `grep` run.
pub struct Matcher {
    regexes: KVec<CompiledRegex>,
    prefilter: Option<KVec<KBytes>>,
    exact_ascii: Option<KBytes>,
}

impl Matcher {
    /// A matcher with no pattern: it selects nothing.
    pub fn empty(b: &Budget) -> Self {
        Self { regexes: KVec::new_in(b), prefilter: None, exact_ascii: None }
    }

    /// Compiles every pattern of the run; `Err(())` says the engine refused one of them, which the caller
    /// reports as a usage error without naming the pattern (the kernel names it; the status is the same).
    pub fn compile(
        patterns: &[KBytes],
        mode: Mode,
        flags: RegexFlags,
        b: &Budget,
    ) -> Result<Result<Self, ()>, RegexError> {
        let rmode = match mode {
            Mode::Basic => RegexMode::Basic(BreDialect::Grep),
            Mode::Extended => RegexMode::Extended,
            Mode::Fixed => RegexMode::Fixed,
            Mode::Perl => RegexMode::Perl,
        };
        let mut regexes = KVec::new_in(b);
        regexes.try_reserve(patterns.len())?;
        for pat in patterns {
            match CompiledRegex::compile(pat, rmode, flags, CompileLimits::default(), b) {
                Ok(re) => regexes.try_push(re)?,
                Err(RegexError::Mem(e)) => return Err(RegexError::Mem(e)),
                Err(_) => return Ok(Err(())),
            }
        }
        let prefilter = extract_prefilter(patterns, mode, b)?;
        let exact_ascii = if !flags.ignore_case && !flags.whole_word && !flags.line_regexp && patterns.len() == 1 {
            extract_exact_ascii(patterns.first().map_or(b"".as_slice(), KBytes::as_slice), mode, b)?
        } else {
            None
        };
        Ok(Ok(Self { regexes, prefilter, exact_ascii }))
    }

    /// The literal strings every match must contain, or `Ok(None)` when the pattern has none: the caller
    /// then reads every line instead of only the lines a literal occurs in.
    pub fn prefilter(&self) -> Option<&KVec<KBytes>> {
        self.prefilter.as_ref()
    }

    /// True when the whole pattern is one literal, which the exact-ASCII shortcut searches for directly.
    pub fn exact(&self) -> Option<&[u8]> {
        self.exact_ascii.as_deref()
    }

    /// True when `line` is selected by this matcher.
    pub fn is_match(
        &mut self,
        line: &[u8],
        b: &Budget,
        work: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<bool, MatchError> {
        if let Some(lit) = &self.exact_ascii {
            return Ok(find_bytes(line, 0, lit).is_some());
        }
        for re in self.regexes.as_mut_slice() {
            if re.is_match(line, b, work)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The next match at or after `at`, taking the leftmost of the run's patterns.
    pub fn find_next(
        &mut self,
        line: &[u8],
        at: usize,
        b: &Budget,
        work: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<Option<Span>, MatchError> {
        let mut best: Option<Span> = None;
        for re in self.regexes.as_mut_slice() {
            if let Some(span) = re.find_at(line, at, b, work)? {
                if best.is_none_or(|p| span.start < p.start) {
                    best = Some(span);
                    if span.start == at {
                        break;
                    }
                }
            }
        }
        Ok(best)
    }
}

fn is_lit_esc(c: u8, bre: bool) -> bool {
    c.is_ascii_punctuation() && !(bre && matches!(c, b'(' | b')' | b'{' | b'}' | b'<' | b'>' | b'|'))
}

fn is_meta(c: u8, bre: bool) -> bool {
    if bre {
        matches!(c, b'.' | b'*' | b'[')
    } else {
        matches!(c, b'.' | b'*' | b'+' | b'?' | b'[' | b'(' | b')' | b'{' | b'}' | b'|')
    }
}

/// Splits a pattern into the literal branches every match contains, or reports that it cannot.
fn literal_branches(
    pat: &[u8],
    bre: bool,
    allow_alt_anchor: bool,
    out: &mut KVec<KBytes>,
    b: &Budget,
) -> MemResult<bool> {
    let mut cur = KBytes::new_in(b);
    let (mut at_start, mut i) = (true, 0usize);
    while let Some(&c) = pat.get(i) {
        let is_alt =
            allow_alt_anchor && ((bre && c == b'\\' && pat.get(i + 1) == Some(&b'|')) || (!bre && c == b'|'));
        if is_alt {
            if cur.is_empty() || cur.len() > MAX_NEEDLE {
