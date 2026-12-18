//! R3 selects candidates without reading their contents. R5 handles stdin before
//! starting a walk and owns binary detection, --files delimiters and status.
use super::rg_args::Options;
use super::rg_ignore::{Cursor, Rules, Source, Work};
use crate::cmd::{cmd_ls::name_cmp, CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{Code, Kind, Stat};
use crate::limits::{id_of_index, I_INPUT_BYTES, I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::mem::{Budget, KBytes, KChunks, KMap, KVec, MemError};
use crate::util::bytes_in;
use core::ops::ControlFlow;
use core::task::Poll;

pub struct Candidate {
    pub display: KBytes,
    pub read: KBytes,
    pub explicit: bool,
}

pub enum Next {
    Pending(CmdPoll),
    File(Candidate),
    End,
}

// Bound a synchronous path operation and an R7 rule to one short byte string.
const BLOCK: usize = 4096;

fn join(parent: &[u8], name: &[u8], budget: &Budget) -> Result<KBytes, Fail> {
    let slash = !parent.is_empty() && !parent.ends_with(b"/");
    if parent.len() + name.len() + usize::from(slash) > BLOCK {
        return Err(Fail::Work);
    }
    let mut path = bytes_in(parent, budget)?;
    if slash { path.try_push(b'/')?; }
    path.try_extend_from_slice(name)?;
    Ok(path)
}

type Entries = KVec<(KBytes, Kind)>;

struct Directory {
    path: Candidate,
    cutoff: usize,
    base: usize,
    id: (u64, u64),
    children: Paths,
    rules: u8,
}

enum Entry {
    Child(KBytes, Kind),
    File(Candidate),
}

impl Entry {
    fn key(&self) -> &[u8] {
        match self {
            Self::Child(name, _) => name,
            Self::File(file) => &file.display,
        }
    }
}

// Directory names for --sort none, full display paths for default and --sort path.
struct Paths {
    entries: KVec<Entry>,
    // Heapify backwards, then remove one minimum at a time. Each call does
    // at most two name comparisons, including for reverse-ordered mounts.
    build: usize,
    sift: Option<usize>,
}

impl Paths {
    fn new(b: &Budget) -> Self {
        Self { entries: KVec::new_in(b), build: 0, sift: None }
    }

    fn push(&mut self, ctx: &mut CmdCtx<'_>, entry: Entry) -> Result<(), Fail> {
        let passes = 1 + u64::from(self.entries.len().checked_ilog2().unwrap_or(0));
        ctx.charge_work(passes * (1 + entry.key().len() as u64))?;
        self.entries.try_push(entry)?;
        self.build = self.entries.len() / 2;
        Ok(())
    }

    fn order(&mut self) -> Result<bool, Fail> {
        let Some(parent) = self.sift.take() else {
            if self.build == 0 { return Ok(true); }
            self.build -= 1;
            self.sift = Some(self.build);
            return Ok(false);
        };
        let left = parent * 2 + 1;
        let Some(a) = self.entries.get(left) else { return Ok(false) };
        let right_first = self.entries.get(left + 1).is_some_and(|b| name_cmp(b.key(), a.key()).is_lt());
        let child = left + usize::from(right_first);
        let key = self.entries.get(child).ok_or(Fail::Work)?;
        let top = self.entries.get(parent).ok_or(Fail::Work)?;
        if name_cmp(key.key(), top.key()).is_lt() {
            self.entries.swap(parent, child);
            self.sift = Some(child);
        }
        Ok(false)
    }

    fn pop(&mut self) -> Option<Entry> {
        let last = self.entries.pop()?;
        let Some(top) = self.entries.first_mut() else { return Some(last) };
        self.sift = Some(0);
        Some(core::mem::replace(top, last))
    }
}

impl Directory {
    fn add(&mut self, ctx: &mut CmdCtx<'_>, name: &[u8], kind: Kind, opts: &Options) -> Result<(), Fail> {
        if name.len() > BLOCK { return Err(Fail::Work); }
        if matches!(name, b"" | b"." | b"..") || name.contains(&b'/') || name.contains(&0) {
            return Ok(());
        }
        if kind == Kind::Symlink && !opts.flags.follow { return Ok(()); }
        if !opts.flags.no_ignore && kind != Kind::Dir {
            self.rules |= match name {
                b".gitignore" => 1,
                b".ignore" => 2,
                _ => 0,
            };
        }
        if !opts.flags.no_ignore || opts.flags.hidden || !name.starts_with(b".") {
            let child = Entry::Child(bytes_in(name, ctx.live_budget())?, kind);
            self.children.push(ctx, child)?;
        }
        Ok(())
    }
}

enum Stage {
    Globs(usize),
    Next,
    Emit,
    Scope(usize, Option<Stat>),
    Filter(usize, Option<Cursor>, Option<Stat>),
    Glob(Cursor),
    Local(KBytes),
    Copy(Entries),
    Load,
    Lines(KChunks, u64),
}

enum Request {
    Stat,
    Resolve(Stat),
    LinkTarget,
    List,
    Ignore,
}

pub struct Walk {
    stage: Stage,
    pending: Option<(Request, VfsAccess)>,
    stack: KVec<Directory>,
    files: Paths,
    visited: KMap<(u64, u64), ()>,
    root: usize,
    prefix: usize,
    current: Option<Candidate>,
    ignores: KVec<Rules>,
    cwd_pending: u8,
    ancestor: usize,
    // Keep discovered files for later operands. Only matching scopes stay active.
    known: KMap<KBytes, (usize, usize)>,
    active: KVec<(usize, usize)>,
    visible: bool,
    logical: KBytes,
    globs: Rules,
    work: Work,
    entries_left: u64,
    input_left: u64,
}

impl Walk {
    pub fn new(ctx: &CmdCtx<'_>) -> Self {
        let b = ctx.live_budget();
        Self {
            stage: Stage::Globs(0), pending: None, stack: KVec::new_in(b),
            files: Paths::new(b), visited: KMap::new_in(b), root: 0, prefix: 0, current: None,
            cwd_pending: 3, ancestor: ctx.cwd().len(), known: KMap::new_in(b),
            active: KVec::new_in(b), visible: false,
            logical: KBytes::new_in(b),
            ignores: KVec::new_in(b), globs: Rules::new(Source::Glob, b),
            work: Work::new(ctx.limits()),
            entries_left: ctx.limits().vals[I_TRAVERSAL_ENTRIES],
            input_left: ctx.limits().vals[I_INPUT_BYTES],
        }
    }

    fn count(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        self.work.visit()?;
        self.entries_left = self.entries_left.checked_sub(1)
            .ok_or(MemError::Limit(id_of_index(I_TRAVERSAL_ENTRIES)))?;
        if self.stack.len() as u64 > ctx.limits().vals[I_TRAVERSAL_DEPTH] {
            return Err(MemError::Limit(id_of_index(I_TRAVERSAL_DEPTH)).into());
        }
        Ok(())
    }

    // Keep the traversal stages out of the poll loop and the search frame (R6).
    #[inline(never)]
    fn root(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options) -> Result<bool, Fail> {
        let raw = match opts.roots().get(self.root) {
            Some(&loc) => opts.value(loc),
            None if self.root == 0 => b".",
            None => return Ok(false),
        };
        self.root += 1;
        self.count(ctx)?;
        if raw.len() > BLOCK || ctx.cwd().len() > BLOCK { return Err(Fail::Work); }
        ctx.charge_work(1 + raw.len() as u64)?;
        if matches!(raw, b"-" | b"") || raw.contains(&0) { return Ok(true); }
        let read = ctx.vfs().resolve(ctx.cwd(), raw).map_err(|_| MemError::Ceiling)?;
        if read.len() > BLOCK { return Err(Fail::Work); }
        let display = if raw == b"." { &b""[..] } else { raw };
        self.prefix = display.len() + usize::from(!display.is_empty() && !display.ends_with(b"/"));
        // Explicit operands follow links. Only discovered links require -L.
        self.pending = Some((Request::Stat, VfsAccess::stat(ctx, &read, true)?));
        self.current = Some(Candidate {
            display: bytes_in(display, ctx.live_budget())?,
            read: bytes_in(&read, ctx.live_budget())?, explicit: true,
        });
        Ok(true)
    }

    #[inline(never)]
    fn child(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options) -> Result<(), Fail> {
        let dir = self.stack.last_mut().ok_or(Fail::Work)?;
        if !dir.children.order()? { return Ok(()); }
        let Some(Entry::Child(name, kind)) = dir.children.pop() else {
            if opts.flags.follow { self.visited.remove(&dir.id); }
            self.stack.pop();
            return Ok(());
        };
        ctx.charge_work((dir.path.read.len() + dir.path.display.len() + name.len()) as u64)?;
        let display = join(&dir.path.display, &name, ctx.live_budget())?;
        let read = join(&dir.path.read, &name, ctx.live_budget())?;
        if kind == Kind::File {
            self.stage = Stage::Scope(0, None);
        } else {
            self.pending = Some((Request::Stat, VfsAccess::stat(ctx, &read, opts.flags.follow)?));
        }
        self.current = Some(Candidate { display, read, explicit: false });
        Ok(())
    }
}

impl Walk {
    fn enter(&mut self, ctx: &CmdCtx<'_>, opts: &Options, info: Stat) -> Result<(), Fail> {
        if opts.flags.max_depth.is_some_and(|max| self.stack.len() as u64 >= max) {
            return Ok(());
        }
        // Only ancestors form cycles. A sibling alias is a separate display path.
        let id = (info.dev, info.ino);
        if opts.flags.follow && self.visited.try_insert(id, ())?.is_some() { return Ok(()); }
        let path = self.current.take().ok_or(Fail::Work)?;
        // Only use the incremental local cursor for a confirmed local directory.
        // Mounts keep their path and go through the normal VFS routing.
        if ctx.vfs().resolve_host_mount(&path.read).is_none()
            && ctx.vfs().stat_normalized(&path.read)
                .is_ok_and(|s| (s.dev, s.ino) == (info.dev, info.ino))
        {
            self.stage = Stage::Local(join(&path.read, b"", ctx.live_budget())?);
        } else {
            self.pending = Some((Request::List, VfsAccess::read_dir(ctx, &path.read, false)?));
        }
        self.stack.try_push(Directory {
            path, id, cutoff: self.active.len(), base: self.logical.len(),
            children: Paths::new(ctx.live_budget()), rules: 0,
        })?;
        Ok(())
    }

    // scan_dir starts inclusively. A NUL after a complete key moves past
    // that key without skipping siblings that share a prefix. Skip whole
    // descendant ranges by advancing past the child slash (ASCII 47).
    #[inline(never)]
    fn local(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, key: KBytes) -> Result<(), Fail> {
        let dir = self.stack.last().ok_or(Fail::Work)?;
        let path = dir.path.read.as_slice();
        let offset = path.len() + usize::from(path != b"/");
        let mut next = None;
        let mut item = None;
        let scan = ctx.vfs().scan_dir(path, Some(&key), false, |k, entry| {
            if k.starts_with(path) && (path == b"/" || k.get(path.len()) == Some(&b'/')) {
                let tail = k.get(offset..).ok_or(Code::Invalid)?;
                let end = tail.iter().take(BLOCK).position(|&b| b == b'/')
                    .map_or(k.len(), |n| offset + n);
                if end > BLOCK { return Err(Code::TooLarge); }
                let head = k.get(..end).ok_or(Code::Invalid)?;
                let after = if end < k.len() { b'/' + 1 } else { 0 };
                next = Some((bytes_in(head, ctx.live_budget()), after));
                item = entry.map(|(_, kind)| kind);
            }
            Ok::<_, Code>(ControlFlow::Break(()))
        });
        match scan {
            Err(Code::NoSpace) => return Err(MemError::Ceiling.into()),
            Err(Code::TooLarge) => return Err(Fail::Work),
            _ => {}
        }
        let Some((found, after)) = next else {
            self.stage = Stage::Load;
            return Ok(());
        };
        let mut found = found?;
        ctx.charge_work(1 + found.len() as u64)?;
        if let Some(kind) = item {
            let name = found.get(offset..).ok_or(Fail::Work)?;
            self.add(ctx, opts, name, kind)?;
        } else {
            self.work.visit()?;
        }
        found.try_push(after)?;
        self.stage = Stage::Local(found);
        Ok(())
    }

    fn add(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, name: &[u8], kind: Kind) -> Result<(), Fail> {
        self.count(ctx)?;
        let dir = self.stack.last_mut().ok_or(Fail::Work)?;
        dir.add(ctx, name, kind, opts)?;
        if dir.rules != 0 && self.known.contains_key(&self.logical) { dir.rules = 0; }
        Ok(())
    }

    #[inline(never)]
    fn load(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let (base, pending) = match self.stack.last_mut() {
            Some(dir) => {
                if dir.rules == 0 { return Ok(()); }
                (dir.path.read.as_slice(), &mut dir.rules)
            }
            None => {
                let cwd = ctx.cwd().get(..self.ancestor).ok_or(Fail::Work)?;
                if self.cwd_pending == 0 {
                    if self.ancestor <= 1 { return Ok(()); }
                    self.ancestor = cwd.iter().rposition(|&b| b == b'/').ok_or(Fail::Work)?.max(1);
                    self.cwd_pending = 3;
                }
                (cwd.get(..self.ancestor).ok_or(Fail::Work)?, &mut self.cwd_pending)
            }
        };
        let name: &[u8] = if *pending & 1 != 0 { b".gitignore" } else { b".ignore" };
        *pending &= *pending - 1;
        let path = join(base, name, ctx.live_budget())?;
        ctx.charge_work(path.len() as u64)?;
        self.pending = Some((Request::Ignore, VfsAccess::read_all_metered(ctx, &path, self.input_left)?));
        Ok(())
    }

    #[inline(never)]
    fn line(&mut self, ctx: &mut CmdCtx<'_>, data: KChunks, pos: u64) -> Result<(), Fail> {
        if pos >= data.len() {
            self.stage = Stage::Load;
            return Ok(());
        }
        let mut buf = [0; BLOCK + 1];
        let n = data.read_at(pos, &mut buf);
        let part = buf.get(..n).ok_or(Fail::Work)?;
        let line = part.split(|&b| b == b'\n').next().ok_or(Fail::Work)?;
        self.work.visit()?;
        ctx.charge_work(n.div_ceil(BYTE_CHUNK) as u64)?;
        self.ignores.last_mut().ok_or(Fail::Work)?.push(line, 0, &mut |n| ctx.charge_work(n).map_err(|_| ()))?;
        self.stage = Stage::Lines(data, pos + line.len() as u64 + 1);
        Ok(())
    }
}

impl Walk {
    fn resolved(&mut self, ctx: &CmdCtx<'_>, path: &[u8], local: Option<Stat>) -> Result<(), Fail> {
        if path.len() > BLOCK { return Err(Fail::Work); }
        if ctx.vfs().resolve_host_mount(path).is_some() {
            // A local mount point's metadata does not describe the host object.
            self.pending = Some((Request::Stat, VfsAccess::stat(ctx, path, true)?));
        } else if let Some(info) = local {
            self.stage = Stage::Scope(0, Some(info));
        } else {
            return Ok(()); // Dangling local link.
        }
        self.current.as_mut().ok_or(Fail::Work)?.read = bytes_in(path, ctx.live_budget())?;
        Ok(())
    }

    #[inline(never)]
    fn reply(&mut self, ctx: &CmdCtx<'_>, req: Request, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match (req, reply) {
            (_, Err(Code::NoSpace)) => return Err(MemError::Ceiling.into()),
            (_, Err(Code::TooLarge)) => return Err(Fail::Input),
            (Request::Stat, Ok(VfsReply::Info(info))) if info.kind != Kind::Symlink => {
                let path = &self.current.as_ref().ok_or(Fail::Work)?.read;
                if ctx.vfs().resolve_host_mount(path).is_none()
                    && ctx.vfs().stat_normalized(b"/").is_ok_and(|s| s.dev == info.dev)
                    && !ctx.vfs().stat_normalized(path).is_ok_and(|s| s.ino == info.ino)
                {
                    self.pending = Some((Request::Resolve(info), VfsAccess::real_path(ctx, path)?));
                } else {
                    self.stage = Stage::Scope(0, Some(info));
                }
            }
            // A virtual mount need not have a local directory at its root. In
            // that case a local stat cannot follow the last link into the mount.
            (Request::Stat, Err(Code::NotFound)) => {
                let path = &self.current.as_ref().ok_or(Fail::Work)?.read;
                if ctx.vfs().resolve_host_mount(path).is_none()
                    && ctx.vfs().stat_normalized(path).is_ok_and(|s| s.kind == Kind::Symlink)
                {
                    self.pending = Some((Request::LinkTarget, VfsAccess::read_link(ctx, path)?));
                }
            }
            (Request::LinkTarget, Ok(VfsReply::Path(target))) => {
                if target.len() > BLOCK { return Err(Fail::Work); }
                let file = self.current.as_ref().ok_or(Fail::Work)?;
                let parent = file.read.rsplitn(2, |&b| b == b'/').nth(1).ok_or(Fail::Work)?;
                let path = ctx.vfs().resolve(parent, &target).map_err(|_| MemError::Ceiling)?;
                self.resolved(ctx, &path, None)?;
            }
            (Request::Resolve(info), Ok(VfsReply::Path(path))) => self.resolved(ctx, &path, Some(info))?,
            (Request::List, Ok(VfsReply::Entries(list))) => self.stage = Stage::Copy(list),
            (Request::Ignore, Ok(VfsReply::Bytes(data))) => {
                self.input_left = self.input_left.checked_sub(data.len()).ok_or(Fail::Input)?;
                // Negation can undo an exclusion only within the same ignore file.
                let index = self.ignores.len();
                let base = if let Some(dir) = self.stack.last_mut() {
                    self.active.try_push((dir.base, index))?;
                    dir.cutoff += 1;
                    self.logical.as_slice()
                } else { ctx.cwd().get(..self.ancestor).ok_or(Fail::Work)? };
                if let Some(range) = self.known.get_mut(base) {
                    range.1 = index + 1;
                } else {
                    self.known.try_insert(bytes_in(base, ctx.live_budget())?, (index, index + 1))?;
                }
                self.ignores.try_push(Rules::new(Source::Ignore, ctx.live_budget()))?;
                self.stage = Stage::Lines(data, 0);
            }
            (Request::Ignore, _) => self.stage = Stage::Load,
            _ => {} // Missing or inaccessible root, dangling link or unreadable directory.
        }
        Ok(())
    }

    #[inline(never)]
    fn scope(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, mut end: usize, info: Option<Stat>) -> Result<(), Fail> {
        if end == 0 {
            let path = self.current.as_ref().ok_or(Fail::Work)?;
            self.visible = path.explicit || opts.flags.hidden
                || !path.display.rsplit(|&b| b == b'/').next().ok_or(Fail::Work)?.starts_with(b".");
            let parent = self.stack.last();
            self.active.truncate(parent.map_or(0, |d| d.cutoff));
            end = parent.map_or(1, |d| d.base + 1);
            // Normalize dots before matching but retain link names, unlike the read path.
            if !opts.flags.no_ignore && (!self.known.is_empty() || info.is_some_and(|s| s.kind == Kind::Dir)) {
                ctx.charge_work((ctx.cwd().len() + path.display.len()) as u64)?;
                let absolute = ctx.vfs().resolve(ctx.cwd(), &path.display).map_err(|_| MemError::Ceiling)?;
                if absolute.len() > BLOCK { return Err(Fail::Work); }
                self.logical.clear();
                self.logical.try_extend_from_slice(&absolute)?;
            }
        }
        // The oracle uses textual prefixes, including /src for /src2.
        if self.active.len() < self.ignores.len() && end <= self.logical.len() {
            ctx.charge_work(end as u64)?;
            if let Some(&(first, stop)) = self.known.get(self.logical.get(..end).ok_or(Fail::Work)?) {
                for index in first..stop { self.active.try_push((end, index))?; }
            }
            self.stage = Stage::Scope(end + 1, info);
        } else {
            self.stage = Stage::Filter(0, None, info);
        }
        Ok(())
    }

    #[inline(never)]
    fn filter(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, index: usize,
              cursor: Option<Cursor>, info: Option<Stat>) -> Result<(), Fail> {
        let path = self.current.as_ref().ok_or(Fail::Work)?;
        let dir = info.filter(|s| s.kind == Kind::Dir);
        if let Some(stat) = dir.filter(|_| path.explicit) { return self.enter(ctx, opts, stat); }
        if let Some(&(end, file)) = self.active.get(index) {
            let rules = self.ignores.get(file).ok_or(Fail::Work)?;
            let tail = self.logical.get(end..).ok_or(Fail::Work)?;
            let relative = tail.strip_prefix(b"/").unwrap_or(tail);
            let mut cursor = cursor.unwrap_or_else(|| rules.start());
            match rules.poll(ctx, &mut cursor, relative, dir.is_some(), &mut self.work)? {
                Poll::Pending => self.stage = Stage::Filter(index, Some(cursor), info),
                Poll::Ready(Some(false)) => {}
                Poll::Ready(hit) => {
                    self.visible |= hit.is_some();
                    self.stage = Stage::Filter(index + 1, None, info);
                }
            }
            return Ok(());
        }
        if !self.visible { return Ok(()); }
        if let Some(stat) = dir {
            return self.enter(ctx, opts, stat);
        }
        let name = path.display.rsplit(|&b| b == b'/').next().ok_or(Fail::Work)?;
        if opts.types.accepts(name) { self.stage = Stage::Glob(self.globs.start()); }
        Ok(())
    }

    /// Pass back the outcome of Pending(Host). Keep the same parsed options
    /// until End. A File transfers both byte strings to the consumer.
    #[inline(never)]
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, mut outcome: Option<Outcome<'_>>)
        -> Result<Next, Fail>
    {
        loop {
            if let Some((req, mut io)) = self.pending.take() {
                match io.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => {
                        self.pending = Some((req, io));
                        return Ok(Next::Pending(poll));
                    }
                    VfsPoll::Ready(reply) => self.reply(ctx, req, reply)?,
                }
                continue;
            }
            if ctx.should_yield() { return Ok(Next::Pending(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            match core::mem::replace(&mut self.stage, Stage::Next) {
                Stage::Globs(i) => {
                    if let Some(&loc) = opts.globs.get(i) {
                        self.globs.push(opts.value(loc), 0, &mut |n| ctx.charge_work(n).map_err(|_| ()))?;
                        self.stage = Stage::Globs(i + 1);
                    } else if !opts.flags.no_ignore {
                        self.stage = Stage::Load;
                    }
                }
                Stage::Next if self.stack.is_empty() => {
                    if !self.root(ctx, opts)? { self.stage = Stage::Emit; }
                }
                Stage::Emit => {
                    self.stage = Stage::Emit;
                    if self.files.order()? {
                        return Ok(match self.files.pop() {
                            Some(Entry::File(file)) => Next::File(file),
                            None => Next::End,
                            _ => return Err(Fail::Work),
                        });
                    }
                }
                Stage::Next => self.child(ctx, opts)?,
                Stage::Local(key) => self.local(ctx, opts, key)?,
                Stage::Copy(mut list) => {
                    if let Some((name, kind)) = list.pop() {
                        self.add(ctx, opts, &name, kind)?;
                        self.stage = Stage::Copy(list);
                    } else {
                        self.stage = Stage::Load;
                    }
                }
                Stage::Load => self.load(ctx)?,
                Stage::Lines(data, pos) => self.line(ctx, data, pos)?,
                Stage::Scope(end, info) => self.scope(ctx, opts, end, info)?,
                Stage::Filter(i, cursor, stat) => self.filter(ctx, opts, i, cursor, stat)?,
                Stage::Glob(mut cursor) => {
                    let file = self.current.as_ref().ok_or(Fail::Work)?;
                    let start = if file.explicit { 0 } else { self.prefix };
                    let path = file.display.get(start..).ok_or(Fail::Work)?;
                    match self.globs.poll(ctx, &mut cursor, path, false, &mut self.work)? {
                        Poll::Pending => self.stage = Stage::Glob(cursor),
                        Poll::Ready(hit) if hit.unwrap_or(self.globs.default_include()) => {
                            let file = self.current.take().ok_or(Fail::Work)?;
                            if opts.flags.sort.is_some_and(|loc| opts.value(loc) == b"none") {
                                return Ok(Next::File(file));
                            }
                            self.files.push(ctx, Entry::File(file))?;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::rg_args::{Scan, Scanner};
    use crate::cmd::{dyn_frame, CmdFrame};
    use crate::fiber::{CancelReason, Fiber, HostReq, Opts, Status, Step};
    use crate::fs::{Op, Vfs};
    use crate::mem::{KBox, KRc, LimitId};
    use crate::shell::{Config, Shell, G_HOST_FS};

    type Check<T = ()> = Result<T, &'static str>;

    struct Probe {
        opts: Options,
        scanner: Scanner,
        walk: Option<Walk>,
        any: bool,
        show_read: bool,
    }

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut out: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            if self.walk.is_none() {
                match self.scanner.poll(ctx, &mut self.opts)? {
                    Scan::Ready => self.walk = Some(Walk::new(ctx)),
                    Scan::Yield => return Ok(CmdPoll::Yield),
                    _ => return Err(Fail::Arguments),
                }
            }
            let walk = self.walk.as_mut().ok_or(Fail::Work)?;
            loop {
                match walk.poll(ctx, &self.opts, out.take())? {
                    Next::Pending(p) => return Ok(p),
                    Next::End => return Ok(CmdPoll::Done(i32::from(!self.any))),
                    Next::File(f) => {
                        self.any = true;
                        ctx.stdout(&f.display)?;
                        if self.show_read { ctx.stdout(b"=")?; ctx.stdout(&f.read)?; }
                        ctx.stdout(if self.opts.flags.null { b"\0" } else { b"\n" })?;
                    }
                }
            }
        }
    }

    fn probe(args: &str, overrides: &[(&str, u64)], setup: impl FnOnce(&Vfs) -> Check,
             show_read: bool) -> Check<Fiber> {
        probe_at(b"/src", args, overrides, setup, show_read)
    }

    fn probe_at(cwd: &[u8], args: &str, overrides: &[(&str, u64)], setup: impl FnOnce(&Vfs) -> Check,
                show_read: bool) -> Check<Fiber> {
        let ceiling = 1 << 30;
        crate::mem::testing::reset(ceiling);
        let b = Budget::root(LimitId::HEADROOM, ceiling).map_err(|_| "budget")?;
        let v = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "vfs")?;
        v.op(Op::Mkdir { path: cwd, recursive: true, mode: None }).map_err(|_| "cwd")?;
        setup(&v)?;
        let cfg = Config { profile: 1, overrides, grants: G_HOST_FS, cwd: Some(cwd), ..Config::default() };
        let sh = Shell::create(KRc::try_new_in(v, &b).map_err(|_| "root")?, &cfg, ceiling)
            .map_err(|_| "shell")?;
        let mut f = Fiber::spawn(KRc::try_new_in(sh, &b).map_err(|_| "rc")?, None,
            &Opts { script: b"exit $?", ..Opts::default() }).map_err(|_| "fiber")?;
        let mut argv = KVec::new_in(f.live_budget());
        for word in core::iter::once("--files").chain(args.split_ascii_whitespace()) {
            argv.try_push(bytes_in(word.as_bytes(), f.live_budget()).map_err(|_| "arg")?)
                .map_err(|_| "argv")?;
        }
        let p = Probe { opts: Options::new(argv), scanner: Scanner::default(), walk: None, any: false, show_read };
        f.active = Some(dyn_frame(KBox::try_new_in(p, f.live_budget()).map_err(|_| "frame")?));
        Ok(f)
    }

    fn write(v: &Vfs, path: &[u8], data: &[u8]) -> Check {
        v.op(Op::WriteFile { path, data, offset: Some(0), truncate: true, mode: None, mtime_ms: None })
            .map(|_| ()).map_err(|_| "write")
    }

    fn finish(mut f: Fiber, expected: &[u8]) -> Check {
        for _ in 0..10000 {
            match f.run(1) {
                Step::OutOfFuel => {}
                Step::Host { .. } => return Err("unexpected host request"),
                Step::Done(r) => {
                    let mut buf = Vec::new();
                    f.drain_output(false, 1 << 20, |chunk| buf.extend_from_slice(chunk));
                    if buf != expected { return Err("listing bytes"); }
                    if r.status != Status::Completed || r.exit != i32::from(expected.is_empty()) {
                        return Err("listing status");
                    }
                    buf.clear();
                    f.drain_output(true, 1 << 20, |chunk| buf.extend_from_slice(chunk));
                    if !buf.is_empty() { return Err("stderr"); }
                    return Ok(());
                }
            }
        }
        Err("stalled")
    }

    fn fixture(v: &Vfs, ignore: bool, link: bool) -> Check {
        v.op(Op::Mkdir { path: b"/src/sub", recursive: true, mode: None }).map_err(|_| "sub")?;
        write(v, b"/src/a.js", b"foo food\nFOO\nnil\nfoo\n")?;
        write(v, b"/src/z.ts", b"none\n")?;
        write(v, b"/src/sub/t.js", b"Foo\nfoo\n")?;
        write(v, b"/src/.hidden", b"foo\n")?;
        write(v, b"/src/log.tmp", b"foo\n")?;
        write(v, b"/src/nul", b"a\0foo\n")?;
        write(v, b"/src/words", b"foo\nnone\n")?;
        if ignore {
            write(v, b"/src/.ignore", b"*.ts\n")?;
            write(v, b"/src/sub/.gitignore", b"t.js\n")?;
        }
        if link {
            v.op(Op::Symlink { source: b"sub", target: b"/src/link" }).map_err(|_| "link")?;
        }
        write(v, b"/src/.gitignore", if ignore { b"*.tmp\n*.js\n!a.js\n" } else { b"*.tmp\n" })
    }

    fn review_tree(v: &Vfs, links: bool) -> Check {
        for path in [b"/src/sub".as_slice(), b"/src/.hdir"] {
            v.op(Op::Mkdir { path, recursive: true, mode: None }).map_err(|_| "directory")?;
        }
        for name in ["a.js", "z.ts", "sub/t.js", "sub/u.js", "sub.js", "sub-1", "x.js", "y.js",
                     "𝄞", "Ｘ", ".hdir/secret"] {
            let path = String::from("/src/") + name;
            write(v, path.as_bytes(), b"foo\n")?;
        }
        write(v, b"/src/.gitignore", b"x.js\n!y.js\n")?;
        write(v, b"/src/.ignore", b"!x.js\ny.js\n")?;
        write(v, b"/src/.hdir/.gitignore", b"secret\n")?;
        if links {
            for (source, target) in [("sub", "/src/linkd"), ("a.js", "/src/linkf"), ("missing", "/src/bad")] {
                v.op(Op::Symlink { source: source.as_bytes(), target: target.as_bytes() }).map_err(|_| "link")?;
            }
        }
        Ok(())
    }

    #[test]
    fn recorded_files_and_ignores() -> Check {
        // Supply expanded operands and persist each script's links for subsequent probes.
        let files = include_str!("../../../../test/cases/l16d-s3/05-files.snap.json");
        let ignore = include_str!("../../../../test/cases/l16d-s3/06-ignore.snap.json");
        let review = include_str!("../../../../test/cases/l16d-s3/16-review.snap.json");
        for (snap, scripts) in [
            (files, &["", "--hidden", "-u", "-uu", "-uuu", "-d 1", "--sort path", "-0 sub", "a.js", "miss"][..]),
            (ignore, &["", "-g *.js", "--no-ignore", "--hidden --no-ignore", "-g sub/**", "-L"][..]),
            (review, &["z.ts a.js", "sub sub", "sub .", "", "--sort path", "--sort none",
                "--sort none z.ts a.js", "x.js y.js", "--hidden -u", "--hidden -uu",
                "--hidden --unrestricted", "--hidden -s -u", "-u --hidden", "--hidden --no-ignore",
                "linkd", "linkf", "bad", "-L linkd linkf", "-L"][..]),
        ] {
            let mut outputs = snap.lines().filter_map(|s| s.trim().strip_prefix("\"stdout\": \""));
            let mut links = false;
            for &args in scripts {
                let raw = outputs.next().and_then(|s| s.strip_suffix('"')).ok_or("snapshot")?;
                let expected = raw.replace("\\n", "\n").replace("\\u0000", "\0");
                links |= matches!(args, "linkd" | "-L");
                let f = probe(args, &[], |v| {
                    if snap == review { review_tree(v, links) } else { fixture(v, snap == ignore, links) }
                }, false)?;
                finish(f, expected.as_bytes())?;
            }
            if outputs.next().is_some() { return Err("missing probe"); }
        }
        Ok(())
    }

    #[test]
    fn recorded_ancestor_scopes() -> Check {
        let case = include_str!("../../../../test/cases/l16d-s3/17-ancestors.case.json");
        let snap = include_str!("../../../../test/cases/l16d-s3/17-ancestors.snap.json");
        let setup = |v: &Vfs| {
            for path in ["/src/sub/deep/n", "/src/sub/deep/mask", "/src/side", "/other/sub",
                         "/src2", "/src/sub/deep/dironly/d"] {
                v.op(Op::Mkdir { path: path.as_bytes(), recursive: true, mode: None }).map_err(|_| "dir")?;
            }
            for line in case.lines().filter_map(|s| s.trim().strip_prefix("\"/")) {
                let (name, data) = line.split_once("\": \"").ok_or("file")?;
                let data = data.trim_end_matches(',').strip_suffix('"').ok_or("content")?;
                write(v, (String::from("/") + name).as_bytes(), data.replace("\\n", "\n").as_bytes())?;
            }
            Ok(())
        };
        let mut outputs = snap.lines().filter_map(|s| s.trim().strip_prefix("\"stdout\": \""));
        for script in case.lines().filter_map(|s| s.trim().strip_prefix("\"script\": \"rg --files")) {
            let args = script.strip_suffix('"').ok_or("script")?;
            let expected = outputs.next().and_then(|s| s.strip_suffix('"')).ok_or("stdout")?;
            finish(probe_at(b"/src/sub/deep", args, &[], setup, false)?, expected.replace("\\n", "\n").as_bytes())?;
        }
        if outputs.next().is_some() { return Err("missing probe"); }
        Ok(())
    }

    #[test]
    fn rule_scope_types_and_cycles() -> Check {
        let tree = |v: &Vfs| {
            fixture(v, false, false)?;
            write(v, b"/src/.ignore", b"*.js\n")?;
            write(v, b"/src/sub/.ignore", b"!t.js\nz.ts\n")?;
            v.op(Op::Symlink { source: b"..", target: b"/src/sub/back" }).map_err(|_| "cycle")?;
            v.op(Op::Symlink { source: b"sub/t.js", target: b"/src/alias.ts" }).map_err(|_| "alias")?;
            Ok(())
        };
        finish(probe("-L -t ts", &[], tree, true)?, b"alias.ts=/src/sub/t.js\nz.ts=/src/z.ts\n")?;
        finish(probe("-L -T ts", &[], tree, false)?, b"nul\nwords\n")?;
        finish(probe("-g !*.ts", &[], tree, false)?, b"nul\nwords\n")?;
        finish(probe("missing - sub/ ./a.js /src/nul", &[], tree, true)?,
               b"/src/nul=/src/nul\n")?;
        finish(probe("-L sub", &[], tree, false)?, b"sub/back/alias.ts\nsub/back/nul\nsub/back/words\n")?;
        Ok(())
    }

    #[test]
    fn exact_caps_and_one_over() -> Check {
        let single = |v: &Vfs| write(v, b"/src/a", b"");
        let rules = |v: &Vfs| {
            single(v)?;
            write(v, b"/.gitignore", b"c\n")?;
            write(v, b"/src/.ignore", b"b\n")
        };
        for (name, cap, args) in [
            ("maxTraversalEntries", 2, ""), ("maxTraversalDepth", 1, ""),
            ("maxTraversalWork", 2, ""), ("maxGlobOperations", 1, "-g a"),
            ("maxInputBytes", 4, ""),
        ] {
            let setup = |v: &Vfs| if name == "maxInputBytes" { rules(v) } else { single(v) };
            finish(probe(args, &[(name, cap)], setup, false)?, b"a\n")?;
            let mut f = probe(args, &[(name, cap - 1)], setup, false)?;
            let Step::Done(r) = f.run(10000) else { return Err("limit stalled") };
            if r.exit != 126 || r.status != Status::LimitExceeded || r.limit_name.as_deref() != Some(name) {
                return Err(name);
            }
        }
        Ok(())
    }

    #[test]
    fn lazy_rules_resume_without_opening_candidates() -> Check {
        let setup = |v: &Vfs| {
            for path in [b"/src/.ignore".as_slice(), b"/src/keep", b"/src/omit"] {
                v.op(Op::WriteLazy { path, mode: 0o644, mtime_ms: None }).map_err(|_| "lazy")?;
            }
            Ok(())
        };
        let mut f = probe("", &[], setup, false)?;
        let Step::Host { epoch, req: HostReq::LazyFile(_) } = f.run(10) else { return Err("lazy request") };
        f.body.try_append(&[b'\n'; 600]).map_err(|_| "padding")?;
        f.body.try_append(b"omit").map_err(|_| "rule")?;
        if !matches!(f.resume(epoch, Outcome::Completed), Ok(Step::OutOfFuel)) {
            return Err("lazy resume");
        }
        finish(f, b"keep\n")?;
        let mut cancelled = probe("", &[], setup, false)?;
        if !matches!(cancelled.run(10), Step::Host { .. })
            || cancelled.cancel(CancelReason::Aborted).status != Status::Aborted {
            return Err("cancel");
        }
        Ok(())
    }

    #[test]
    fn resume_mount_stat_listing_and_rules() -> Check {
        use crate::fs::{BatchList, BatchOk, BatchResult, HostKind, HostStat};
        struct Reply(usize);
        impl<'a> BatchList<'a, BatchResult<'a>> for Reply {
            fn len(&self) -> usize { 1 }
            fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
                if i != 0 { return None; }
                Some(Ok(match self.0 {
                    0 => BatchOk::Info(HostStat {
                        kind: HostKind::Directory, size: 0, mode: 0, mtime_ms: 0, dev: 2, ino: 3,
                    }),
                    1 => BatchOk::Entries(self),
                    2 => BatchOk::Data(b"b\n"),
                    _ => return None,
                }))
            }
        }
        impl<'a> BatchList<'a, (&'a [u8], HostKind)> for Reply {
            fn len(&self) -> usize { 6 }
            fn at(&'a self, i: usize) -> Option<(&'a [u8], HostKind)> {
                let names: &[&[u8]] = &[b"z", b"b", b"a", b".gitignore", b"..", b"../escape"];
                names.get(i).map(|&name| (name, HostKind::File))
            }
        }
        fn run_mount(mut f: Fiber, expected: &[u8]) -> Check {
            let mut step = f.run(1);
            let mut calls = 0;
            for _ in 0..100 {
                match step {
                    Step::Host { epoch, req: HostReq::FsBatch { mount_id: 7, .. } } if calls < 3 => {
                        step = f.resume(epoch, Outcome::Fs(&Reply(calls))).map_err(|_| "resume")?;
                        calls += 1;
                    }
                    Step::OutOfFuel => step = f.run(1),
                    Step::Done(r) if r.exit == 0 && calls == 3 => {
                        let mut buf = Vec::new();
                        f.drain_output(false, 4096, |chunk| buf.extend_from_slice(chunk));
                        if buf != expected {
                            return Err("mount listing");
                        }
                        return Ok(());
                    }
                    _ => return Err("unexpected mount request or status"),
                }
            }
            Err("mount stalled")
        }
        let direct = b"/mnt/.gitignore=/mnt/.gitignore\n/mnt/a=/mnt/a\n/mnt/z=/mnt/z\n";
        let linked = b"linkm/.gitignore=/mnt/.gitignore\nlinkm/a=/mnt/a\nlinkm/z=/mnt/z\n";
        for (args, expected, local) in [
            ("--hidden /mnt", direct.as_slice(), false),
            ("--hidden linkm", linked, true),
            ("--hidden -L linkm", linked, true),
            ("--hidden linkm", linked, false),
            ("--hidden -L linkm", linked, false),
        ] {
            let f = probe(args, &[], |v| {
                if local {
                    v.op(Op::Mkdir { path: b"/mnt", recursive: true, mode: None }).map_err(|_| "dir")?;
                }
                let source: &[u8] = if local { b"/mnt" } else { b"../mnt" };
                v.op(Op::Symlink { source, target: b"/src/linkm" }).map_err(|_| "link")?;
                v.mount_host(b"/mnt", 7).map_err(|_| "mount")
            }, true)?;
            run_mount(f, expected)?;
        }
        Ok(())
    }
}
