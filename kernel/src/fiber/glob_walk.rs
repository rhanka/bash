//! Pathname expansion (L4-3): a segment-by-segment directory walk over the VFS on an explicit
//! frontier (no recursion), with the `shopt` glob options, `GLOBIGNORE` and `maxGlobOperations`.
use super::array::I_GLOB_OPS;
use super::{Fail, Fiber};
use crate::fs::{BatchOk, BatchOp, HostKind, Kind, Ok_, Op};
use crate::fiber::Outcome;
use crate::glob::{check_globstar_segments, split_globignore, CompiledGlob, GlobError, GlobOptions};
use crate::limits::{I_ARRAY_ELEMENTS, I_CALL_DEPTH};
use crate::mem::{KBytes, KVec};
use crate::util::bytes_in;

/// `true` when `pat` holds an active (unescaped) glob metacharacter.
pub(super) fn has_glob(pat: &[u8], extglob: bool) -> bool {
    let mut i = 0;
    while i < pat.len() {
        match pat[i] {
            b'\\' => i += 1,
            b'*' | b'?' => return true,
            b'[' => {
                let from = i + 1 + usize::from(matches!(pat.get(i + 1), Some(b'!' | b'^')));
                if pat.get(from + 1..).is_some_and(|rest| rest.contains(&b']')) {
                    return true;
                }
            }
            b'+' | b'@' | b'!' if extglob && pat.get(i + 1) == Some(&b'(') => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

pub(super) fn unescape(pat: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    let mut i = 0;
    while i < pat.len() {
        if pat[i] == b'\\' && i + 1 < pat.len() {
            i += 1;
        }
        out.try_push(pat[i])?;
        i += 1;
    }
    Ok(())
}

fn join(prefix: &[u8], name: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    out.try_extend_from_slice(prefix)?;
    if !prefix.is_empty() && !prefix.ends_with(b"/") {
        out.try_push(b'/')?;
    }
    Ok(out.try_extend_from_slice(name)?)
}

impl Fiber {
    fn path_opts(&self, dotglob: bool, nocase: bool) -> GlobOptions {
        let depth = self.shell.lim.vals[I_CALL_DEPTH].min(u32::MAX as u64) as u32;
        GlobOptions { extglob: self.shopt.extglob, nocase, pathname: true, dotglob, max_extglob_depth: depth }
    }

    fn glob_match(&self, g: &CompiledGlob, name: &[u8]) -> Result<bool, Fail> {
        let mut work = |u: u64| self.charge_work(u).map_err(|_| ());
        match g.is_match(name, &self.scratch, &mut work) {
            Ok(m) => Ok(m),
            Err(GlobError::Mem(e)) => Err(e.into()),
            Err(GlobError::FuelExhausted) => Err(Fail::Work),
            Err(_) => Ok(false),
        }
    }

    fn glob_tick(&mut self) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_GLOB_OPS];
        self.vm.glob_ops += 1;
        if self.vm.glob_ops > cap {
            return Err(Fail::GlobLimit(cap));
        }
        self.charge_work(1)
    }

    /// Replaces each field `vals[start..]` whose pattern `pats[i]` holds a glob by its sorted
    /// matches, applying `nullglob` / `failglob`.
    pub(super) fn glob_fields(&mut self, vals: &mut KVec<KBytes>, start: usize, pats: &[KBytes]) -> Result<(), Fail> {
        let mut tail = KVec::new_in(&self.live);
        while vals.len() > start {
            tail.try_push(vals.pop().expect("field"))?;
        }
        for (pat, val) in pats.iter().zip(tail.as_mut_slice().iter_mut().rev()) {
            let val = core::mem::replace(val, KBytes::new_in(&self.live));
            if !has_glob(pat, self.shopt.extglob) {
                vals.try_push(val)?;
                continue;
            }
            let before = vals.len();
            self.glob_walk(pat, vals)?;
            if vals.len() == before {
                if self.shopt.failglob {
                    return Err(Fail::Failglob(val));
                }
                if !self.shopt.nullglob {
                    vals.try_push(val)?;
                }
            }
            if vals.len() as u64 > self.shell.lim.vals[I_ARRAY_ELEMENTS] {
                return Err(Fail::Arguments);
            }
        }
        Ok(())
    }

    /// Appends the sorted matches of `pat`. A `**` walk past `maxGlobOperations` matches nothing.
    pub(super) fn glob_walk(&mut self, pat: &[u8], out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let globstar = self.shopt.globstar;
        if globstar && check_globstar_segments(pat).is_err() {
            return Err(Fail::GlobStarsCap);
        }
        let mut segs = KVec::new_in(&self.scratch);
        for seg in pat.split(|&c| c == b'/').filter(|s| !s.is_empty()) {
            segs.try_push(seg)?;
        }
        let deep = globstar && segs.iter().any(|s| *s == b"**");
        let mut found = KVec::new_in(&self.live);
        match self.walk(pat, &segs, &mut found) {
            Err(Fail::GlobLimit(_)) if deep => return Ok(()),
            r => r?,
        }
        self.glob_ignore(&mut found)?;
        found.as_mut_slice().sort_unstable_by(|a, b| a.as_slice().cmp(b.as_slice()));
        let base = out.len();
        for m in found.as_mut_slice() {
            if out.len() == base || out.last().is_some_and(|l| l.as_slice() != m.as_slice()) {
                out.try_push(core::mem::replace(m, KBytes::new_in(&self.live)))?;
            }
        }
        Ok(())
    }

    fn walk(&mut self, pat: &[u8], segs: &[&[u8]], found: &mut KVec<KBytes>) -> Result<(), Fail> {
        let ignore = self.env.get(b"GLOBIGNORE").is_some_and(|e| !e.value.is_empty());
        let dotglob = self.shopt.dotglob || ignore;
        let dots = !self.shopt.globskipdots && !ignore;
        let dir_only = pat.ends_with(b"/");
        let root = bytes_in(if pat.starts_with(b"/") { b"/" } else { b"" }, &self.live)?;
        let mut frontier = KVec::new_in(&self.live);
        frontier.try_push((root, 0usize))?;
        while let Some((prefix, i)) = frontier.pop() {
            let Some(&seg) = segs.get(i) else { continue };
            let last = i + 1 == segs.len();
            let star = self.shopt.globstar && seg == b"**";
            if star && !last {
                frontier.try_push((bytes_in(&prefix, &self.live)?, i + 1))?;
            }
            if !star && !has_glob(seg, self.shopt.extglob) {
                let mut path = KBytes::new_in(&self.live);
                let mut lit = KBytes::new_in(&self.scratch);
                unescape(seg, &mut lit)?;
                join(&prefix, &lit, &mut path)?;
                self.glob_tick()?;
                match self.glob_kind(&path, last)? {
                    Some(k) if last && (!dir_only || k == Kind::Dir) => found.try_push(self.with_slash(path, dir_only)?)?,
                    Some(Kind::Dir) if !last => frontier.try_push((path, i + 1))?,
                    _ => {}
                }
                continue;
            }
            let g = if star { None } else {
                // A leading `!` negates a bracket in a pathname (`[!x]` is `[^x]`).
                let mut neg = KBytes::new_in(&self.scratch);
                let mut j = 0;
                while let Some(&c) = seg.get(j) {
                    neg.try_push(c)?;
                    j += 1;
                    match (c, seg.get(j)) {
                        (b'\\', Some(&n)) => neg.try_push(n)?,
                        (b'[', Some(b'!')) => neg.try_push(b'^')?,
                        _ => continue,
                    }
                    j += 1;
                }
                match CompiledGlob::compile(&neg, self.path_opts(dotglob, self.shopt.nocaseglob), &self.scratch) {
                    Ok(g) => Some(g),
                    Err(GlobError::Mem(e)) => return Err(e.into()),
                    Err(_) => continue,
                }
            };
            let Some(entries) = self.glob_readdir(&prefix)? else { continue };
            let synth: &[&[u8]] = if dots && seg.starts_with(b".") { &[b".", b".."] } else { &[] };
            let names = synth.iter().map(|n| (*n, Kind::Dir)).chain(entries.iter().map(|(n, k)| (n.as_slice(), *k)));
            for (name, kind) in names {
                self.glob_tick()?;
                let hit = match &g {
                    Some(g) => self.glob_match(g, name)?,
                    None => dotglob || !name.starts_with(b"."),
                };
                if !hit {
                    continue;
                }
                let mut path = KBytes::new_in(&self.live);
                join(&prefix, name, &mut path)?;
                let is_dir = kind == Kind::Dir || (kind == Kind::Symlink && !star && self.glob_kind(&path, false)? == Some(Kind::Dir));
                if star && is_dir && name != b"." && name != b".." {
                    frontier.try_push((bytes_in(&path, &self.live)?, i))?;
                }
                if last && (!dir_only || is_dir) {
                    found.try_push(self.with_slash(path, dir_only)?)?;
                } else if !last && !star && is_dir {
                    frontier.try_push((path, i + 1))?;
                }
            }
        }
        Ok(())
    }

    fn with_slash(&self, mut path: KBytes, dir_only: bool) -> Result<KBytes, Fail> {
        if dir_only {
            path.try_push(b'/')?;
        }
        Ok(path)
    }

    fn glob_path(&self, display: &[u8]) -> Option<KBytes> {
        let rel = if display.is_empty() { b".".as_slice() } else { display };
        self.shell.root.resolve(&self.cwd, rel).ok()
    }

    /// The kind of a path (`lstat` for a terminal segment, else `stat`), `None` when missing.
    /// On a host mount it comes from the parent listing, a symlink counting as a directory.
    fn glob_kind(&mut self, display: &[u8], lstat: bool) -> Result<Option<Kind>, Fail> {
        let Some(path) = self.glob_path(display) else { return Ok(None) };
        if self.shell.root.resolve_host_mount(&path).is_some() {
            let cut = display.iter().rposition(|&c| c == b'/');
            let (parent, name) = match cut {
                Some(0) => (b"/".as_slice(), &display[1..]),
                Some(i) => (&display[..i], &display[i + 1..]),
                None => (b"".as_slice(), display),
            };
            if name.is_empty() || name == b"." || name == b".." {
                return Ok(self.glob_readdir(display)?.map(|_| Kind::Dir));
            }
            let Some(list) = self.glob_readdir(parent)? else { return Ok(None) };
            let kind = list.iter().find(|(n, _)| n.as_slice() == name).map(|(_, k)| *k);
            return Ok(kind.map(|k| if k == Kind::Symlink && !lstat { Kind::Dir } else { k }));
        }
        Ok(match self.shell.root.op(if lstat { Op::Lstat(&path) } else { Op::Stat(&path) }) {
            Ok(Ok_::Info(st)) => Some(st.kind),
            _ => None,
        })
    }

    /// A directory listing; on a host mount it comes from `vm.glob_cache`, and a missing entry
    /// is `Fail::GlobHost` with the `FsBatch` request in `vm.host_req`.
    fn glob_readdir(&mut self, display: &[u8]) -> Result<Option<KVec<(KBytes, Kind)>>, Fail> {
        let Some(path) = self.glob_path(display) else { return Ok(None) };
        self.charge_work(1 + (path.len() / super::BYTE_CHUNK) as u64)?;
        if let Some((mount, rest)) = self.shell.root.resolve_host_mount(&path) {
            let Some((_, cached)) = self.vm.glob_cache.iter().find(|(p, _)| p.as_slice() == path.as_slice()) else {
                let mut ops = KVec::new_in(&self.live);
                ops.try_push(BatchOp::ReadDir(bytes_in(rest, &self.live)?))?;
                let Ok(req) = self.host_fs_batch(mount, ops) else { return Ok(None) };
                self.vm.host_req = Some(req);
                self.vm.glob_miss = Some(path);
                return Err(Fail::GlobHost);
            };
            let Some(list) = cached else { return Ok(None) };
            let mut out = KVec::new_in(&self.live);
            for (name, kind) in list.iter() {
                self.charge_work(1)?;
                out.try_push((bytes_in(name, &self.live)?, *kind))?;
            }
            return Ok(Some(out));
        }
        Ok(match self.shell.root.op(Op::ReadDir(&path)) {
            Ok(Ok_::Entries(list)) => Some(list),
            _ => None,
        })
    }

    /// Caches the listing a glob walk waits on; an unreadable directory lists as missing.
    pub(super) fn complete_glob(&mut self, o: Outcome<'_>) -> Result<Option<(super::Pending, crate::fiber::HostReq)>, Fail> {
        let path = self.vm.glob_miss.take().ok_or(Fail::Unsupported("glob: unexpected host reply"))?;
        let mut list = None;
        if let Outcome::Fs(batch) = o {
            if let Some(Ok(BatchOk::Entries(es))) = batch.at(0) {
                let mut out = KVec::new_in(&self.live);
                for i in 0..es.len() {
                    let Some((name, kind)) = es.at(i) else { continue };
                    self.charge_work(1)?;
                    let kind = match kind {
                        HostKind::File => Kind::File,
                        HostKind::Directory => Kind::Dir,
                        HostKind::Symlink => Kind::Symlink,
                    };
                    out.try_push((bytes_in(name, &self.live)?, kind))?;
                }
                list = Some(out);
            }
        }
        self.vm.glob_cache.try_push((path, list))?;
        Ok(None)
    }

    /// Drops the matches of a `GLOBIGNORE` pattern (`*` never crosses `/`).
    fn glob_ignore(&mut self, found: &mut KVec<KBytes>) -> Result<(), Fail> {
        let Some(raw) = self.env.get(b"GLOBIGNORE").filter(|e| !e.value.is_empty()) else { return Ok(()) };
        let raw = bytes_in(&raw.value, &self.scratch)?;
        let mut globs = KVec::new_in(&self.scratch);
        for item in split_globignore(&raw, &self.scratch)?.iter() {
            match CompiledGlob::compile(item, self.path_opts(true, false), &self.scratch) {
                Ok(g) => globs.try_push(g)?,
                Err(GlobError::Mem(e)) => return Err(e.into()),
                Err(_) => {}
            }
        }
        let mut kept = 0;
        for i in 0..found.len() {
            let mut drop = false;
            for g in globs.iter() {
                drop = drop || self.glob_match(g, &found[i])?;
            }
            if !drop {
                found.as_mut_slice().swap(kept, i);
                kept += 1;
            }
        }
        found.truncate(kept);
        Ok(())
    }
}
