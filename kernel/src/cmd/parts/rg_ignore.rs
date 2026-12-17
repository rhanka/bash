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
    // A globstar spans zero or more complete path components.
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
                    Err(GlobError::InvalidCharacterRange) => return Ok(()),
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
