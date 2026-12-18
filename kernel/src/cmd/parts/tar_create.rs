//! A18 produces an uncompressed archive. A9 and A13 own splicing, codecs and publication.
use super::tar_args::{self, List, Options, Selection};
use super::tar_header::{self as wire, Header, BLOCK, END, NAME_MAX};
use crate::cmd::support::write_stderr_parts;
use crate::cmd::{CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{Code, Kind, Ok_, Op, Stat};
use crate::limits::{self, I_INPUT_BYTES, I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::mem::{Budget, KBytes, KChunks, KMap, KVec, MemError};
use crate::util::bytes_in;

pub(crate) enum Error {
    Limit(Fail),
    Usage(&'static str),
    Source(Code),
}

impl From<Fail> for Error {
    fn from(e: Fail) -> Self { Self::Limit(e) }
}
impl From<MemError> for Error {
    fn from(e: MemError) -> Self { Self::Limit(e.into()) }
}
impl From<Code> for Error {
    fn from(e: Code) -> Self {
        if e == Code::NoSpace { limit(limits::I_FS_BYTES) } else { Self::Source(e) }
    }
}

fn limit(index: usize) -> Error {
    MemError::Limit(limits::id_of_index(index)).into()
}

fn index(name: &str) -> Result<usize, Error> {
    limits::index_of(name).ok_or(Error::Source(Code::Invalid))
}

const COUNT: &str = "maxArchiveEntries";
const SIZE: &str = "maxArchiveBytes";
const ENTRY: &str = "maxArchiveEntryBytes";

impl From<wire::Error> for Error {
    fn from(e: wire::Error) -> Self {
        match e {
            wire::Error::Memory(m) => m.into(),
            wire::Error::ArchiveLimit => index(SIZE).map_or_else(|e| e, limit),
            wire::Error::EntryLimit => index(ENTRY).map_or_else(|e| e, limit),
            _ => Code::Invalid.into(),
        }
    }
}

struct Archive {
    bytes: KBytes,
    entries: u64,
    entry_cap: u64,
    // Reserve both terminator blocks, even if every source is excluded.
    body_cap: u64,
}

impl Archive {
    fn new(ctx: &CmdCtx<'_>) -> Result<Self, Error> {
        let caps = &ctx.limits().vals;
        let size = index(SIZE)?;
        Ok(Self {
            bytes: KBytes::new_in(ctx.live_budget()),
            entries: caps[index(COUNT)?],
            entry_cap: caps[index(ENTRY)?],
            body_cap: caps[size].checked_sub(END.len() as u64).ok_or_else(|| limit(size))?,
        })
    }

    fn claim(&mut self) -> Result<(), Error> {
        if self.entries == 0 { return Err(limit(index(COUNT)?)); }
        self.entries -= 1;
        Ok(())
    }

    /// Charge a PAX header as a separate record. Preflight the padded file
    /// before emitting any header or starting the data read.
    #[inline(never)]
    fn begin(&mut self, h: &Header) -> Result<(), Error> {
        let left = self.body_cap.saturating_sub(self.bytes.len() as u64);
        let payload = wire::next_offset(0, h.size, self.entry_cap, left)? as u64;
        let room = left - payload;
        if room < BLOCK as u64 { return Err(limit(index(SIZE)?)); }
        match wire::emit(h) {
            Ok(block) => self.bytes.try_extend_from_slice(&block)?,
            Err(wire::Error::NeedsPax) => {
                self.claim()?;
                let headers = wire::emit_extended(h, self.entry_cap, room)?;
                self.bytes.try_extend_from_slice(&headers)?;
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    fn pad(&mut self) -> Result<(), Error> {
        let n = wire::padding(self.bytes.len() as u64);
        self.bytes.try_extend_from_slice(&END[..n])?;
        Ok(())
    }
}

impl From<tar_args::Error> for Error {
    fn from(e: tar_args::Error) -> Self {
        match e {
            tar_args::Error::Memory(m) => m.into(),
            tar_args::Error::Entries => index(COUNT).map_or_else(|e| e, limit),
            tar_args::Error::Usage(message) => Self::Usage(message),
            _ => Code::Invalid.into(),
        }
    }
}

/// Also usable before listing/extracting. List paths refer to the original cwd.
#[derive(Default)]
pub(crate) struct Lists {
    exclude: bool,
    access: Option<VfsAccess>,
    parsing: Option<(List, KChunks)>,
    used: u64,
}

impl Lists {
    pub(crate) fn poll(
        &mut self, ctx: &mut CmdCtx<'_>, opts: &mut Options, mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Error> {
        loop {
            if outcome.is_none() && ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            let files = if self.exclude { &opts.exclude_from } else { &opts.files_from };
            if let Some((list, data)) = &mut self.parsing {
                if !list.poll(data, opts, &mut 1)? { continue; }
                self.parsing = None;
            } else if let Some(read) = &mut self.access {
                let reply = match read.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(Some(p)),
                    VfsPoll::Ready(Err(Code::TooLarge)) => return Err(limit(I_INPUT_BYTES)),
                    VfsPoll::Ready(Err(Code::NotFound)) => {
                        let path = files.last().ok_or(Code::Io)?;
                        write_stderr_parts(ctx, &[b"tar: ", path, b": Cannot open: No such file or directory\n"])?;
                        return Ok(Some(CmdPoll::Done(2)));
                    }
                    VfsPoll::Ready(r) => r?,
                };
                let VfsReply::Bytes(data) = reply else { return Err(Code::Io.into()); };
                self.used += data.len();
                self.access = None;
                self.parsing = Some((List::new(ctx.live_budget(), self.exclude), data));
                continue;
            } else {
                if let Some(path) = files.last() {
                    if ctx.cwd().len().saturating_add(path.len()) > NAME_MAX || path.contains(&0) {
                        return Err(Code::Invalid.into());
                    }
                    let cap = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.used);
                    self.access = Some(VfsAccess::read_all_metered(ctx, path, cap)?);
                    continue;
                }
            }
            if self.exclude {
                opts.check_sources()?;
                return Ok(None);
            }
            self.exclude = true;
        }
    }
}

struct Directory {
    log: bool,
    name: KBytes,
    id: (u64, u64),
    children: Children,
}

enum Children {
    Local { path: KBytes, cursor: KBytes },
    Mounted { entries: KVec<(KBytes, Kind)>, next: usize },
}

enum Child { Name(KBytes), Advance, End }

fn check_path_bytes(path: &[u8]) -> Result<(), Error> {
    if path.len() > NAME_MAX || path.contains(&0) { return Err(Code::Invalid.into()); }
    Ok(())
}

fn checked_path(path: &[u8]) -> Result<(), Error> {
    check_path_bytes(path)?;
    reject_device(path)
}

fn reject_device(path: &[u8]) -> Result<(), Error> {
    if matches!(path, b"/dev" | b"/proc") || path.starts_with(b"/dev/") || path.starts_with(b"/proc/") {
        return Err(Code::Permission.into());
    }
    Ok(())
}

impl Children {
    /// Use the key cursor only on the shell volume. Mounted directories
    /// require the routed VFS operation, which may park for a host reply.
    fn open(ctx: &CmdCtx<'_>, path: &[u8], dev: u64) -> Result<Option<Self>, Error> {
        let v = ctx.vfs();
        if v.resolve_host_mount(path).is_some()
            || !matches!(v.op(Op::Stat(b"/")), Ok(Ok_::Info(s)) if s.dev == dev)
        {
            return Ok(None);
        }
        let Ok_::Path(real) = v.op(Op::RealPath(path))? else { return Err(Code::Io.into()); };
        checked_path(&real)?;
        let path = bytes_in(&real, ctx.live_budget())?;
        let mut cursor = bytes_in(&path, ctx.live_budget())?;
        if path.len() != 1 { cursor.try_push(b'/')?; }
        Ok(Some(Self::Local { path, cursor }))
    }

    fn next(&mut self, ctx: &CmdCtx<'_>) -> Result<Child, Error> {
        match self {
            Self::Mounted { entries, next } => {
                let Some((name, _)) = entries.get_mut(*next) else { return Ok(Child::End); };
                *next += 1;
                Ok(Child::Name(core::mem::replace(name, KBytes::new_in(ctx.live_budget()))))
            }
            Self::Local { path, cursor } => {
                // scan_dir starts inclusively. A zero byte moves past exactly
                // one key while retaining the VFS order, even at a yield.
                let mut child = Child::End;
                let mut after = KBytes::new_in(ctx.live_budget());
                ctx.vfs().scan_dir(path, Some(cursor), false, |key, entry| {
                    if key.strip_prefix(path.as_slice()).is_some_and(|suffix|
                        path.len() == 1 || suffix.starts_with(b"/"))
                    {
                        if key.len() > NAME_MAX { return Err(Error::Source(Code::TooLarge)); }
                        after.try_extend_from_slice(key)?;
                        after.try_push(0)?;
                        child = match entry {
                            Some((name, _)) => Child::Name(bytes_in(name, ctx.live_budget())?),
                            None => Child::Advance,
                        };
                    }
                    Ok(core::ops::ControlFlow::Break(()))
                })?;
                *cursor = after;
                Ok(child)
            }
        }
    }
}

fn member(b: &Budget, parent: &[u8], word: &[u8]) -> Result<KBytes, Error> {
    // Keep root operands verbatim. A directory listing must supply a single child.
    if parent.len().saturating_add(word.len()) > NAME_MAX || word.is_empty() || word.contains(&0)
        || (!parent.is_empty() && (matches!(word, b"." | b"..") || word.contains(&b'/')))
    {
        return Err(Code::Invalid.into());
    }
    let mut name = bytes_in(parent, b)?;
    name.try_extend_from_slice(word)?;
    Ok(name)
}

enum Request { Stat, Entries, Data }

pub(crate) struct Create {
    // Populated only for update. The last archived occurrence wins.
    pub(crate) archived: KMap<KBytes, u64>,
    lists: Option<Lists>,
    archive: Archive,
    stack: KVec<Directory>,
    root: usize,
    visited: u64,
    name: KBytes,
    path: KBytes,
    select: Option<(Selection, Stat)>,
    access: Option<(Request, VfsAccess)>,
    remaining: u64,
    checkpoint: (usize, u64),
    diagnostics: KBytes,
    sent: usize,
    done: bool,
}

impl Create {
    pub(crate) fn new(ctx: &CmdCtx<'_>) -> Result<Self, Error> {
        let b = ctx.live_budget();
        Ok(Self {
            archived: KMap::new_in(b), lists: Some(Lists::default()), archive: Archive::new(ctx)?,
            stack: KVec::new_in(b), root: 0, visited: 0,
            name: KBytes::new_in(b), path: KBytes::new_in(b),
            select: None, access: None, remaining: 0, checkpoint: (0, 0),
            diagnostics: KBytes::new_in(b), sent: 0, done: false,
        })
    }

    #[inline(never)]
    fn advance(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options) -> Result<(), Error> {
        let b = ctx.live_budget();
        self.name = if let Some(parent) = self.stack.last_mut() {
            match parent.children.next(ctx)? {
                Child::End => { self.stack.pop(); return Ok(()); }
                Child::Advance => return Ok(()),
                Child::Name(word) => member(b, &parent.name, &word)?,
            }
        } else if let Some(word) = opts.names.get(self.root) {
            self.root += 1;
            member(b, b"", word)?
        } else {
            self.archive.bytes.try_extend_from_slice(&END)?;
            self.done = true;
            return Ok(());
        };
        if self.visited >= ctx.limits().vals[I_TRAVERSAL_ENTRIES] {
            return Err(limit(I_TRAVERSAL_ENTRIES));
        }
        self.visited += 1;
        self.checkpoint = (self.archive.bytes.len(), self.archive.entries);
        let base = opts.directory.as_deref().unwrap_or_default();
        if ctx.cwd().len().saturating_add(base.len()) > NAME_MAX || base.contains(&0) {
            return Err(Code::Invalid.into());
        }
        let dir = ctx.vfs().resolve(ctx.cwd(), base)?;
        let path = ctx.vfs().resolve(&dir, &self.name)?;
        check_path_bytes(&path)?;
        self.path = bytes_in(&path, ctx.live_budget())?;
        self.access = Some((Request::Stat, VfsAccess::stat(ctx, &self.path, true)?));
        Ok(())
    }

    #[inline(never)]
    fn header(&mut self, ctx: &mut CmdCtx<'_>, st: Stat, verbose: bool) -> Result<(), Error> {
        reject_device(&self.path)?;
        let dir = st.kind == Kind::Dir;
        // Compare before formatting a directory name or discarding subsecond
        // precision. An unchanged directory can still have newer children.
        let include = self.archived.get(&self.name)
            .is_none_or(|t| st.mtime_ms.max(0) as u64 > t.saturating_mul(1000));
        if include { self.archive.claim()?; }
        else if !dir { return Ok(()); }
        let trailing = dir && self.name.ends_with(b"/");
        if dir {
            if self.stack.len() as u64 >= ctx.limits().vals[I_TRAVERSAL_DEPTH] {
                return Err(limit(I_TRAVERSAL_DEPTH));
            }
            let depth = self.stack.len() as u64;
            ctx.charge_work(depth)?;
            ctx.fiber.burn_ticks(depth);
            if self.stack.iter().any(|p| p.id == (st.dev, st.ino)) {
                return self.skip(ctx, Code::LinkLoop);
            }
            if self.name.len() == NAME_MAX { return Err(Code::TooLarge.into()); }
            if !trailing { self.name.try_push(b'/')?; }
        } else if st.kind != Kind::File {
            return Err(Code::Unsupported.into());
        } else if ctx.vfs().resolve_host_mount(&self.path).is_none() {
            // A source link may resolve to a virtual device even when its
            // archive name is ordinary. Check the local target as well.
            let Ok_::Path(real) = ctx.vfs().op(Op::RealPath(&self.path))? else {
                return Err(Code::Io.into());
            };
            checked_path(&real)?;
        }
        let b = ctx.live_budget();
        let mut h = Header {
            name: core::mem::replace(&mut self.name, KBytes::new_in(b)),
            kind: if dir { b'5' } else { b'0' },
            size: if dir { 0 } else { st.size },
            mode: st.mode & 0o7777, mtime: st.mtime_ms.max(0) as u64 / 1000,
            link: KBytes::new_in(b),
        };
        let work = (h.name.len() + BLOCK).div_ceil(BYTE_CHUNK) as u64;
        ctx.charge_work(work)?;
        ctx.fiber.burn_ticks(work);
        if include { self.archive.begin(&h)?; }
        // Verbose names and child prefixes always add a slash to the source word.
        if trailing { h.name.try_push(b'/')?; }
        if dir {
            let children = match Children::open(ctx, &self.path, st.dev)? {
                Some(local) => local,
                None => {
                    self.access = Some((Request::Entries, VfsAccess::read_dir(ctx, &self.path, false)?));
                    Children::Mounted { entries: KVec::new_in(ctx.live_budget()), next: 0 }
                }
            };
            if include && verbose && self.access.is_none() {
                write_stderr_parts(ctx, &[&h.name, b"\n"])?;
            }
            self.stack.try_push(Directory { log: include && verbose, name: h.name, id: (st.dev, st.ino), children })?;
        } else {
            self.name = h.name;
            self.remaining = h.size;
            self.access = Some((Request::Data, VfsAccess::read_chunk(ctx, &self.path, h.size, BYTE_CHUNK as u32)?));
        }
        Ok(())
    }
}

impl Create {
    // The oracle prints verbose names before reporting failed sources in walk order.
    fn skip(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Error> {
        // A failed read can follow a PAX record, a header and several data chunks.
        self.archive.bytes.truncate(self.checkpoint.0);
        self.archive.entries = self.checkpoint.1;
        let message: &[u8] = match code {
            Code::NoSpace => return Err(code.into()),
            Code::NotFound | Code::NotDirectory => b"ENOENT: no such file or directory, stat",
            Code::LinkLoop => b"ELOOP: too many levels of symbolic links, open",
            _ => code.name().as_bytes(),
        };
        for part in [b"tar: ".as_slice(), &self.name, b": ", message, b" '", &self.path, b"'\n"] {
            if !ctx.fiber.out_len_ok(self.diagnostics.len() as u64 + part.len() as u64) {
                return Err(Fail::Output.into());
            }
            self.diagnostics.try_extend_from_slice(part)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn drive(
        &mut self, ctx: &mut CmdCtx<'_>, opts: &mut Options, mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Error> {
        if let Some(lists) = &mut self.lists {
            if let Some(p) = lists.poll(ctx, opts, outcome.take())? { return Ok(Some(p)); }
            self.lists = None;
        }
        while !self.done {
            if outcome.is_none() && ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            if let Some((request, mut access)) = self.access.take() {
                // Stat can itself request a lazy file. Meter its publication
                // and reject a known oversize body before staging a copy.
                access.mode = crate::cmd::AccessMode::Metered;
                if matches!(access.wait, crate::cmd::Wait::Lazy(_))
                    && matches!(outcome, Some(Outcome::Completed))
                    && ctx.fiber.body.len() > self.archive.entry_cap
                {
                    ctx.fiber.body.clear();
                    return Err(limit(index(ENTRY)?));
                }
                let reply = match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => {
                        self.access = Some((request, access));
                        return Ok(Some(p));
                    }
                    VfsPoll::Ready(Err(code)) => {
                        if matches!(request, Request::Entries) {
                            self.name = self.stack.pop().ok_or(Code::Io)?.name;
                            self.name.pop();
                        }
                        self.skip(ctx, code)?;
                        continue;
                    }
                    VfsPoll::Ready(Ok(reply)) => reply,
                };
                match (request, reply) {
                    // Exclusions prune successful lookups only. Keep the stat across matcher yields.
                    (Request::Stat, VfsReply::Info(st)) => self.select = Some((Selection::default(), st)),
                    (Request::Entries, VfsReply::Entries(entries)) => {
                        let n = entries.len() as u64;
                        if n > ctx.limits().vals[I_TRAVERSAL_ENTRIES].saturating_sub(self.visited) {
                            return Err(limit(I_TRAVERSAL_ENTRIES));
                        }
                        ctx.charge_work(n)?;
                        ctx.fiber.burn_ticks(n);
                        let top = self.stack.last_mut().ok_or(Code::Io)?;
                        if top.log {
                            write_stderr_parts(ctx, &[&top.name, b"\n"])?;
                        }
                        top.children = Children::Mounted { entries, next: 0 };
                    }
                    (Request::Data, VfsReply::Chunk(data, eof)) => {
                        self.remaining = self.remaining.checked_sub(data.len() as u64).ok_or(Code::Io)?;
                        self.archive.bytes.try_extend_from_slice(&data)?;
                        if eof {
                            if self.remaining != 0 {
                                self.skip(ctx, Code::Io)?;
                                continue;
                            }
                            self.archive.pad()?;
                            if opts.verbose {
                                write_stderr_parts(ctx, &[&self.name, b"\n"])?;
                            }
                        } else {
                            self.access = Some((Request::Data, access));
                        }
                    }
                    _ => return Err(Code::Io.into()),
                }
            } else if let Some((select, st)) = &mut self.select {
                if let Some(keep) = select.poll(opts, &self.name, &mut 1) {
                    let st = *st;
                    self.select = None;
                    if keep { self.header(ctx, st, opts.verbose)?; }
                }
            } else {
                self.advance(ctx, opts)?;
            }
        }
        while self.sent < self.diagnostics.len() {
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            let end = self.diagnostics.len().min(self.sent.saturating_add(BYTE_CHUNK));
            let chunk = self.diagnostics.get(self.sent..end).ok_or(Code::Io)?;
            write_stderr_parts(ctx, &[chunk])?;
            self.sent = end;
        }
        Ok((self.sent != 0).then_some(CmdPoll::Done(2)))
    }

    /// Forward pending polls. On None (success) or Done(2) call finish and
    /// publish any completed archive before returning the command status.
    pub(crate) fn poll(
        &mut self, ctx: &mut CmdCtx<'_>, opts: &mut Options, outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        match self.drive(ctx, opts, outcome) {
            Ok(p) => return Ok(p),
            Err(Error::Limit(e)) => return Err(e),
            Err(Error::Usage(s)) => write_stderr_parts(ctx, &[s.as_bytes()])?,
            Err(Error::Source(code)) => {
                write_stderr_parts(ctx, &[b"tar: ", code.name().as_bytes(), b"\n"])?;
            }
        }
        Ok(Some(CmdPoll::Done(2)))
    }

    pub(crate) fn finish(self) -> Option<KBytes> {
        let publish = self.sent == 0 || self.archive.bytes.len() > END.len();
        (self.done && self.sent == self.diagnostics.len() && publish).then_some(self.archive.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::diff::input::tests::{chk, fiber_with, run_frame, wf, TRes};
    use crate::cmd::{dyn_frame, CmdFrame};
    use crate::fiber::{CancelReason, Fiber, HostReq, Status, Step};
    use crate::fs::Vfs;
    use crate::mem::KBox;
    use std::{string::String, vec::Vec};

    struct Frame(Options, Option<Create>);

    impl CmdFrame for Frame {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, o: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let create = self.1.as_mut().ok_or(Fail::Output)?;
            let exit = match create.poll(ctx, &mut self.0, o)? {
                Some(CmdPoll::Done(code)) => code,
                Some(p) => return Ok(p),
                None => 0,
            };
            if let Some(bytes) = self.1.take().and_then(Create::finish) { ctx.stdout(&bytes)?; }
            Ok(CmdPoll::Done(exit))
        }
    }

    fn frame(f: &mut Fiber, args: &[&str]) -> Result<Frame, String> {
        let ctx = CmdCtx { fiber: f, xpg_echo: false };
        let b = ctx.live_budget();
        let mut words = Vec::new();
        for arg in args { words.push(bytes_in(arg.as_bytes(), b).map_err(|_| "word")?); }
        let mut opts = Options::new(b, ctx.limits().vals[limits::index_of(COUNT).ok_or("count")?]);
        let mut parser = tar_args::Parser::default();
        while !matches!(parser.poll(&mut words, &mut opts, &mut 1).map_err(|_| "args")?,
            tar_args::Parsed::Ready) {}
        Ok(Frame(opts, Some(Create::new(&ctx).map_err(|_| "create")?)))
    }

    fn output(f: &mut Fiber, err: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        f.drain_output(err, 1 << 20, |s| bytes.extend_from_slice(s));
        bytes
    }

    fn run(f: &mut Fiber, args: &[&str], exit: i32) -> Result<Vec<u8>, String> {
        let job = frame(f, args)?;
        let (code, status, _, _) = run_frame(f, job, 1)?;
        chk(code == exit && status == Status::Completed, "command status")?;
        Ok(output(f, false))
    }

    fn inspect(f: &Fiber, mut bytes: &[u8], names: &[u8], payload: &[u8]) -> TRes {
        let mut listing = Vec::new();
        let mut data = Vec::new();
        while bytes.len() > END.len() {
            let block = bytes.get(..BLOCK).ok_or("header")?;
            let h = wire::parse(block, f.live_budget()).map_err(|_| "checksum")?.ok_or("empty")?;
            listing.extend_from_slice(&h.name);
            listing.push(b'\n');
            let dir = h.name.ends_with(b"/");
            chk(if dir { h.kind == b'5' && h.size == 0 } else { h.kind == b'0' }, "type")?;
            let next = wire::next_offset(BLOCK, h.size, u64::MAX, bytes.len() as u64)
                .map_err(|_| "member bounds")?;
            let end = next - wire::padding(h.size);
            data.extend_from_slice(bytes.get(BLOCK..end).ok_or("payload")?);
            chk(bytes.get(end..next).ok_or("padding")?.iter().all(|&c| c == 0), "padding")?;
            bytes = bytes.get(next..).ok_or("offset")?;
        }
        chk(bytes == END && listing == names && data == payload, "terminator, listing or data")
    }

    fn source(v: &Vfs) -> Result<(), Code> { wf(v, b"/d/f", b"safe") }

    #[test]
    fn case_37_tar_source() -> TRes {
        let snap = include_str!("../../../../test/cases/l16a1-s18/37-tar-source.snap.json");
        let mut stdout = snap.split("\"stdout\": \"").skip(1);
        let mut f = fiber_with(0, &[], source)?;
        let data = run(&mut f, &["-cvf", "t", "d"], 0)?;
        let listing = stdout.next().and_then(|s| s.split_once('"')).ok_or("list")?.0.replace("\\n", "\n");
        inspect(&f, &data, listing.as_bytes(), b"safe")?;
        chk(output(&mut f, true) == listing.as_bytes(), "verbose")?;
        let mut f = fiber_with(0, &[], source)?;
        let data = run(&mut f, &["-cf", "t", "d/f", "d/f"], 0)?;
        let payload = stdout.next().and_then(|s| s.split_once('"')).ok_or("data")?.0;
        inspect(&f, &data, b"d/f\nd/f\n", payload.as_bytes())?;
        chk(output(&mut f, true).is_empty(), "quiet create")
    }

    #[test]
    fn source_spelling_is_independent_of_vfs_resolution() -> TRes {
        let mut f = fiber_with(0, &[], |v| {
            wf(v, b"/d/a", b"A")?;
            wf(v, b"/d/sub/f", b"F")?;
            wf(v, b"/odd/a:b", b"C")?;
            wf(v, b"/odd/a\\b", b"B")
        })?;
        let data = run(&mut f, &["-cf", "t", "/d", "/d/a", "d/sub/../a", "odd"], 0)?;
        inspect(&f, &data, b"/d/\n/d/a\n/d/sub/\n/d/sub/f\n/d/a\nd/sub/../a\nodd/\nodd/a:b\nodd/a\\b\n",
            b"AFAACB")?;
        let mut f = fiber_with(0, &[], source)?;
        let data = run(&mut f, &["-cf", "t", "-C", "d", "../d"], 0)?;
        inspect(&f, &data, b"../d/\n../d/f\n", b"safe")
    }

    #[test]
    fn trailing_slash_is_kept_before_joining_children() -> TRes {
        let mut f = fiber_with(0, &[], |v| {
            wf(v, b"/d/a", b"A")?;
            wf(v, b"/d/sub/f", b"F")
        })?;
        let data = run(&mut f, &["-cvf", "t", "d/"], 0)?;
        inspect(&f, &data, b"d/\nd//a\nd//sub/\nd//sub/f\n", b"AF")?;
        chk(output(&mut f, true) == b"d//\nd//a\nd//sub/\nd//sub/f\n", "verbose prefix")
    }

    #[test]
    fn ordered_lists_filter_and_prune_before_descent() -> TRes {
        let mut f = fiber_with(0, &[], |v| {
            wf(v, b"/names", b"# files\n x \r\nd\n")?;
            wf(v, b"/skip", b"omit\n")?;
            wf(v, b"/base/d/z", &[0xff, 0])?;
            wf(v, b"/base/d/a", b"A")?;
            wf(v, b"/base/d/b.txt", b"skip")?;
            wf(v, b"/base/x", b"X")?;
            v.op(Op::Symlink { source: b"a", target: b"/base/d/link" })?;
            v.op(Op::Symlink { source: b".", target: b"/base/d/omit" })?;
            Ok(())
        })?;
        let data = run(&mut f, &["-cf", "t", "-C", "base", "-T", "names", "-X", "skip",
            "--exclude=*.txt"], 0)?;
        inspect(&f, &data, b"x\nd/\nd/a\nd/link\nd/z\n", b"XAA\xff\0")
    }

    #[test]
    fn missing_operands_and_broken_children_preserve_valid_records() -> TRes {
        let mut f = fiber_with(0, &[(COUNT, 4)], |v| {
            wf(v, b"/d/a", b"A")?;
            v.op(Op::Symlink { source: b"nowhere", target: b"/d/broken" })?;
            wf(v, b"/d/z", b"Z")?;
            wf(v, b"/x", b"X")
        })?;
        let data = run(&mut f, &["-cvf", "t", "d", "missing", "x"], 2)?;
        inspect(&f, &data, b"d/\nd/a\nd/z\nx\n", b"AZX")?;
        chk(output(&mut f, true) == b"d/\nd/a\nd/z\nx\n\
            tar: d/broken: ENOENT: no such file or directory, stat '/d/broken'\n\
            tar: missing: ENOENT: no such file or directory, stat '/missing'\n", "error order")?;
        let mut f = fiber_with(0, &[], source)?;
        chk(run(&mut f, &["-cf", "t", "--exclude=d", "d"], 0)? == END, "all excluded")?;
        let mut f = fiber_with(0, &[], source)?;
        chk(run(&mut f, &["-cf", "t", "--exclude=d", "d", "missing"], 2)?.is_empty(),
            "no valid entries")
    }

    #[test]
    fn excluded_missing_sources_still_report_stat_errors() -> TRes {
        for args in [
            ["-cf", "t", "--exclude=missing", "missing", "x"],
            ["-cf", "t", "--exclude=missing", "-T", "names"],
        ] {
            let mut f = fiber_with(0, &[], |v| {
                wf(v, b"/names", b"missing\nx\n")?;
                wf(v, b"/x", b"X")
            })?;
            let data = run(&mut f, &args, 2)?;
            inspect(&f, &data, b"x\n", b"X")?;
            chk(output(&mut f, true) == b"tar: missing: ENOENT: no such file or directory, stat '/missing'\n",
                "excluded operand")?;
        }
        let mut f = fiber_with(0, &[], source)?;
        chk(run(&mut f, &["-cf", "t", "--exclude=*", "missing", "d"], 2)?.is_empty(),
            "no archive after failed stat with no selected entries")
    }

    #[test]
    fn excluded_self_link_reports_loop_and_keeps_next_file() -> TRes {
        let mut f = fiber_with(0, &[], |v| {
            v.op(Op::Symlink { source: b"self", target: b"/self" })?;
            wf(v, b"/x", b"X")
        })?;
        let data = run(&mut f, &["-cf", "t", "--exclude=self", "self", "x"], 2)?;
        inspect(&f, &data, b"x\n", b"X")?;
        chk(output(&mut f, true) == b"tar: self: ELOOP: too many levels of symbolic links, open '/self'\n",
            "excluded self link")
    }

    #[test]
    fn excluded_children_only_fail_on_stat() -> TRes {
        let mut f = fiber_with(0, &[(COUNT, 2)], |v| {
            wf(v, b"/skip", b"broken\nomit*\n")?;
            wf(v, b"/dev/null", b"")?;
            wf(v, b"/d/a", b"A")?;
            wf(v, b"/d/omit-dir/f", b"F")?;
            v.op(Op::Symlink { source: b".", target: b"/d/omit-loop" })?;
            v.op(Op::Symlink { source: b"/dev/null", target: b"/d/omit-dev" })?;
            v.op(Op::Symlink { source: b"nowhere", target: b"/d/omit-dir/broken" })?;
            v.op(Op::Symlink { source: b"nowhere", target: b"/d/broken" })?;
            Ok(())
        })?;
        let data = run(&mut f, &["-cvf", "t", "-X", "skip", "d"], 2)?;
        inspect(&f, &data, b"d/\nd/a\n", b"A")?;
        chk(output(&mut f, true) == b"d/\nd/a\n\
            tar: d/broken: ENOENT: no such file or directory, stat '/d/broken'\n", "excluded child")?;
        let mut f = fiber_with(0, &[], |v| wf(v, b"/dev/null", b""))?;
        chk(run(&mut f, &["-cf", "t", "--exclude=/dev/null", "/dev/null"], 0)? == END,
            "excluded device")
    }

    #[test]
    fn missing_lists_stop_before_source_walk() -> TRes {
        for (option, path) in [("-T", "nope"), ("-X", "nope"), ("-T", "-")] {
            let mut f = fiber_with(0, &[], source)?;
            chk(run(&mut f, &["-cf", "t", option, path, "d"], 2)?.is_empty(), "missing list")?;
            let expected = [b"tar: ".as_slice(), path.as_bytes(),
                b": Cannot open: No such file or directory\n"].concat();
            chk(output(&mut f, true) == expected, "list diagnostic")?;
        }
        Ok(())
    }

    #[test]
    fn missing_empty_and_rejected_sources() -> TRes {
        let mut f = fiber_with(0, &[], source)?;
        chk(run(&mut f, &["-cf", "t", "missing"], 2)?.is_empty(), "missing archive")?;
        chk(output(&mut f, true) == b"tar: missing: ENOENT: no such file or directory, stat '/missing'\n",
            "missing source diagnostic")?;
        let mut f = fiber_with(0, &[], |v| {
            source(v)?;
            v.op(Op::Symlink { source: b".", target: b"/d/loop" })?;
            Ok(())
        })?;
        let data = run(&mut f, &["-cPf", "t", "d"], 2)?;
        inspect(&f, &data, b"d/\nd/f\n", b"safe")?;
        let mut f = fiber_with(0, &[], |v| {
            wf(v, b"/dev/target", b"data")?;
            v.op(Op::Symlink { source: b"/dev/target", target: b"/alias" })?;
            Ok(())
        })?;
        chk(run(&mut f, &["-cf", "t", "alias"], 2)?.is_empty(), "device link")?;
        let mut f = fiber_with(0, &[], |v| wf(v, b"/empty", b"\n"))?;
        chk(run(&mut f, &["-cf", "t", "-T", "empty"], 2)?.is_empty(), "empty list archive")?;
        chk(output(&mut f, true) == tar_args::EMPTY.as_bytes(), "empty list")
    }

    #[test]
    fn short_read_discards_only_the_unfinished_record() -> TRes {
        // A fuel unit covers up to 16 ticks. Force a yield between payload chunks.
        const SIZE_BEFORE: usize = BYTE_CHUNK * 32;
        struct Shrink(Frame);
        impl CmdFrame for Shrink {
            fn resume(&mut self, ctx: &mut CmdCtx<'_>, o: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
                if self.0.1.as_ref().is_some_and(|c| {
                    c.name.as_slice() == b"d/a" && (1..SIZE_BEFORE as u64).contains(&c.remaining)
                }) {
                    wf(ctx.vfs(), b"/d/a", b"").map_err(|_| Fail::Output)?;
                }
                self.0.resume(ctx, o)
            }
        }
        let mut f = fiber_with(0, &[(COUNT, 2)], |v| {
            wf(v, b"/d/a", &[b'A'; SIZE_BEFORE])?;
            source(v)
        })?;
        let job = frame(&mut f, &["-cvf", "t", "d"])?;
        let (exit, status, _, _) = run_frame(&mut f, Shrink(job), 1)?;
        chk(exit == 2 && status == Status::Completed, "short read status")?;
        let data = output(&mut f, false);
        inspect(&f, &data, b"d/\nd/f\n", b"safe")?;
        chk(output(&mut f, true).starts_with(b"d/\nd/f\ntar: d/a: "), "verbose read error")
    }

    #[test]
    fn archive_and_traversal_limits() -> TRes {
        for (key, exact) in [(ENTRY, 4), (COUNT, 2), (SIZE, 2560), ("maxTraversalEntries", 2)] {
            for cap in [exact, exact - 1] {
                let mut f = fiber_with(0, &[(key, cap)], source)?;
                let job = frame(&mut f, &["-cf", "t", "d"])?;
                let (exit, status, name, _) = run_frame(&mut f, job, 1)?;
                if cap == exact {
                    chk(exit == 0 && output(&mut f, false).len() == 2560, key)?;
                } else {
                    chk(exit == 126 && status == Status::LimitExceeded
                        && name.as_deref() == Some(key) && output(&mut f, false).is_empty(), key)?;
                }
            }
        }
        let mut path = b"/d".repeat(50);
        path.extend_from_slice(b"/f");
        for depth in [49, 50] {
            let mut f = fiber_with(0, &[("maxTraversalDepth", depth)], |v| wf(v, &path, b"x"))?;
            let job = frame(&mut f, &["-cf", "t", "d"])?;
            let (exit, _, name, n) = run_frame(&mut f, job, 1)?;
            chk(n > 50 && if depth == 50 { exit == 0 }
                else { exit == 126 && name.as_deref() == Some("maxTraversalDepth") }, "deep walk")?;
        }
        Ok(())
    }

    #[test]
    fn suspended_source_and_cancellation() -> TRes {
        let binary = [0xab; 8192];
        for cancel in [false, true] {
            let mut f = fiber_with(0, &[], |v| {
                v.op(Op::WriteLazy { path: b"/d/x", mode: 0o600, mtime_ms: Some(2000) })?;
                Ok(())
            })?;
            let job = frame(&mut f, &["-cf", "t", "d"])?;
            f.active = Some(dyn_frame(KBox::try_new_in(job, f.live_budget()).map_err(|_| "frame")?));
            let mut step = f.run(1);
            let mut requested = false;
            loop {
                step = match step {
                    Step::Host { epoch, req: HostReq::LazyFile(_) } if !requested => {
                        requested = true;
                        f.body.try_append(&binary).map_err(|_| "lazy data")?;
                        f.resume(epoch, Outcome::Completed).map_err(|_| "resume")?
                    }
                    Step::Host { .. } => return Err("unexpected request".into()),
                    Step::OutOfFuel if requested && cancel => {
                        chk(f.cancel(CancelReason::Aborted).status == Status::Aborted, "cancel")?;
                        chk(output(&mut f, false).is_empty(), "published on cancel")?;
                        break;
                    }
                    Step::OutOfFuel => f.run(1),
                    Step::Done(result) => {
                        chk(requested && !cancel && result.exit == 0, "lazy read")?;
                        let data = output(&mut f, false);
                        inspect(&f, &data, b"d/\nd/x\n", &binary)?;
                        let h = wire::parse(data.get(BLOCK..2 * BLOCK).ok_or("file")?, f.live_budget())
                            .map_err(|_| "file header")?.ok_or("empty")?;
                        chk(h.mode == 0o600 && h.mtime == 2, "metadata")?;
                        break;
                    }
                };
            }
        }
        Ok(())
    }

    #[test]
    fn long_name_consumes_an_extension_record() -> TRes {
        let name = "a".repeat(101);
        let path = [b"/".as_slice(), name.as_bytes()].concat();
        for count in [1, 2] {
            let mut f = fiber_with(0, &[(COUNT, count), (SIZE, 3072)], |v| wf(v, &path, b"x"))?;
            let job = frame(&mut f, &["-cf", "t", &name])?;
            let (exit, _, limit, _) = run_frame(&mut f, job, 1)?;
            if count == 1 {
                chk(exit == 126 && limit.as_deref() == Some(COUNT), "PAX count")?;
                continue;
            }
            let data = output(&mut f, false);
            chk(exit == 0 && data.len() == 3072 && data.get(156) == Some(&b'x')
                && data.get(512..521) == Some(b"111 path=")
                && data.get(521..622) == Some(name.as_bytes())
                && data.get(1536) == Some(&b'x'), "PAX layout")?;
        }
        Ok(())
    }
}
