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
    entries: Entries,
    // Heapify backwards, then remove one minimum at a time. Each call does
    // at most two name comparisons, including for reverse-ordered mounts.
    build: usize,
    sift: Option<usize>,
    rules: u8,
}

impl Directory {
    fn order(&mut self) -> Result<bool, Fail> {
        let Some(parent) = self.sift.take() else {
            if self.build == 0 { return Ok(true); }
            self.build -= 1;
            self.sift = Some(self.build);
            return Ok(false);
        };
        let left = parent * 2 + 1;
        let Some((a, _)) = self.entries.get(left) else { return Ok(false) };
        let right_first = self.entries.get(left + 1).is_some_and(|(b, _)| name_cmp(b, a).is_lt());
        let child = left + usize::from(right_first);
        let (key, _) = self.entries.get(child).ok_or(Fail::Work)?;
        let (top, _) = self.entries.get(parent).ok_or(Fail::Work)?;
        if name_cmp(key, top).is_lt() {
            self.entries.swap(parent, child);
            self.sift = Some(child);
        }
        Ok(false)
    }

    fn pop(&mut self) -> Option<(KBytes, Kind)> {
        let last = self.entries.pop()?;
        let Some(top) = self.entries.first_mut() else { return Some(last) };
        self.sift = Some(0);
        Some(core::mem::replace(top, last))
    }

    fn add(&mut self, name: &[u8], kind: Kind, opts: &Options) -> Result<(), Fail> {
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
        if opts.flags.hidden || !name.starts_with(b".") {
            self.entries.try_push((bytes_in(name, self.entries.budget())?, kind))?;
        }
        Ok(())
    }
}

enum Stage {
    Globs(usize),
    Next,
    Filter(Cursor, Option<Stat>),
    Glob(Cursor),
    Local(KBytes),
    Copy(Entries),
    Load,
    Lines(KChunks, u64),
}

enum Request {
    Stat,
    Resolve(Stat),
    List,
    Ignore,
}

pub struct Walk {
    stage: Stage,
    pending: Option<(Request, VfsAccess)>,
    stack: KVec<Directory>,
    visited: KMap<KBytes, ()>,
    root: usize,
    prefix: usize,
    current: Option<Candidate>,
    ignores: Rules,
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
            visited: KMap::new_in(b), root: 0, prefix: 0, current: None,
            ignores: Rules::new(Source::Ignore, b), globs: Rules::new(Source::Glob, b),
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
        self.pending = Some((Request::Stat, VfsAccess::stat(ctx, &read, opts.flags.follow)?));
        self.current = Some(Candidate {
            display: bytes_in(display, ctx.live_budget())?,
            read: bytes_in(&read, ctx.live_budget())?, explicit: true,
        });
        Ok(true)
    }

    fn child(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options) -> Result<(), Fail> {
        let dir = self.stack.last_mut().ok_or(Fail::Work)?;
        if !dir.order()? { return Ok(()); }
        let Some((name, kind)) = dir.pop() else {
            if self.ignores.pop_to(dir.cutoff) { self.stack.pop(); }
            return Ok(());
        };
        ctx.charge_work((dir.path.read.len() + dir.path.display.len() + name.len()) as u64)?;
        let display = join(&dir.path.display, &name, ctx.live_budget())?;
        let read = join(&dir.path.read, &name, ctx.live_budget())?;
        if kind == Kind::File {
            self.stage = Stage::Filter(self.ignores.start(), None);
        } else {
            self.pending = Some((Request::Stat, VfsAccess::stat(ctx, &read, opts.flags.follow)?));
        }
        self.current = Some(Candidate { display, read, explicit: false });
        Ok(())
    }
}
