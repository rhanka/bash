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
use crate::mem::{Budget, KBytes, KVec, MemError, MemResult};
use crate::regex::{decode_scalar, posix_ranges, CompileLimits, CompiledRegex, RegexError, RegexFlags, RegexMode, SyntaxKind};
use crate::util::bytes_in;

const BLOCK: usize = 4096;

pub const META_STRIDE: usize = 5;
pub const SIFT_NONE: usize = usize::MAX;

pub fn kind_to_u8(k: Kind) -> u8 { match k { Kind::File => 0, Kind::Dir => 1, Kind::Symlink => 2 } }
pub fn u8_to_kind(t: u8) -> Kind { match t { 0 => Kind::File, 1 => Kind::Dir, _ => Kind::Symlink } }

fn colon_end(s: &[u8]) -> Option<usize> {
    (0..s.len().saturating_sub(1)).take_while(|&i| !matches!(s[i], b'[' | b']')).find(|&i| s[i] == b':' && s[i + 1] == b']')
}

/// Converts glob `raw` into `^...$` regex bytes. When `!for_disp`, escapes leading `!`/`]` inside
/// `[...]` to match RE2 class rules. Returns `Ok(Some(cls_start))` when `[` is unclosed at EOF.
fn write_glob_re(raw: &[u8], out: &mut KBytes, for_disp: bool) -> MemResult<Option<usize>> {
    let (mut in_cls, mut head, mut start, mut i) = (false, false, 0usize, 0usize);
    out.try_push(b'^')?;
    while let Some(&c) = raw.get(i) {
        if !in_cls {
            match c {
                b'*' => out.try_extend_from_slice(b".*")?,
                b'?' => out.try_push(b'.')?,
                b'[' => {
                    out.try_push(b'[')?; in_cls = true; start = i; head = true;
                    if raw.get(i + 1) == Some(&b'^') { out.try_push(b'^')?; i += 1; }
                    else if !for_disp && raw.get(i + 1) == Some(&b'!') { out.try_extend_from_slice(b"\\!")?; i += 1; head = false; }
                }
                _ => {
                    if matches!(c, b'.' | b'+' | b'^' | b'$' | b'{' | b'}' | b'(' | b')' | b'|' | b'\\') { out.try_push(b'\\')?; }
                    out.try_push(c)?;
                }
            }
            i += 1;
        } else if head && c == b']' {
            if !for_disp { out.try_push(b'\\')?; }
            out.try_push(b']')?; head = false; i += 1;
        } else if c == b'\\' {
            head = false; out.try_push(b'\\')?;
            if let Some(&n) = raw.get(i + 1) { out.try_push(n)?; i += 2; } else { i += 1; }
        } else if c == b'[' && raw.get(i + 1) == Some(&b':') {
            head = false;
            if let Some(rel) = raw.get(i + 2..).and_then(colon_end) { out.try_extend_from_slice(raw.get(i..i + 4 + rel).unwrap_or(b""))?; i += 4 + rel; }
            else { out.try_push(c)?; i += 1; }
        } else if c == b']' { out.try_push(b']')?; in_cls = false; i += 1; }
        else { head = false; out.try_push(c)?; i += 1; }
    }
    out.try_push(b'$')?;
    Ok(in_cls.then_some(start))
}

fn fmt_err(raw: &[u8], reason: &[u8], detail: &[u8], b: &Budget) -> MemResult<KBytes> {
    let mut m = KBytes::new_in(b);
    m.try_extend_from_slice(b"Invalid regular expression: /")?;
    write_glob_re(raw, &mut m, true)?;
    for p in [b"/: error parsing regexp: ".as_slice(), reason, b": `", detail, b"`"] { m.try_extend_from_slice(p)?; }
    Ok(m)
}

fn class_err(raw: &[u8], want_posix: bool, b: &Budget) -> MemResult<KBytes> {
    let (mut in_cls, mut head, mut i, mut prev) = (false, false, 0usize, None::<(u32, usize)>);
    while let Some(&c) = raw.get(i) {
        if !in_cls {
            if c == b'[' { in_cls = true; head = true; prev = None; if raw.get(i + 1) == Some(&b'^') { i += 1; } }
            i += 1; continue;
        }
        if c == b']' && !head { in_cls = false; prev = None; i += 1; continue; }
        head = false;
        if c == b'[' && raw.get(i + 1) == Some(&b':') {
            if let Some(rel) = raw.get(i + 2..).and_then(colon_end) {
                if want_posix && posix_ranges(raw.get(i + 2..i + 2 + rel).unwrap_or(b"")).is_none() { return bytes_in(raw.get(i..i + 4 + rel).unwrap_or(b""), b); }
                prev = None; i += 4 + rel; continue;
            }
        }
        if !want_posix && c == b'-' && raw.get(i + 1).is_some_and(|&n| n != b']') {
            if let Some((lo, lp)) = prev.take() {
                let hp = i + 1 + usize::from(raw.get(i + 1) == Some(&b'\\') && i + 2 < raw.len());
                let (hi, hl) = decode_scalar(raw, hp);
                if lo > hi { return bytes_in(raw.get(lp..hp + hl).unwrap_or(b""), b); }
                i = hp + hl; continue;
            }
        }
        let cp = i;
        if c == b'\\' && i + 1 < raw.len() { i += 1; }
        let (ch, len) = decode_scalar(raw, i);
        prev = Some((ch, cp)); i += len;
    }
    Ok(KBytes::new_in(b))
}

fn match_filter(raw: &[u8], name: &[u8], b: &Budget, err: Option<&mut KBytes>, charge: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Option<bool>, Fail> {
    if raw.len() > BLOCK { return Err(Fail::Work); }
    let mut re = KBytes::new_in(b);
    if let Some(st) = write_glob_re(raw, &mut re, false)? {
        if let Some(dst) = err {
            let mut tail = KBytes::new_in(b);
            for &c in raw.get(st..).unwrap_or(b"") { if c == b'/' { tail.try_extend_from_slice(b"\\/")?; } else { tail.try_push(c)?; } }
            tail.try_push(b'$')?;
            *dst = fmt_err(raw, b"missing closing ]", &tail, b)?;
        }
        return Ok(None);
    }
    let mut compiled = match CompiledRegex::compile(&re, RegexMode::Extended, RegexFlags::default(), CompileLimits::default(), b) {
        Ok(c) => c,
        Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
        Err(RegexError::Syntax(k @ (SyntaxKind::InvalidCharacterRange | SyntaxKind::UnknownPosixClass))) => {
            if let Some(dst) = err { *dst = fmt_err(raw, b"invalid character class range", &class_err(raw, k == SyntaxKind::UnknownPosixClass, b)?, b)?; }
            return Ok(None);
        }
        Err(_) => return Ok(None),
    };
    compiled.is_match(name, b, charge).map(Some).map_err(|_| Fail::Work)
}

pub fn accept_file(name: &[u8], inc: &[KBytes], exc: &[KBytes], mut err: Option<&mut KBytes>, b: &Budget, charge: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<bool, Fail> {
    for pat in exc {
        charge(1).map_err(|_| Fail::Work)?;
        if !matches!(match_filter(pat, name, b, err.as_deref_mut(), charge)?, Some(false)) { return Ok(false); }
    }
    if inc.is_empty() { return Ok(true); }
    for pat in inc {
        charge(1).map_err(|_| Fail::Work)?;
        match match_filter(pat, name, b, err.as_deref_mut(), charge)? {
            None => return Ok(false), Some(true) => return Ok(true), Some(false) => {}
        }
    }
    Ok(false)
}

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

impl Walk {
    pub fn new(ctx: &CmdCtx<'_>, roots: KVec<(KBytes, KBytes)>, filters: Filters) -> Self {
        let b = ctx.live_budget();
        Self {
            stage: Stage::Root, pending: None, stack: KVec::new_in(b), roots, root: 0,
            cur_display: KBytes::new_in(b), cur_read: KBytes::new_in(b),
            cur_explicit: false, cur_linked: false, cur_literal: Kind::File, filters,
            entries_left: ctx.limits().vals[I_TRAVERSAL_ENTRIES],
        }
    }

    fn count(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        self.entries_left = self.entries_left.checked_sub(1)
            .ok_or(MemError::Limit(id_of_index(I_TRAVERSAL_ENTRIES)))?;
        if self.stack.len() as u64 > ctx.limits().vals[I_TRAVERSAL_DEPTH] {
            return Err(MemError::Limit(id_of_index(I_TRAVERSAL_DEPTH)).into());
        }
        Ok(())
    }

    fn join(parent: &[u8], name: &[u8], display: bool, b: &Budget) -> Result<KBytes, Fail> {
        if display && parent == b"." { return bytes_in(name, b).map_err(Into::into); }
        let slash = display || (!parent.is_empty() && !parent.ends_with(b"/"));
        if parent.len() + name.len() + usize::from(slash) > BLOCK { return Err(Fail::Work); }
        let mut path = bytes_in(parent, b)?;
        if slash { path.try_push(b'/')?; }
        path.try_extend_from_slice(name)?;
        Ok(path)
    }

    fn order(level: &mut Level) -> Result<bool, Fail> {
        let Some(parent) = level.sift.take() else {
            if level.build == 0 { return Ok(true); }
            level.build -= 1;
            level.sift = Some(level.build);
            return Ok(false);
        };
        let left = parent * 2 + 1;
        let Some(a) = level.children.get(left) else { return Ok(false); };
        let right = level.children.get(left + 1).is_some_and(|b| name_cmp(&b.0, &a.0).is_lt());
        let child = left + usize::from(right);
        let key = level.children.get(child).ok_or(Fail::Work)?;
        let top = level.children.get(parent).ok_or(Fail::Work)?;
        if name_cmp(&key.0, &top.0).is_lt() {
            level.children.swap(parent, child);
            level.sift = Some(child);
        }
        Ok(false)
    }

    fn pop_child(level: &mut Level) -> Option<(KBytes, Kind)> {
        let last = level.children.pop()?;
        let Some(top) = level.children.first_mut() else { return Some(last); };
        level.sift = Some(0);
        Some(core::mem::replace(top, last))
    }

    fn root(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<Next>, Fail> {
        let b = ctx.live_budget().clone();
        let Some((d, r)) = self.roots.get(self.root) else { return Ok(Some(Next::End)); };
        self.root += 1;
        let (display, read) = (bytes_in(d.as_slice(), &b)?, bytes_in(r.as_slice(), &b)?);
        self.count(ctx)?;
        ctx.charge_work(1 + display.len() as u64 + read.len() as u64)?;
        if display.as_slice() == b"-" { return Ok(Some(Next::Stdin)); }
        self.cur_display = display;
        self.cur_read = read;
        self.cur_explicit = true;
        self.cur_linked = false;
        self.cur_literal = Kind::File;
        self.pending = Some(VfsAccess::stat(ctx, &self.cur_read, false)?);
        self.stage = Stage::RootLstat;
        Ok(None)
    }

    fn take_file(&mut self, ctx: &CmdCtx<'_>) -> Next {
        let b = ctx.live_budget();
        let display = core::mem::replace(&mut self.cur_display, KBytes::new_in(b));
        let read = core::mem::replace(&mut self.cur_read, KBytes::new_in(b));
        self.stage = Stage::Child;
        Next::File { display, read }
    }

    fn decide(&mut self, ctx: &mut CmdCtx<'_>, kind: Kind) -> Result<Option<Next>, Fail> {
        let b = ctx.live_budget().clone();
        let name = self.cur_display.rsplit(|&c| c == b'/').next().unwrap_or(b"");
        let hidden = !self.cur_explicit && name.starts_with(b".");
        let discovered_link = !self.cur_explicit && self.cur_literal == Kind::Symlink;
        let mut charge = |u| ctx.charge_work(u).map_err(|_| ());
        match kind {
            Kind::Dir => {
                let excluded = !self.filters.accept_dir(name, &b, &mut charge)?;
                if hidden || excluded { self.stage = Stage::Child; return Ok(None); }
                self.pending = Some(VfsAccess::read_dir(ctx, &self.cur_read, false)?);
                self.stage = Stage::List;
                Ok(None)
            }
            Kind::File if !discovered_link && !hidden && self.filters.accept_file(name, &b, &mut charge)? => {
                Ok(Some(self.take_file(ctx)))
            }
            _ => { self.stage = Stage::Child; Ok(None) }
        }
    }

    fn enter(&mut self, ctx: &mut CmdCtx<'_>, entries: KVec<(KBytes, Kind)>) -> Result<(), Fail> {
        let b = ctx.live_budget();
        let build = entries.len() / 2;
        self.stack.try_push(Level {
            read: core::mem::replace(&mut self.cur_read, KBytes::new_in(b)),
            display: core::mem::replace(&mut self.cur_display, KBytes::new_in(b)),
            children: entries, build, sift: None, linked: self.cur_linked,
        })?;
        self.stage = Stage::Child;
        Ok(())
    }

    fn child(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<Next>, Fail> {
        let b = ctx.live_budget().clone();
        loop {
            let popped = {
                let Some(level) = self.stack.last_mut() else { self.stage = Stage::Root; return Ok(None); };
                if !Self::order(level)? { return Ok(Some(Next::Pending(CmdPoll::Yield))); }
                Self::pop_child(level).map(|(n, k)| (n, k, level.linked))
            };
            let Some((name, kind, linked_parent)) = popped else { self.stack.pop(); continue; };
            self.count(ctx)?;
            let (read, display) = {
                let level = self.stack.last().ok_or(Fail::Work)?;
                (Self::join(&level.read, &name, false, &b)?, Self::join(&level.display, &name, true, &b)?)
            };
            ctx.charge_work((read.len() + display.len()) as u64)?;
            // Linked directories list immediate regular files only (oracle one-level limit).
            if linked_parent && kind != Kind::File { continue; }
            self.cur_read = read;
            self.cur_display = display;
            self.cur_explicit = false;
            self.cur_literal = kind;
            self.cur_linked = linked_parent || kind == Kind::Symlink;
            if kind == Kind::File {
                let base = name.as_slice();
                if base.starts_with(b".") { continue; }
                let mut charge = |u| ctx.charge_work(u).map_err(|_| ());
                if !self.filters.accept_file(base, &b, &mut charge)? { continue; }
                return Ok(Some(self.take_file(ctx)));
            }
            self.pending = Some(VfsAccess::stat(ctx, &self.cur_read, true)?);
            self.stage = Stage::Stat;
            return Ok(None);
        }
    }

    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Next, Fail> {
        loop {
            if let Some(mut io) = self.pending.take() {
                match io.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => { self.pending = Some(io); return Ok(Next::Pending(poll)); }
                    VfsPoll::Ready(reply) => {
                        match (core::mem::replace(&mut self.stage, Stage::Child), reply) {
                            (Stage::RootLstat, Ok(VfsReply::Info(info))) => {
                                self.cur_literal = info.kind;
                                self.cur_linked = info.kind == Kind::Symlink;
                                self.pending = Some(VfsAccess::stat(ctx, &self.cur_read, true)?);
                                self.stage = Stage::Stat;
                            }
                            (Stage::Stat, Ok(VfsReply::Info(info))) => {
                                if let Some(next) = self.decide(ctx, info.kind)? { return Ok(next); }
                            }
                            (Stage::List, Ok(VfsReply::Entries(entries))) => self.enter(ctx, entries)?,
                            (Stage::RootLstat | Stage::Stat | Stage::List, _) => self.stage = Stage::Child,
                            (stage, _) => self.stage = stage,
                        }
                        continue;
                    }
                }
            }
            if ctx.should_yield() { return Ok(Next::Pending(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            match core::mem::replace(&mut self.stage, Stage::Child) {
                Stage::Root => if let Some(next) = self.root(ctx)? { return Ok(next); },
                Stage::Child => if let Some(next) = self.child(ctx)? { return Ok(next); },
                _ => return Err(Fail::Work),
            }
        }
    }
}

pub fn join_path(parent: &[u8], name: &[u8], display: bool, b: &Budget) -> Result<KBytes, Fail> {
    if display && parent == b"." { return bytes_in(name, b).map_err(Into::into); }
    let slash = display || (!parent.is_empty() && !parent.ends_with(b"/"));
    if parent.len() + name.len() + usize::from(slash) > BLOCK { return Err(Fail::Work); }
    let mut path = bytes_in(parent, b)?;
    if slash { path.try_push(b'/')?; }
    path.try_extend_from_slice(name)?;
    Ok(path)
}

/// Advances the incremental min-heap over the top directory's flat slice `names[start..start+len]`.
pub fn heap_step(names: &mut KVec<KBytes>, kinds: &mut KVec<u8>, meta: &mut KVec<usize>) -> Result<bool, Fail> {
    let base = meta.len().checked_sub(META_STRIDE).ok_or(Fail::Work)?;
    let (start, len, build, sift) = (meta[base], meta[base + 1], meta[base + 2], meta[base + 3]);
    if sift == SIFT_NONE {
        if build == 0 { return Ok(true); }
        meta[base + 2] = build - 1; meta[base + 3] = build - 1; return Ok(false);
    }
    meta[base + 3] = SIFT_NONE;
    let left = sift * 2 + 1;
    if left >= len { return Ok(false); }
    let a = names.get(start + left).ok_or(Fail::Work)?;
    let child = left + usize::from(left + 1 < len && names.get(start + left + 1).is_some_and(|b| name_cmp(b, a).is_lt()));
    if name_cmp(names.get(start + child).ok_or(Fail::Work)?, names.get(start + sift).ok_or(Fail::Work)?).is_lt() {
        names.as_mut_slice().swap(start + sift, start + child);
        kinds.as_mut_slice().swap(start + sift, start + child);
        meta[base + 3] = child;
    }
    Ok(false)
}
