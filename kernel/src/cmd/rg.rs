use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
    KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::{inflate::{Decoder, Error}, limits, regex::Span};
use crate::{fiber::BYTE_CHUNK, fs::Code, limits::I_INPUT_BYTES, mem::MemError};
use super::parts::{
    rg_args::{self, Case, Options, Pattern, PatternScan, Scan, Scanner},
    rg_match::{Matcher, Matches, Policy, Replacement},
    rg_events::{self, Event, Events, Projection, Stats},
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

enum Stage {
    Args, Pattern, Read, Copy, Inflate, Inspect, Compile, Walk, Project, Match, Map, Select,
    Rematch, Replace, Parts, Begin, Json, Show, Finish, Summary, Flush,
}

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
    binary: bool,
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
    offset: u64,
    units: u64,
    events: Events,
    json_rows: bool,
    totals: Stats,
    hits: Matches,
    whole: KVec<Span>,
    spans: KVec<Span>,
    first: usize,
    row_len: usize,
    continued: bool,
    replace: Replacement,
    rendered: KBytes,
    pieces: KVec<KBytes>,
    token: usize,
    pending: Option<Span>,
    staged: u64,
    selected: Option<u64>,
    gap: Option<usize>,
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
        saved: None, many: false, stdin: false, binary: false,
        decoder: None, compressed: 0, expanded: 0, entries: 0, bound: 0,
        project: Projection::default(), base: 0, end: 0, number: 0,
        offset: 0, units: 0, events: Events::default(), json_rows: false, totals: Stats::default(),
        whole: KVec::new_in(b), spans: KVec::new_in(b), first: 0, row_len: 0, continued: false,
        replace: Replacement::default(), rendered: KBytes::new_in(b),
        pieces: KVec::new_in(b), token: 0, pending: None, staged: 0,
        hits: Matches::new(b), selected: None, gap: None, count: 0, occurrences: 0,
        walk: Walk::new(ctx), path: KBytes::new_in(b), input: KBytes::new_in(b),
        lines: Lines::default(), out: KChunks::new_in(b), written: 0, hit: false,
    };
    finish_frame(ctx, frame)
}

impl Search {
    fn skip(&self) -> Stage {
        if self.stdin { Stage::Summary } else { Stage::Walk }
    }

    // -o substitutes only explicit captures. The line replacement callback's
    // extra offset and input arguments do not exist in this mode.
    fn part(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        let index = self.pieces.len();
        if index == self.spans.len() {
            self.stage = Stage::Show;
            return Ok(());
        }
        let template = self.opts.value(self.opts.flags.replace.ok_or(Fail::Arguments)?);
        let rest = template.get(self.token..).ok_or(Fail::Arguments)?;
        let bytes = if let Some(s) = self.pending {
            let end = s.end.min(s.start.saturating_add(BYTE_CHUNK));
            self.pending = (end < s.end).then_some(Span { start: end, end: s.end });
            self.input.get(s.start..end).ok_or(Fail::Input)?
        } else if rest.is_empty() {
            self.pieces.try_push(core::mem::replace(&mut self.rendered, KBytes::new_in(ctx.live_budget())))?;
            self.token = 0;
            return Ok(());
        } else if self.opts.flags.multiline && rest.starts_with(b"$0") {
            self.token += 2;
            b"$&"
        } else if !self.opts.flags.multiline && rest.first() == Some(&b'$')
            && matches!(rest.get(1), Some(b'&' | b'0'..=b'9')) {
            let mut group = 0usize;
            self.token += 1;
            if rest.get(1) == Some(&b'&') { self.token += 1; }
            else {
                for &d in rest.iter().skip(1).take(20).take_while(|b| b.is_ascii_digit()) {
                    group = group.saturating_mul(10).saturating_add(usize::from(d - b'0'));
                    self.token += 1;
                }
            }
            self.pending = self.hits.capture(index, group)
                .map(|s| Span { start: self.base + s.start, end: self.base + s.end });
            return Ok(());
        } else {
            let n = 1 + rest.iter().skip(1).take(BYTE_CHUNK - 1).take_while(|&&b| b != b'$').count();
            self.token += n;
            rest.get(..n).ok_or(Fail::Arguments)?
        };
        self.staged = self.staged.saturating_add(bytes.len() as u64);
        support::check_out_len(ctx, "rg", self.staged)?;
        self.rendered.try_extend_from_slice(bytes)?;
        Ok(())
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
                        let f = &mut self.opts.flags;
                        if f.multiline {
                            f.passthru = false;
                            if f.invert {
                                f.before = 0;
                                f.after = 0;
                            }
                            if f.only_matching {
                                f.line_number.get_or_insert(f.column || f.vimgrep);
                                // -c and -v select rows even with -o.
                                f.only_matching = !f.count && !f.invert;
                            }
                        }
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
                            self.opts.flags.no_filename = true;
                            self.opts.flags.text = true;
                            self.opts.flags.stats = false;
                            self.opts.flags.json = false;
                            self.path.try_extend_from_slice(b"(standard input)")?;
                            self.chunks = core::mem::replace(ctx.stdin(), KChunks::new_in(self.input.budget()));
                            self.stage = Stage::Copy;
                        }
                        None => self.stage = Stage::Walk,
                        Some(Pattern::Text(_)) => self.stage = Stage::Compile,
                        Some(&Pattern::File(loc)) => {
                            let path = self.opts.value(loc);
                            if path == b"-" {
                                self.chunks = core::mem::replace(ctx.stdin(), KChunks::new_in(self.input.budget()));
                                self.stage = Stage::Copy;
                                continue;
                            }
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
                        _ => {
                            let Some(&Pattern::File(loc)) = self.opts.patterns.get(self.request)
                                else { return Err(Fail::Arguments); };
                            support::write_stderr_parts(ctx,
                                &[b"rg: ", self.opts.value(loc), b": No such file or directory\n"])?;
                            return Ok(CmdPoll::Done(2));
                        }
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
                        self.units = 0;
                        self.base = 0;
                        if self.request < self.opts.patterns.len() { self.stage = Stage::Compile; }
                        else {
                            self.binary = false;
                            self.totals.searches += 1;
                            if self.opts.flags.zip && self.path.ends_with(b".gz") && self.input.starts_with(&[31, 139]) {
                                self.gzip(ctx)?;
                            } else { self.stage = Stage::Inspect; }
                        }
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
                    let f = &self.opts.flags;
                    // Both the NUL prefix and the reported size use UTF-16 units.
                    const PREFIX: u64 = 8192;
                    let sniff = !f.text && !self.binary && self.units < PREFIX;
                    if self.base < self.input.len() && (sniff || f.stats || f.json) {
                        let mut end = self.input.len().min(self.base.saturating_add(BYTE_CHUNK));
                        for _ in 0..3 {
                            if !matches!(self.input.get(end), Some(0x80..=0xbf)) { break; }
                            end -= 1;
                        }
                        let chunk = self.input.get(self.base..end).ok_or(Fail::Input)?;
                        if sniff {
                            if let Some(n) = chunk.iter().position(|&b| b == 0) {
                                let before = chunk.get(..n).ok_or(Fail::Input)?;
                                self.binary = self.units + support::utf8::utf16_len(before) < PREFIX;
                            }
                        }
                        self.units += support::utf8::utf16_len(chunk);
                        self.base = end;
                        continue;
                    }
                    self.totals.bytes_searched += self.units;
                    // Quiet text search still accounts for all input after the first hit.
                    if self.binary || (f.multiline && f.quiet && !f.json && self.totals.files_matched != 0) {
                        self.stage = Stage::Walk;
                    } else if f.multiline {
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
                            // R2 compiles one operand synchronously. Bound that unit by L8a's program cap.
                            if bytes.len() > crate::regex::MAX_PROGRAM_INSTS { return Err(Fail::Work); }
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
                            None => { self.stage = Stage::Summary; continue; }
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
                        self.offset = row.absolute_offset;
                        self.number = row.number;
                        self.base = row.base;
                        self.end = row.base + row.text.len();
                        self.continued = row.continued;
                        self.spans.clear();
                        if self.opts.flags.multiline && !self.json_rows {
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
                    let multi = self.opts.flags.multiline && !self.json_rows;
                    let spans = if multi { &mut self.whole } else { &mut self.spans };
                    // -U limits whole matches before projecting them onto rows.
                    if multi && matches!(self.opts.flags.max_count, Some(n) if n > 0 && spans.len() as u64 == n) {
                        self.stage = Stage::Project;
                    } else if let Some(span) = self.hits.span(spans.len()) {
                        spans.try_push(span)?;
                    } else if self.json_rows {
                        self.stage = Stage::Json;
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
                    let previous = self.selected.take();
                    self.rendered.clear();
                    self.stage = if f.json { Stage::Project } else { Stage::Show };
                    if (self.continued || !self.spans.is_empty()) != f.invert
                        && !(f.multiline && f.invert && f.count_matches) {
                        self.count += 1;
                        self.occurrences += self.spans.len() as u64;
                        self.selected = Some(if f.multiline { 1 } else { self.count });
                        if f.json {
                            if !f.quiet && !f.multiline {
                                self.stage = if self.count == 1 { Stage::Begin } else { Stage::Json };
                            }
                            continue;
                        }
                        // Without context, multiline groups still have separators.
                        // With context the line sink already joins adjacent windows.
                        if f.multiline && !f.invert && previous.is_none() && self.count > 1
                            && f.before == 0 && f.after == 0 && !f.quiet && !f.count
                            && !f.count_matches && !f.files_with_matches && !f.files_without_match {
                            self.gap = Some(0);
                        }
                        if f.only_matching && f.multiline {
                            if let Some(last) = self.spans.last() {
                                self.end = self.end.max(self.base + last.end);
                            }
                        }
                        if f.replace.is_some() && !f.invert && !f.quiet && !f.count && !f.count_matches {
                            self.replace = Replacement::default();
                            if f.only_matching && !f.passthru {
                                self.staged = self.out.len();
                                self.stage = Stage::Parts;
                            } else if f.multiline {
                                self.hits = Matches::new(ctx.live_budget());
                                self.stage = Stage::Rematch;
                            } else {
                                self.stage = Stage::Replace;
                            }
                        }
                    }
                }
                Stage::Rematch => {
                    // Multiline selection spans the file, but replacement is applied to each row.
                    let text = self.input.get(self.base..self.end).ok_or(Fail::Input)?;
                    if !self.hits.poll(ctx, &mut self.matcher, text)? { return Ok(CmdPoll::Yield); }
                    self.stage = Stage::Replace;
                }
                Stage::Parts => self.part(ctx)?,
                Stage::Replace => {
                    let text = self.input.get(self.base..self.end).ok_or(Fail::Input)?;
                    let template = self.opts.value(self.opts.flags.replace.ok_or(Fail::Arguments)?);
                    if !self.replace.poll(ctx, &self.matcher, &self.hits, text, template, &mut self.rendered)? {
                        return Ok(CmdPoll::Yield);
                    }
                    self.stage = Stage::Show;
                }
                Stage::Begin => {
                    if !self.events.poll(ctx, &mut self.out, &self.path, Event::Begin)? {
                        return Ok(CmdPoll::Yield);
                    }
                    self.stage = if self.json_rows { Stage::Project } else { Stage::Json };
                }
                Stage::Json => {
                    let line = rg_events::Line {
                        text: self.input.get(self.base..self.end).ok_or(Fail::Input)?,
                        number: self.number, base: 0, absolute_offset: self.offset,
                        spans: &self.spans, continued: self.continued,
                    };
                    if !self.events.poll(ctx, &mut self.out, &self.path, Event::Match(line))? {
                        return Ok(CmdPoll::Yield);
                    }
                    self.stage = Stage::Project;
                }
                Stage::Show => {
                    if let Some(pos) = self.gap {
                        let rest = self.opts.separator().get(pos..).ok_or(Fail::Arguments)?;
                        let n = rest.len().min(BYTE_CHUNK);
                        support::check_out_len(ctx, "rg", self.out.len() + rest.len() as u64 + 1)?;
                        self.out.try_append(rest.get(..n).ok_or(Fail::Arguments)?)?;
                        if n < rest.len() {
                            self.gap = Some(pos + n);
                            continue;
                        }
                        self.out.try_append(b"\n")?;
                        self.gap = None;
                    }
                    let file = File { opts: &self.opts, path: &self.path, input: &self.input,
                        names: self.many, numbers: self.many || self.stdin };
                    let line = Line { number: self.number, base: self.base,
                        text: self.input.get(self.base..self.end).ok_or(Fail::Input)?,
                        hit: self.selected, spans: &self.spans,
                        rendered: if !self.pieces.is_empty() { &self.pieces }
                            else if self.opts.flags.replace.is_some() && !self.opts.flags.invert {
                                core::slice::from_ref(&self.rendered)
                            } else { &[] } };
                    match self.lines.poll_line(ctx, &mut self.out, &file, &line)? {
                        CmdPoll::Done(_) => {
                            self.pieces.clear();
                            self.stage = Stage::Project;
                        }
                        pending => return Ok(pending),
                    }
                }
                Stage::Finish => {
                    let f = &self.opts.flags;
                    let matched = self.count > 0;
                    let spans = f.count_matches || f.only_matching || (f.multiline && !f.count);
                    let stats = Stats { searches: 1, files_matched: u64::from(matched),
                        bytes_searched: self.units,
                        matches: if spans && !f.invert { self.occurrences } else { self.count } };
                    if f.json && !f.files {
                        // Only the counters use limited whole-file spans. JSON match
                        // events search each row independently in a matching file.
                        if matched && !f.quiet && f.multiline && !self.json_rows {
                            self.json_rows = true;
                            self.project = Projection::default();
                            self.whole.clear();
                            self.stage = Stage::Begin;
                            continue;
                        }
                        if matched && !f.quiet && !self.events.poll(ctx, &mut self.out, &self.path, Event::End(stats))? {
                            return Ok(CmdPoll::Yield);
                        }
                        self.json_rows = false;
                        self.hit |= matched;
                    } else {
                        let file = File { opts: &self.opts, path: &self.path, input: &self.input,
                            names: self.many, numbers: self.many || self.stdin };
                        match self.lines.finish(ctx, &mut self.out, &file, self.count, self.occurrences)? {
                            CmdPoll::Done(code) => self.hit |= code == 0,
                            pending => return Ok(pending),
                        }
                    }
                    self.totals.files_matched += stats.files_matched;
                    self.totals.matches += stats.matches;
                    self.project = Projection::default();
                    self.lines = Lines::default();
                    self.whole.clear();
                    self.first = 0;
                    self.count = 0;
                    self.occurrences = 0;
                    self.stage = self.skip();
                }
                Stage::Summary => {
                    let f = &self.opts.flags;
                    if (f.stats || f.json) && self.totals.searches != 0 {
                        self.hit |= f.json && f.files_without_match;
                        let event = if f.json { Event::Summary(self.totals) } else { Event::Stats(self.totals) };
                        if !self.events.poll(ctx, &mut self.out, b"", event)? { return Ok(CmdPoll::Yield); }
                    }
                    self.stage = Stage::Flush;
                }
                Stage::Flush => return match support::flush_chunks(ctx, &self.out, &mut self.written)? {
                    CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(!self.hit))),
                    pending => Ok(pending),
                },
            }
        }
    }
}
