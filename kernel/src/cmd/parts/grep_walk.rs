//! Recursive directory walk for `grep -r` (lot grep-r), aligned black-box with just-bash 3.6.0.
//!
//! Oracle rules (run only, never read):
//! - Operands run in order; directories walk depth-first with children sorted by `name_cmp`.
//!   Display joins parent and name with `/` (always appended, so `sub/` yields `sub//c.txt`);
//!   a parent of exactly `.` yields the bare name. Read joins with a normal single `/`.
//! - Discovered dot names are skipped; explicit dot operands are searched.
//! - Discovered symlinks to files are skipped. A symlink to a directory (explicit or discovered)
//!   lists one level only: immediate regular files are emitted, subdirectories and nested symlinks
//!   are skipped. Missing or unreadable entries are silent and set no error status.
//! - `--include`/`--exclude` match basenames (explicit files included); `--exclude-dir` matches
//!   the last `/`-separated segment of any directory (`sub/` ends in `""`, so it is not excluded).
//!   Exclude always wins over include; an include list is an allowlist; invalid globs match nothing.

use super::super::cmd_ls::name_cmp;
use super::super::{CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome};
use crate::fs::Kind;
use crate::glob::{CompiledGlob, GlobError, GlobOptions};
use crate::limits::{id_of_index, I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::mem::{Budget, KBytes, KVec, MemError};
use crate::util::bytes_in;

const BLOCK: usize = 4096;

pub struct Filters {
    files: KVec<(Option<CompiledGlob>, bool)>,
    dirs: KVec<Option<CompiledGlob>>,
    positives: usize,
}

impl Filters {
    pub fn new(b: &Budget) -> Self {
        Self { files: KVec::new_in(b), dirs: KVec::new_in(b), positives: 0 }
    }

    pub fn push(&mut self, raw: &[u8], dirs: bool, include: bool, b: &Budget) -> Result<(), Fail> {
        if raw.len() > BLOCK { return Err(Fail::Work); }
        let opts = GlobOptions { pathname: false, dotglob: true, ..GlobOptions::default() };
        let glob = match CompiledGlob::compile(raw, opts, b) {
            Ok(g) => Some(g),
            Err(GlobError::Mem(e)) => return Err(e.into()),
            Err(_) => None,
        };
        if dirs {
            self.dirs.try_push(glob)?;
        } else {
            if include { self.positives += 1; }
            self.files.try_push((glob, include))?;
        }
        Ok(())
    }

    fn hit(glob: &Option<CompiledGlob>, name: &[u8], b: &Budget, charge: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<bool, Fail> {
        let Some(g) = glob else { return Ok(false); };
        match g.is_match(name, b, charge) {
            Ok(h) => Ok(h),
            Err(GlobError::Mem(e)) => Err(e.into()),
            Err(_) => Err(Fail::Work),
        }
    }

    pub fn accept_file(&self, name: &[u8], b: &Budget, charge: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<bool, Fail> {
        let mut included = self.positives == 0;
        for (glob, include) in self.files.iter() {
            charge(1).map_err(|_| Fail::Work)?;
            if Self::hit(glob, name, b, charge)? {
                if !*include { return Ok(false); }
                included = true;
            }
        }
        Ok(included)
    }

    pub fn accept_dir(&self, name: &[u8], b: &Budget, charge: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<bool, Fail> {
        for glob in self.dirs.iter() {
            charge(1).map_err(|_| Fail::Work)?;
            if Self::hit(glob, name, b, charge)? { return Ok(false); }
        }
        Ok(true)
    }
}

struct Level {
    read: KBytes, display: KBytes, children: KVec<(KBytes, Kind)>,
    build: usize, sift: Option<usize>, linked: bool,
}

pub enum Next { Pending(CmdPoll), File { display: KBytes, read: KBytes }, Stdin, End }

enum Stage { Root, RootLstat, Stat, List, Child }

pub struct Walk {
    stage: Stage, pending: Option<VfsAccess>, stack: KVec<Level>,
    roots: KVec<(KBytes, KBytes)>, root: usize,
    cur_display: KBytes, cur_read: KBytes,
    cur_explicit: bool, cur_linked: bool, cur_literal: Kind,
    filters: Filters, entries_left: u64,
}
