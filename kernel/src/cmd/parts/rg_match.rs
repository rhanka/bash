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
    Regex(CompiledRegex, usize),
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
            Pattern::Regex(re, width)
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
    search: Option<PikeSearch>,
    done: bool,
}

impl Matches {
    pub fn new(b: &Budget) -> Self {
        Self {
            hits: KVec::new_in(b), best: None, at: 0, pattern: 0,
            cursor: 0, search: None, done: false,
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
