use super::parts::{deflate, gz_io::FileOutput, gz_options::{Dialect, Options, Problem, Report}};
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
    KBox, KBytes, KChunks, KVec, MemError, Outcome};
use super::{VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{io, BYTE_CHUNK};
use crate::fs::{Code, Kind};
use crate::{inflate, limits};
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[
    CommandSpec { name: "gzip", kind: CommandKind::Standard,
        flags: &["-c", "-d", "-f", "-k", "-l", "-n", "-q", "-r", "-t", "-v", "-1", "-9"],
        start: |ctx, args| start(ctx, args, Dialect::Gzip),
    },
    CommandSpec { name: "gunzip", kind: CommandKind::Standard, flags: &["-c", "-f", "-k", "-q", "-v"],
        start: |ctx, args| start(ctx, args, Dialect::Gunzip),
    },
    CommandSpec { name: "zcat", kind: CommandKind::Standard, flags: &["-f", "-q", "-v"],
        start: |ctx, args| start(ctx, args, Dialect::Zcat),
    },
];

// The four consecutive archive limits follow maxHeredocSize.
const PLAIN: usize = limits::I_STRING_LENGTH + 2;
const PACKED: usize = PLAIN + 1;
const ENTRY: usize = PLAIN + 2;
const COUNT: usize = PLAIN + 3;

enum Codec { Encode(deflate::Encoder), Decode(inflate::Decoder) }

enum Phase { Parse, Next, Read, Inspect, Scan, List, Prepare, Collect, Code, Send, Commit, File(Code), Error(&'static [u8]) }

struct Directory {
    prefix: usize,
    children: KVec<(KBytes, Kind)>,
    next: usize,
}

struct Gzip {
    cursor: KBytes,
    stack: KVec<Directory>,
    visits: u64,
    work: u64,
    next: usize,
    status: i32,
    path: KBytes,
    pending: Option<VfsAccess>,
    file: FileOutput,
    args: KVec<KBytes>,
    opts: Options,
    phase: Phase,
    chunks: KChunks,
    input: KBytes,
    // Each operand takes its codec on success or in finish. Frame::release
    // handles failures and cancellation before another operand can start.
    codec: ManuallyDrop<Option<Codec>>,
    output: KBytes,
    written: usize,
    report: Report,
    cap: usize,
    input_left: u64,
    plain_left: u64,
    packed_left: u64,
    entries: u64,
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>, dialect: Dialect) -> Result<CmdPoll, Fail> {
    let b = ctx.live_budget();
    let state = Gzip {
        cursor: KBytes::new_in(b),
        stack: KVec::new_in(b), visits: 0, work: 0,
        input_left: ctx.limits().vals[limits::I_INPUT_BYTES],
        plain_left: ctx.limits().vals[PLAIN], packed_left: ctx.limits().vals[PACKED],
        entries: ctx.limits().vals[COUNT],
        next: 0, status: 0, path: KBytes::new_in(b), pending: None,
        file: FileOutput::new(b),
        args, opts: Options::new(dialect, b), phase: Phase::Parse,
        chunks: KChunks::new_in(b), input: KBytes::new_in(b), codec: ManuallyDrop::new(None),
        output: KBytes::new_in(b), written: 0, report: Report::default(), cap: limits::I_OUTPUT_SIZE,
    };
    let frame = KBox::try_new_in(Frame(ManuallyDrop::new(state)), b)
        .map_err(|(mut frame, e)| { frame.release(); e })?;
    let mut frame = dyn_frame(frame);
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) { ctx.suspend(frame); }
    Ok(poll)
}

fn limit(i: usize) -> Fail {
    match i {
        limits::I_OUTPUT_SIZE => Fail::Output,
        limits::I_INPUT_BYTES => Fail::Input,
        _ => MemError::Limit(limits::id_of_index(i)).into(),
    }
}

fn encode_error(e: deflate::Error, cap: usize) -> Fail {
    match e {
        deflate::Error::Memory(m) => m.into(),
        deflate::Error::Limit => limit(cap),
        deflate::Error::Field => Fail::Output,
    }
}

impl Gzip {
    fn bound(&mut self, ctx: &CmdCtx<'_>, input: bool) -> u64 {
        let entry = ctx.limits().vals[ENTRY];
        let (mut max, mut index) = if input == self.opts.decompress {
            (self.packed_left, PACKED)
        } else if entry < self.plain_left {
            (entry, ENTRY)
        } else {
            (self.plain_left, PLAIN)
        };
        if input {
            if self.input_left < max { (max, index) = (self.input_left, limits::I_INPUT_BYTES); }
        } else if self.opts.to_stdout(self.path.as_slice() == b"-") {
            // Include bytes already emitted on either channel by this fibre.
            if !ctx.fiber.out_len_ok(max) {
                let mut lo = 0;
                while max - lo > 1 {
                    let mid = lo + (max - lo) / 2;
                    if ctx.fiber.out_len_ok(mid) { lo = mid; } else { max = mid; }
                }
                (max, index) = (lo, limits::I_OUTPUT_SIZE);
            }
        } else if self.opts.writes_data() && ctx.limits().vals[limits::I_FS_BYTES] < max {
            (max, index) = (ctx.limits().vals[limits::I_FS_BYTES], limits::I_FS_BYTES);
        }
        self.cap = index;
        max
    }

    #[inline(never)]
    fn begin(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        let max = self.bound(ctx, false);
        let b = ctx.live_budget();
        let codec = if self.opts.decompress {
            Codec::Decode(inflate::Decoder::new(b, max))
        } else {
            Codec::Encode(deflate::Encoder::new(b, self.opts.level, max)
                .map_err(|e| encode_error(e, self.cap))?)
        };
        self.codec = ManuallyDrop::new(Some(codec));
        self.phase = Phase::Code;
        Ok(())
    }

    // Unfinished codecs discard their staged bytes on error or cancellation.
    #[inline(never)]
    fn take_output(&mut self) -> Option<KBytes> {
        match self.codec.take()? {
            Codec::Encode(e) => e.into_output(),
            Codec::Decode(d) => d.into_output(),
        }
    }

    #[inline(never)]
    fn code(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        use inflate::Error::*;
        let codec = self.codec.as_mut().ok_or(Fail::Output)?;
        let mut fuel = BYTE_CHUNK as u64;
        let result = match codec {
            Codec::Encode(e) => e.poll(&self.input, &mut fuel).map_err(|e| encode_error(e, self.cap)),
            Codec::Decode(d) => match d.poll(&self.input, &mut fuel) {
                Ok(done) => Ok(done),
                Err(Memory(m)) => Err(m.into()),
                Err(OutputLimit) => Err(limit(self.cap)),
                Err(e) => {
                    self.phase = Phase::Error(match e {
                        Checksum => b"incorrect data check",
                        Size => b"incorrect length check",
                        Truncated => b"unexpected end of file",
                        _ => b"not in gzip format",
                    });
                    Ok(false)
                }
            },
        };
        ctx.charge_work(BYTE_CHUNK as u64 - fuel)?;
        if result? {
            self.output = self.take_output().ok_or(Fail::Output)?;
            let left = if self.opts.decompress { &mut self.plain_left } else { &mut self.packed_left };
            *left = left.saturating_sub(self.output.len() as u64);
            self.phase = if self.opts.writes_data() && !self.opts.to_stdout(self.path.as_slice() == b"-") {
                Phase::Commit
            } else { Phase::Send };
        }
        Ok(())
    }
}

// Keep explicit operands verbatim. Recursive children are resolved paths
// with a leading cwd + "/" removed (at root that prefix would be "//").
fn label<'a>(path: &'a [u8], cwd: &[u8], recursive: bool) -> &'a [u8] {
    if !recursive { return path; }
    path.strip_prefix(cwd).and_then(|p| p.strip_prefix(b"/")).unwrap_or(path)
}

impl Gzip {
    fn enter(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        if self.stack.len() as u64 >= ctx.limits().vals[limits::I_TRAVERSAL_DEPTH] {
            return Err(limit(limits::I_TRAVERSAL_DEPTH));
        }
        io::charge_resolve(ctx, &self.path)?;
        if self.stack.is_empty() {
            self.path = super::absolute(ctx, &self.path)?;
        }
        self.pending = Some(VfsAccess::stat(ctx, &self.path, false)?);
        self.phase = Phase::Inspect;
        Ok(())
    }

    fn visit(&mut self, ctx: &CmdCtx<'_>, n: u64) -> Result<(), Fail> {
        self.visits = self.visits.saturating_add(n);
        if self.visits > ctx.limits().vals[limits::I_TRAVERSAL_ENTRIES] {
            return Err(limit(limits::I_TRAVERSAL_ENTRIES));
        }
        Ok(())
    }

    #[inline(never)]
    fn list(&mut self, ctx: &CmdCtx<'_>, info: crate::fs::Stat) -> Result<(), Fail> {
        if info.kind != Kind::Dir {
            self.phase = Phase::File(Code::NotDirectory);
        } else if ctx.vfs().resolve_host_mount(&self.path).is_none()
            && ctx.vfs().stat_normalized(&self.path)
                .is_ok_and(|s| (s.dev, s.ino) == (info.dev, info.ino))
        {
            self.cursor.clear();
            self.cursor.try_extend_from_slice(&self.path)?;
            if self.path.as_slice() != b"/" { self.cursor.try_push(b'/')?; }
            self.stack.try_push(Directory {
                prefix: self.path.len(), children: KVec::new_in(ctx.live_budget()), next: 0,
            })?;
            self.phase = Phase::Scan;
        } else {
            self.pending = Some(VfsAccess::read_dir(ctx, &self.path, false)?);
            self.phase = Phase::List;
        }
        Ok(())
    }

    // Snapshot one key per tick before writing any sibling. A zero after
    // the key advances the inclusive cursor. Skip an entire subtree by
    // advancing past its separator.
    #[inline(never)]
    fn scan(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        use core::ops::ControlFlow;
        let mut next = None;
        let offset = self.path.len() + usize::from(self.path.as_slice() != b"/");
        let result = ctx.vfs().scan_dir(&self.path, Some(&self.cursor), false, |key, item| {
            let Some(tail) = key.get(offset..) else { return Ok(ControlFlow::Break(())) };
            if key.get(..offset) == self.cursor.get(..offset) {
                let slash = tail.iter().position(|&c| c == b'/');
                let head = key.get(..offset + slash.unwrap_or(tail.len())).ok_or(Code::Invalid)?;
                next = Some((crate::util::bytes_in(head, ctx.live_budget()),
                    if slash.is_some() { b'/' + 1 } else { 0 }, item.map(|(_, kind)| kind)));
            }
            Ok::<_, Code>(ControlFlow::Break(()))
        });
        ctx.charge_work(1)?;
        if let Err(e) = result {
            if e == Code::NoSpace { return Err(MemError::Ceiling.into()); }
            self.pop_dir();
            self.phase = Phase::File(e);
        } else if let Some((key, after, kind)) = next {
            self.cursor = key?;
            io::charge_path(ctx, self.cursor.len())?;
            if let Some(kind) = kind {
                self.visit(ctx, 1)?;
                let name = self.cursor.get(offset..).ok_or(Fail::Input)?;
                let child = crate::util::bytes_in(name, ctx.live_budget())?;
                self.stack.last_mut().ok_or(Fail::Input)?.children.try_push((child, kind))?;
            }
            self.cursor.try_push(after)?;
        } else {
            self.phase = Phase::Next;
        }
        Ok(())
    }

    #[inline(never)]
    fn pop_dir(&mut self) {
        self.stack.pop();
    }

    fn child(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let dir = self.stack.last_mut().ok_or(Fail::Input)?;
        self.path.truncate(dir.prefix);
        let Some((name, kind)) = dir.children.get(dir.next) else {
            self.pop_dir();
            return Ok(());
        };
        dir.next += 1;
        self.work = self.work.saturating_add(1 + name.len() as u64);
        let work = limits::I_TRAVERSAL_DEPTH + 1;
        if self.work > ctx.limits().vals[work] { return Err(limit(work)); }
        io::charge_path(ctx, name.len())?;
        let name = name.as_slice();
        if *kind == Kind::Symlink || matches!(name, b"" | b"." | b"..")
            || name.contains(&0) || name.contains(&b'/') { return Ok(()); }
        // Filter both directions before opening a child, even with -f.
        if *kind == Kind::File && self.opts.decompress != name.ends_with(self.opts.suffix(&self.args)) {
            return Ok(());
        }
        if !self.path.ends_with(b"/") { self.path.try_push(b'/')?; }
        self.path.try_extend_from_slice(name)?;
        if *kind == Kind::Dir { return self.enter(ctx); }
        io::charge_resolve(ctx, &self.path)?;
        self.read(ctx)
    }

    fn read(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        let cap = self.bound(ctx, true);
        self.pending = Some(VfsAccess::read_all_metered(ctx, &self.path, cap)?);
        self.phase = Phase::Read;
        Ok(())
    }

    #[inline(never)]
    fn next(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        if !self.stack.is_empty() {
            self.child(ctx)?;
            return Ok(true);
        }
        self.path.clear();
        if let Some(arg) = self.opts.operands.get(self.next).and_then(|&i| self.args.get(i)) {
            io::charge_resolve(ctx, arg)?;
            self.path.try_extend_from_slice(arg)?;
        } else if self.next == 0 {
            self.path.try_push(b'-')?;
        } else {
            return Ok(false);
        }
        self.next += 1;
        self.phase = if self.path.as_slice() == b"-" {
            core::mem::swap(&mut self.chunks, ctx.stdin());
            Phase::Prepare
        } else if self.path.is_empty() || self.path.contains(&0) {
            Phase::File(Code::NotFound)
        } else {
            self.read(ctx)?;
            return Ok(true);
        };
        Ok(true)
    }

    // Keep the argument scan and the two resumable file operations out
    // of the codec dispatch loop.
    #[inline(never)]
    fn parse(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        self.opts.poll(ctx, &self.args)
    }

    #[inline(never)]
    fn prepare(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        self.file.prepare(ctx, &self.opts, &self.args, &self.path)
    }

    #[inline(never)]
    fn commit(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let poll = self.file.commit(ctx, &self.opts, &self.path, &self.output, outcome)?;
        if self.opts.verbose && matches!(poll, CmdPoll::Done(0)) {
            let (input, output) = (self.input.len() as f64, self.output.len() as f64);
            // Empty input compresses at 0.0%, while an empty decoded file reports -Infinity.
            let savings = if self.opts.decompress { 1.0 - input / output }
                else if input == 0.0 { 0.0 } else { 1.0 - output / input };
            let ratio = crate::num::fmt_f64_fixed(savings * 100.0, 1, ctx.live_budget())
                .map_err(|e| e.into_mem_error())?;
            let source = label(&self.path, ctx.cwd(), !self.stack.is_empty());
            let base = source.rsplit(|&c| c == b'/').next().unwrap_or_default();
            let suffix = self.opts.suffix(&self.args);
            let (name, tail) = if self.opts.decompress {
                (FileOutput::list_name(base, suffix), b"".as_slice())
            } else { (base, suffix) };
            super::support::write_stderr_parts(ctx, &[
                source, b":\t", ratio.as_bytes(), b"% -- replaced with ", name, tail, b"\n",
            ])?;
        }
        Ok(poll)
    }

    #[inline(never)]
    fn reset_file(&mut self, b: &crate::mem::Budget) {
        self.file = FileOutput::new(b);
    }

    fn finish(&mut self, status: i32, ctx: &CmdCtx<'_>) {
        self.status |= status;
        self.reset_file(ctx.live_budget());
        self.chunks.clear();
        self.input.clear();
        self.output.clear();
        drop(self.take_output());
        self.written = 0;
        self.report = Report::default();
        self.phase = Phase::Next;
    }
}

// Share one release path for startup failure, terminal polls and fibre
// cancellation, as in od. Return every buffer and its live budget handle.
struct Frame(ManuallyDrop<Gzip>);

impl CmdFrame for Frame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let poll = self.0.drive(ctx, outcome);
        if matches!(poll, Ok(CmdPoll::Done(_)) | Err(_)) { self.release(); }
        poll
    }

    #[inline(never)]
    fn release(&mut self) {
        let f = &mut *self.0;
        let idle = crate::mem::headroom();
        f.cursor.release();
        f.stack.release();
        f.path.release();
        f.pending = None;
        f.reset_file(&idle);
        f.args.release();
        f.opts = Options::new(f.opts.dialect, &idle);
        f.chunks.release();
        f.input.release();
        drop(f.take_output());
        f.output.release();
    }
}

impl Gzip {
    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            match self.phase {
                Phase::Parse => {
                    if let Some(p) = self.parse(ctx)? { return Ok(p); }
                    if self.opts.list {
                        ctx.charge_work(1)?;
                        ctx.stdout(b"  compressed uncompressed  ratio uncompressed_name\n")?;
                    }
                    self.phase = Phase::Next;
                }
                Phase::Read | Phase::Inspect | Phase::List => {
                    let access = self.pending.as_mut().ok_or(Fail::Input)?;
                    let reply = match access.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(p) => return Ok(p),
                        VfsPoll::Ready(r) => r,
                    };
                    self.pending = None;
                    self.phase = match reply {
                        Ok(VfsReply::Entries(children)) => {
                            self.visit(ctx, children.len() as u64)?;
                            self.stack.try_push(Directory { prefix: self.path.len(), children, next: 0 })?;
                            Phase::Next
                        }
                        Ok(VfsReply::Info(s)) if matches!(self.phase, Phase::Inspect) => {
                            self.list(ctx, s)?;
                            continue;
                        }
                        Err(Code::IsDirectory) if !self.opts.writes_data() => Phase::File(Code::NotFound),
                        Err(Code::IsDirectory) if self.opts.recursive && matches!(self.phase, Phase::Read) => {
                            self.enter(ctx)?;
                            continue;
                        }
                        Ok(VfsReply::Bytes(data)) => {
                            self.chunks = data;
                            Phase::Prepare
                        }
                        Err(Code::TooLarge) => return Err(limit(self.cap)),
                        Err(Code::NoSpace) => return Err(MemError::Ceiling.into()),
                        Err(Code::IsDirectory) => Phase::Error(b"is a directory -- ignored"),
                        Err(e) => Phase::File(e),
                        _ => Phase::File(Code::Io),
                    };
                }
                Phase::Prepare => match self.prepare(ctx)? {
                    Some(CmdPoll::Done(s)) => self.finish(s, ctx),
                    Some(p) => return Ok(p),
                    None => {
                        self.entries = self.entries.checked_sub(1).ok_or_else(|| limit(COUNT))?;
                        let n = self.chunks.len();
                        if n > self.bound(ctx, true) { return Err(limit(self.cap)); }
                        self.input_left -= n;
                        if self.opts.decompress { self.packed_left -= n; } else { self.plain_left -= n; }
                        self.input.try_reserve_exact(n as usize)?;
                        self.phase = Phase::Collect;
                    }
                },
                Phase::Commit => match self.commit(ctx, outcome.take())? {
                    CmdPoll::Done(s) => self.finish(s, ctx),
                    p => return Ok(p),
                },
                Phase::Error(_) | Phase::File(_) => {
                    let problem = match self.phase {
                        Phase::Error(msg) => Problem::Format(msg),
                        Phase::File(e) => Problem::File(e),
                        _ => return Err(Fail::Input),
                    };
                    let label = if self.path.as_slice() == b"-" && self.opts.writes_data() {
                        b"stdin".as_slice()
                    } else { label(&self.path, ctx.cwd(), !self.stack.is_empty()) };
                    if !self.report.failure(ctx, &self.opts, label, problem)? {
                        return Ok(CmdPoll::Yield);
                    }
                    self.finish(1, ctx);
                }
                Phase::Send if !self.opts.writes_data() => {
                    let done = if self.opts.list {
                        // Listing reads the last member's ISIZE without inflating or checking CRC.
                        let size = self.input.last_chunk().copied().map_or(0, u32::from_le_bytes);
                        let name = if self.path.as_slice() == b"-" { b"".as_slice() }
                            else { FileOutput::list_name(&self.path, b".gz") };
                        self.report.list(ctx, false, name, self.input.len() as u64, u64::from(size))?
                    } else {
                        self.report.tested(ctx, &self.opts, &self.path)?
                    };
                    if !done { return Ok(CmdPoll::Yield); }
                    self.finish(0, ctx);
                }
                _ if ctx.should_yield() => return Ok(CmdPoll::Yield),
                Phase::Scan => self.scan(ctx)?,
                Phase::Next => {
                    ctx.charge_work(1)?;
                    if !self.next(ctx)? { return Ok(CmdPoll::Done(self.status)); }
                }
                Phase::Collect if !self.chunks.is_empty() => {
                    ctx.charge_work(1)?;
                    let mut r = Ok(());
                    self.chunks.drain_front(BYTE_CHUNK, |s| {
                        if r.is_ok() { r = self.input.try_extend_from_slice(s); }
                    });
                    r?;
                }
                Phase::Collect if self.opts.list => {
                    self.phase = if self.input.starts_with(&[0x1f, 0x8b]) { Phase::Send }
                        else { Phase::Error(b"not in gzip format") };
                }
                Phase::Collect => self.begin(ctx)?,
                Phase::Code => self.code(ctx)?,
                Phase::Send => {
                    let rest = self.output.get(self.written..).ok_or(Fail::Output)?;
                    if rest.is_empty() { self.finish(0, ctx); continue; }
                    let chunk = rest.get(..BYTE_CHUNK).unwrap_or(rest);
                    ctx.charge_work(1)?;
                    if self.opts.decompress {
                        ctx.stdout(chunk)?;
                    } else {
                        ctx.fiber.write_out(crate::fiber::Chan::StdoutBytes, chunk)?;
                    }
                    self.written += chunk.len();
                }
            }
        }
    }
}
