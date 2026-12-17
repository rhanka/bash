use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
    KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::{inflate::{Decoder, Error}, limits, regex::Span};
use crate::{fiber::BYTE_CHUNK, fs::Code, limits::I_INPUT_BYTES, mem::MemError};
use super::parts::{
    rg_args::{self, Case, Options, Pattern, PatternScan, Scan, Scanner},
    rg_match::{Matcher, Matches, Policy, Replacement},
    rg_events::{self, Projection},
    rg_lines::{File, Line, Lines},
    rg_walk::{Candidate, Next, Walk},
};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "rg",
    kind: CommandKind::Standard,
    flags: &["-i", "-s", "-S", "-F", "-w", "-x", "-v", "-c", "-l", "-o", "-m", "-n",
        "-N", "-A", "-B", "-C", "-g", "-t", "-T", "--hidden", "--no-ignore"],
    start: start_rg,
}];

enum Stage { Args, Pattern, Read, Copy, Inflate, Inspect, Compile, Walk, Project, Match, Map, Select, Replace, Show, Finish, Flush }

struct Search {
    opts: Options,
    scanner: Scanner,
    stage: Stage,
    request: usize,
    scan: PatternScan,
    matcher: Matcher,
    io: Option<VfsAccess>,
    chunks: KChunks,
    remaining: u64,
    walk: Walk,
    saved: Option<Candidate>,
    many: bool,
    stdin: bool,
    decoder: Option<Decoder>,
    compressed: u64,
    expanded: u64,
    entries: u64,
    bound: usize,
    path: KBytes,
    project: Projection,
    base: usize,
    end: usize,
    number: u64,
    hits: Matches,
    whole: KVec<Span>,
    spans: KVec<Span>,
    first: usize,
    row_len: usize,
    continued: bool,
    replace: Replacement,
    rendered: KBytes,
    selected: Option<u64>,
    count: u64,
    occurrences: u64,
    input: KBytes,
    lines: Lines,
    out: KChunks,
    written: u64,
    hit: bool,
}

fn start_rg(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let b = ctx.live_budget();
    let frame = Search {
        opts: Options::new(args), scanner: Scanner::default(), stage: Stage::Args,
        request: 0, scan: PatternScan::default(), matcher: Matcher::new(Policy::default(), b),
        io: None, chunks: KChunks::new_in(b), remaining: ctx.limits().vals[I_INPUT_BYTES],
        saved: None, many: false, stdin: false,
        decoder: None, compressed: 0, expanded: 0, entries: 0, bound: 0,
        project: Projection::default(), base: 0, end: 0, number: 0,
        whole: KVec::new_in(b), spans: KVec::new_in(b), first: 0, row_len: 0, continued: false,
        replace: Replacement::default(), rendered: KBytes::new_in(b),
        hits: Matches::new(b), selected: None, count: 0, occurrences: 0,
        walk: Walk::new(ctx), path: KBytes::new_in(b), input: KBytes::new_in(b),
        lines: Lines::default(), out: KChunks::new_in(b), written: 0, hit: false,
    };
    finish_frame(ctx, frame)
}

impl Search {
    fn skip(&self) -> Stage {
        if self.stdin { Stage::Flush } else { Stage::Walk }
    }

    fn gzip(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        let left = |name, used| {
            let i = limits::index_of(name).ok_or(Fail::Input)?;
            ctx.limits().vals.get(i).and_then(|v| v.checked_sub(used))
                .map(|n| (n, i)).ok_or(Fail::Mem(MemError::Limit(limits::id_of_index(i))))
        };
        self.compressed = self.compressed.saturating_add(self.input.len() as u64);
        self.entries += 1;
        left("maxArchiveCompressedBytes", self.compressed)?;
        left("maxArchiveEntries", self.entries)?;
        let (cap, id) = left("maxArchiveBytes", self.expanded)?.min(left("maxArchiveEntryBytes", 0)?);
        self.bound = id;
        self.decoder = Some(Decoder::new(ctx.live_budget(), cap));
        self.stage = Stage::Inflate;
        Ok(())
    }
}

impl CmdFrame for Search {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if outcome.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            match self.stage {
                Stage::Args => match self.scanner.poll(ctx, &mut self.opts)? {
                    Scan::Yield => return Ok(CmdPoll::Yield),
                    Scan::Exit(code) => return Ok(CmdPoll::Done(code)),
                    Scan::Ready if self.opts.flags.files => self.stage = Stage::Walk,
                    Scan::Ready => {
                        let f = &self.opts.flags;
                        self.matcher = Matcher::new(Policy {
                            fixed: f.fixed, whole_word: f.word, whole_line: f.line, multiline: f.multiline,
                            ignore_case: (f.case != Case::Smart).then_some(f.case == Case::Ignore),
                        }, ctx.live_budget());
                        self.stage = Stage::Pattern;
                    }
                    Scan::Listing(text) => {
                        support::check_out_len(ctx, "rg", text.len() as u64)?;
                        self.out.try_append(text.as_bytes())?;
                        self.hit = true;
                        self.stage = Stage::Flush;
                    }
                },
                Stage::Pattern => {
                    self.scan = PatternScan::default();
                    match self.opts.patterns.get(self.request) {
                        None if self.opts.roots().is_empty() && !ctx.stdin().is_empty() => {
                            self.stdin = true;
                            self.path.try_extend_from_slice(b"<stdin>")?;
                            self.chunks = core::mem::replace(ctx.stdin(), KChunks::new_in(self.input.budget()));
                            self.stage = Stage::Copy;
                        }
                        None => self.stage = Stage::Walk,
                        Some(Pattern::Text(_)) => self.stage = Stage::Compile,
                        Some(&Pattern::File(loc)) => {
                            let path = self.opts.value(loc);
                            if path.len() > 4096 { return Err(Fail::Work); }
                            self.io = Some(VfsAccess::read_all_metered(ctx, path, self.remaining)?);
                            self.stage = Stage::Read;
                        }
                    }
                }
                Stage::Read => {
                    let io = self.io.as_mut().ok_or(Fail::Input)?;
                    match io.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(p) => return Ok(p),
                        VfsPoll::Ready(Ok(VfsReply::Bytes(data))) => self.chunks = data,
                        VfsPoll::Ready(Err(Code::NoSpace)) => return Err(MemError::Ceiling.into()),
                        VfsPoll::Ready(Err(Code::TooLarge)) => return Err(Fail::Input),
                        _ if self.request == self.opts.patterns.len() => {
                            self.io = None;
                            self.stage = Stage::Walk;
                            continue;
                        }
                        _ => return Ok(CmdPoll::Done(2)),
                    }
                    self.io = None;
                    self.stage = Stage::Copy;
                }
                Stage::Copy => {
                    let mut buf = [0; BYTE_CHUNK];
                    let n = self.chunks.read_at(0, &mut buf);
                    self.remaining = self.remaining.checked_sub(n as u64).ok_or(Fail::Input)?;
                    let bytes = buf.get(..n).ok_or(Fail::Input)?;
                    self.input.try_extend_from_slice(bytes)?;
                    self.chunks.drain_front(n, |_| {});
                    if self.chunks.is_empty() {
                        self.base = 0;
                        if self.request < self.opts.patterns.len() { self.stage = Stage::Compile; }
                        else if self.opts.flags.zip && self.input.starts_with(&[31, 139]) { self.gzip(ctx)?; }
                        else { self.stage = Stage::Inspect; }
                    }
                }
                Stage::Inflate => {
                    let decoder = self.decoder.as_mut().ok_or(Fail::Input)?;
                    let mut fuel = 32;
                    let result = decoder.poll(&self.input, &mut fuel);
                    ctx.charge_work(32 - fuel)?;
                    match result {
                        Ok(false) => continue,
                        Err(Error::Memory(e)) => return Err(e.into()),
                        Err(Error::OutputLimit) => return Err(MemError::Limit(limits::id_of_index(self.bound)).into()),
                        Err(_) => {
                            self.decoder = None;
                            self.stage = self.skip();
                        }
                        Ok(true) => {
                            self.input = self.decoder.take().and_then(Decoder::into_output).ok_or(Fail::Input)?;
                            self.expanded += self.input.len() as u64;
                            self.stage = Stage::Inspect;
                        }
                    }
                }
                Stage::Inspect => {
                    if !self.opts.flags.text && self.base < self.input.len() {
                        let end = self.input.len().min(self.base.saturating_add(BYTE_CHUNK));
                        if self.input.get(self.base..end).ok_or(Fail::Input)?.contains(&0) {
                            self.stage = self.skip();
                        }
                        self.base = end;
                    } else if self.opts.flags.multiline {
                        self.base = 0;
                        self.end = self.input.len();
                        self.hits = Matches::new(ctx.live_budget());
                        self.stage = Stage::Match;
                    } else {
                        self.stage = Stage::Project;
                    }
                }
                Stage::Compile => {
                    let pat = self.opts.patterns.get(self.request).ok_or(Fail::Arguments)?;
                    let data = match *pat {
                        Pattern::Text(loc) => self.opts.value(loc),
                        Pattern::File(_) => self.input.as_slice(),
                    };
                    let file = matches!(pat, Pattern::File(_));
                    match self.scan.poll(ctx, data, file, self.opts.flags.case)? {
                        rg_args::Next::Yield => return Ok(CmdPoll::Yield),
                        rg_args::Next::Pattern { bytes, .. } => {
                            if !self.matcher.push(ctx, bytes)? {
                                support::write_stderr_parts(ctx, &[b"rg: invalid regex: ", bytes, b"\n"])?;
                                return Ok(CmdPoll::Done(2));
                            }
                        }
                        rg_args::Next::End => {
                            self.input.clear();
                            self.request += 1;
                            self.stage = Stage::Pattern;
                        }
                    }
                }
                Stage::Walk => {
                    // Look ahead once. A missing second root leaves one explicit file unprefixed.
                    let next = if self.many && self.saved.is_some() {
                        Next::File(self.saved.take().ok_or(Fail::Input)?)
                    } else { self.walk.poll(ctx, &self.opts, outcome.take())? };
                    let file = match next {
                        Next::Pending(p) => return Ok(p),
                        Next::End => match self.saved.take() {
                            Some(file) => file,
                            None => { self.stage = Stage::Flush; continue; }
                        },
                        Next::File(file) if self.opts.flags.files => {
                            self.path = file.display;
                            self.stage = Stage::Finish;
                            continue;
                        }
                        Next::File(file) if self.many => file,
                        Next::File(file) => {
                            self.many = !file.explicit || self.saved.is_some();
                            let Some(first) = self.saved.replace(file) else { continue; };
                            first
                        }
                    };
                    self.input.clear();
                    self.path = file.display;
                    self.io = Some(VfsAccess::read_all_metered(ctx, &file.read, self.remaining)?);
                    self.stage = Stage::Read;
                }
                Stage::Project => match self.project.poll(ctx, &self.input, &self.whole)? {
                    rg_events::Next::Yield => return Ok(CmdPoll::Yield),
                    rg_events::Next::Done => self.stage = Stage::Finish,
                    rg_events::Next::Line(row) => {
                        self.number = row.number;
                        self.base = row.base;
                        self.end = row.base + row.text.len();
                        self.continued = row.continued;
                        self.spans.clear();
                        if self.opts.flags.multiline {
                            self.row_len = row.spans.len();
                            self.stage = Stage::Select;
                        } else {
                            self.hits = Matches::new(ctx.live_budget());
                            self.stage = Stage::Match;
                        }
                    }
                },
                Stage::Match => {
                    let text = self.input.get(self.base..self.end).ok_or(Fail::Input)?;
                    if !self.hits.poll(ctx, &mut self.matcher, text)? { return Ok(CmdPoll::Yield); }
                    self.stage = Stage::Map;
                }
                Stage::Map => {
                    // The matcher keeps captures. Only the spans cross into the two sinks.
                    let multi = self.opts.flags.multiline;
                    let spans = if multi { &mut self.whole } else { &mut self.spans };
                    if let Some(span) = self.hits.span(spans.len()) {
                        spans.try_push(span)?;
                    } else {
                        self.stage = if multi { Stage::Project } else { Stage::Select };
                    }
                }
                Stage::Select => {
                    let f = &self.opts.flags;
                    if self.spans.len() < self.row_len {
                        let s = self.whole.get(self.first).ok_or(Fail::Input)?;
                        self.spans.try_push(Span {
                            start: s.start.checked_sub(self.base).ok_or(Fail::Input)?,
                            end: s.end.checked_sub(self.base).ok_or(Fail::Input)?,
                        })?;
                        self.first += 1;
                        continue;
                    }
                    self.selected = None;
                    self.rendered.clear();
                    self.stage = Stage::Show;
                    if (self.continued || !self.spans.is_empty()) != f.invert {
                        self.count += 1;
                        self.occurrences += self.spans.len() as u64;
                        self.selected = Some(self.count);
                        if f.only_matching && f.multiline && !f.passthru {
                            if let Some(last) = self.spans.last() {
                                self.end = self.end.max(self.base + last.end);
                            }
                        }
                        if f.replace.is_some() && !f.multiline && !f.invert {
                            self.replace = Replacement::default();
                            self.stage = Stage::Replace;
                        }
                    }
                }
                Stage::Replace => {
                    let text = self.input.get(self.base..self.end).ok_or(Fail::Input)?;
                    let template = self.opts.value(self.opts.flags.replace.ok_or(Fail::Arguments)?);
                    if !self.replace.poll(ctx, &self.matcher, &self.hits, text, template, &mut self.rendered)? {
                        return Ok(CmdPoll::Yield);
                    }
                    self.stage = Stage::Show;
                }
                Stage::Show => {
                    let file = File { opts: &self.opts, path: &self.path, input: &self.input,
                        names: self.many, numbers: self.many || self.stdin };
                    let line = Line { number: self.number, base: self.base,
                        text: self.input.get(self.base..self.end).ok_or(Fail::Input)?,
                        hit: self.selected, spans: &self.spans,
                        rendered: if self.opts.flags.replace.is_some() && !self.opts.flags.multiline
                            && !self.opts.flags.invert { core::slice::from_ref(&self.rendered) } else { &[] } };
                    match self.lines.poll_line(ctx, &mut self.out, &file, &line)? {
                        CmdPoll::Done(_) => self.stage = Stage::Project,
                        pending => return Ok(pending),
                    }
                }
                Stage::Finish => {
                    let file = File { opts: &self.opts, path: &self.path, input: &self.input,
                        names: self.many, numbers: self.many || self.stdin };
                    match self.lines.finish(ctx, &mut self.out, &file, self.count, self.occurrences)? {
                        CmdPoll::Done(code) => self.hit |= code == 0,
                        pending => return Ok(pending),
                    }
                    self.project = Projection::default();
                    self.lines = Lines::default();
                    self.whole.clear();
                    self.first = 0;
                    self.count = 0;
                    self.occurrences = 0;
                    self.stage = self.skip();
                }
                Stage::Flush => return match support::flush_chunks(ctx, &self.out, &mut self.written)? {
                    CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(!self.hit))),
                    pending => Ok(pending),
                },
            }
        }
    }
}
