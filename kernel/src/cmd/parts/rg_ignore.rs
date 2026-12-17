//! Filter root-relative paths one entry at a time. The walker prunes excluded
//! directories and keeps a separate stack for command globs (applied to files).
use crate::fiber::Fail;
use crate::glob::{check_globstar_segments, CompiledGlob, GlobError, GlobOptions};
use crate::mem::{Budget, KVec};

// L8a compiles and runs a single pattern synchronously. Bound the uninterruptible
// input to one line or name, independent of file size and traversal depth.
const BLOCK: usize = 4096;

struct Rule {
    depth: usize,
    basename: bool,
    directory: bool,
    include: bool,
    // An empty list never matches. A None part is a globstar.
    parts: KVec<Option<CompiledGlob>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Ignore,
    Glob,
}

pub struct Rules {
    source: Source,
    entries: KVec<Rule>,
    positives: usize,
}

impl Rules {
    pub fn new(source: Source, budget: &Budget) -> Self {
        Self {
            source,
            entries: KVec::new_in(budget),
            positives: 0,
        }
    }

    pub fn cutoff(&self) -> usize {
        self.entries.len()
    }

    /// Drop one rule per tick until the saved directory cutoff is reached.
    pub fn pop_to(&mut self, cutoff: usize) -> bool {
        if self.cutoff() > cutoff {
            if let Some(rule) = self.entries.pop() {
                self.positives -= usize::from(rule.include);
            }
        }
        self.cutoff() <= cutoff
    }

    /// Push one raw ignore line (without LF) or -g argument after a fuel check.
    /// Depth counts directory components below the search root.
    pub fn push(
        &mut self,
        raw: &[u8],
        depth: usize,
        charge: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<(), Fail> {
        if raw.len() > BLOCK {
            return Err(Fail::Work);
        }
        charge(1 + raw.len() as u64).map_err(|_| Fail::Work)?;
        let mut body = raw;
        let mut include = self.source == Source::Glob;
        if !include {
            body = body.strip_suffix(b"\r").unwrap_or(body);
            while let Some(rest) = body.strip_suffix(b" ") {
                if rest.ends_with(b"\\") {
                    break;
                }
                body = rest;
            }
            if body.starts_with(b"#") {
                return Ok(());
            }
        }
        if let Some(rest) = body.strip_prefix(b"!") {
            body = rest;
            include = !include;
        }
        let directory = body.ends_with(b"/");
        body = body.strip_suffix(b"/").unwrap_or(body);
        let basename = !body.contains(&b'/');
        body = body.strip_prefix(b"/").unwrap_or(body);
        if body.is_empty() {
            return Ok(());
        }

        check_globstar_segments(body).map_err(|_| Fail::GlobStarsCap)?;
        let budget = self.entries.budget();
        let mut parts = KVec::new_in(budget);
        let opts = GlobOptions {
            pathname: true,
            dotglob: true,
            ..GlobOptions::default()
        };
        for segment in body.split(|&b| b == b'/') {
            let glob = if segment == b"**" {
                None
            } else {
                match CompiledGlob::compile(segment, opts, budget) {
                    Ok(g) => Some(g),
                    Err(GlobError::Mem(e)) => return Err(e.into()),
                    Err(GlobError::InvalidCharacterRange) => {
                        // Discard any prefix but keep the rule for cutoffs and positive -g.
                        parts = KVec::new_in(budget);
                        break;
                    }
                    Err(_) => return Err(Fail::Work),
                }
            };
            parts.try_push(glob)?;
        }
        self.entries.try_push(Rule {
            depth,
            basename,
            directory,
            include,
            parts,
        })?;
        self.positives += usize::from(include);
        Ok(())
    }
}

#[derive(Default)]
struct Position {
    depth: usize,
    offset: usize,
    part: usize,
    retry: Option<(usize, usize)>,
}

pub struct Cursor {
    remaining: usize,
    pos: Position,
}

fn component(path: &[u8], offset: usize) -> Result<(&[u8], usize), Fail> {
    let tail = path.get(offset..).ok_or(Fail::Work)?;
    let len = tail.iter().take(BLOCK + 1).position(|&b| b == b'/');
    let end = len.unwrap_or(tail.len());
    if end > BLOCK {
        return Err(Fail::Work);
    }
    let name = tail.get(..end).ok_or(Fail::Work)?;
    Ok((name, offset + end + usize::from(len.is_some())))
}

impl Rules {
    pub fn start(&self) -> Cursor {
        Cursor {
            remaining: self.cutoff(),
            pos: Position::default(),
        }
    }

    /// Fallback for an unmatched file. A positive -g creates an allowlist.
    pub fn default_include(&self) -> bool {
        self.source == Source::Ignore || self.positives == 0
    }

    /// Advance at most one component. Scan backwards so the first hit is final.
    fn step(
        &self,
        cursor: &mut Cursor,
        path: &[u8],
        directory: bool,
        charge: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<core::task::Poll<Option<bool>>, Fail> {
        use core::task::Poll::{Pending, Ready};
        let Some(index) = cursor.remaining.checked_sub(1) else {
            return Ok(Ready(None));
        };
        let rule = self.entries.get(index).ok_or(Fail::Work)?;
        let pos = &mut cursor.pos;
        if !rule.parts.is_empty() && (!rule.directory || directory) && pos.offset < path.len() {
            let (name, next) = component(path, pos.offset)?;
            // Ignore rules can match an ancestor of an explicit operand.
            // Keep checking components within this rule before trying older ones.
            let ignore = self.source == Source::Ignore;
            if pos.depth < rule.depth || (!ignore && rule.basename && next < path.len()) {
                pos.offset = next;
                pos.depth += 1;
                return Ok(Pending);
            }
            match rule.parts.get(pos.part) {
                Some(None) => {
                    pos.part += 1;
                    if pos.part == rule.parts.len() {
                        return Ok(Ready(Some(rule.include)));
                    }
                    // Try zero directories first, then extend only the latest **.
                    pos.retry = Some((pos.part, pos.offset));
                    return Ok(Pending);
                }
                Some(Some(glob)) => {
                    let hit = match glob.is_match(name, self.entries.budget(), charge) {
                        Ok(hit) => hit,
                        Err(GlobError::Mem(e)) => return Err(e.into()),
                        Err(_) => return Err(Fail::Work),
                    };
                    if hit {
                        pos.part += 1;
                        pos.offset = next;
                        if (ignore || next == path.len()) && pos.part == rule.parts.len() {
                            return Ok(Ready(Some(rule.include)));
                        }
                        if next < path.len() && pos.part < rule.parts.len() {
                            return Ok(Pending);
                        }
                    }
                }
                None => return Err(Fail::Work),
            }
            if ignore && rule.basename && next < path.len() {
                pos.offset = next;
                return Ok(Pending);
            }
            if let Some((part, offset)) = pos.retry {
                let (_, after) = component(path, offset)?;
                if after < path.len() {
                    pos.part = part;
                    pos.offset = after;
                    pos.retry = Some((part, after));
                    return Ok(Pending);
                }
            }
        }
        cursor.remaining = index;
        cursor.pos = Position::default();
        Ok(Pending)
    }
}

/// One counter pair for the entire walk, shared across both rule stacks.
pub struct Work {
    traversal_left: u64,
    glob_cap: u64,
    glob_left: u64,
}

// The two Annex B rows between traversal depth and array elements.
const TRAVERSAL: usize = crate::limits::I_TRAVERSAL_DEPTH + 1;
const GLOBS: usize = TRAVERSAL + 1;

impl Work {
    pub fn new(limits: &crate::limits::Resolved) -> Self {
        Self {
            traversal_left: limits.vals[TRAVERSAL],
            glob_cap: limits.vals[GLOBS],
            glob_left: limits.vals[GLOBS],
        }
    }

    /// S3 can debit directory visits against this same traversal allowance.
    pub fn visit(&mut self) -> Result<(), Fail> {
        self.traversal_left =
            self.traversal_left
                .checked_sub(1)
                .ok_or(crate::mem::MemError::Limit(crate::limits::id_of_index(
                    TRAVERSAL,
                )))?;
        Ok(())
    }
}

impl Rules {
    /// Each rule step charges both limits, in addition to the walker's visits.
    pub fn advance(
        &self,
        cursor: &mut Cursor,
        path: &[u8],
        directory: bool,
        work: &mut Work,
        charge: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<core::task::Poll<Option<bool>>, Fail> {
        if cursor.remaining != 0 {
            work.visit()?;
            work.glob_left = work
                .glob_left
                .checked_sub(1)
                .ok_or(Fail::GlobLimit(work.glob_cap))?;
            charge(1).map_err(|_| Fail::Work)?;
        }
        self.step(cursor, path, directory, charge)
    }

    /// Keep the path and stack unchanged across Pending. Ready(Some(true))
    /// includes, Ready(Some(false)) excludes and Ready(None) has no opinion.
    pub fn poll(
        &self,
        ctx: &mut crate::cmd::CmdCtx<'_>,
        cursor: &mut Cursor,
        path: &[u8],
        directory: bool,
        work: &mut Work,
    ) -> Result<core::task::Poll<Option<bool>>, Fail> {
        use core::task::Poll::{Pending, Ready};
        while cursor.remaining != 0 {
            if ctx.should_yield() {
                return Ok(Pending);
            }
            if let Ready(result) = self.advance(cursor, path, directory, work, &mut |units| {
                ctx.charge_work(units).map_err(|_| ())
            })? {
                return Ok(Ready(result));
            }
        }
        Ok(Ready(None))
    }
}
