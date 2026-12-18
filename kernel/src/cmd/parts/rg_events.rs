//! L16d S6. R5 owns counters and retains the input and spans across yields.
use crate::cmd::{support, CmdCtx};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::KChunks;
use crate::regex::{decode_scalar, Span, RAW_BYTE_BASE};

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub searches: u64,
    pub files_matched: u64,
    pub bytes_searched: u64,
    // Both reported counts use the selected mode's count, even for --count-matches.
    pub matches: u64,
}

struct Sink<'a, 'b> {
    ctx: &'a CmdCtx<'b>,
    out: &'a mut KChunks,
}

// The sandbox virtual clock does not advance during search.
const TIME: &[u8] = br#"{"secs":0,"nanos":0,"human":"0s"}"#;

impl Sink<'_, '_> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Fail> {
        support::check_out_len(self.ctx, "rg", self.out.len().saturating_add(bytes.len() as u64))?;
        self.out.try_append(bytes)?;
        Ok(())
    }

    fn number(&mut self, n: u64) -> Result<(), Fail> {
        self.put(support::fmt_u64(n, &mut [0; 20]))
    }

    fn stats(&mut self, s: Stats, json: bool) -> Result<(), Fail> {
        if json {
            self.put(br#","stats":{"elapsed":"#)?;
            self.put(TIME)?;
            self.put(br#","searches":"#)?;
            self.number(s.searches)?;
            self.put(br#","searches_with_match":"#)?;
            self.number(s.files_matched)?;
            self.put(br#","bytes_searched":"#)?;
            self.number(s.bytes_searched)?;
            self.put(br#","bytes_printed":0,"matched_lines":"#)?;
            self.number(s.matches)?;
            self.put(br#","matches":"#)?;
            self.number(s.matches)?;
            self.put(b"}}}\n")
        } else {
            self.put(b"\n")?;
            self.number(s.matches)?;
            self.put(b" matches\n")?;
            self.number(s.matches)?;
            self.put(b" matched lines\n")?;
            self.number(s.files_matched)?;
            self.put(b" files contained matches\n")?;
            self.number(s.searches)?;
            self.put(b" files searched\n")?;
            self.number(s.bytes_searched)?;
            self.put(b" bytes searched\n")
        }
    }
}

// Stop at a scalar boundary, even when a window ends in a continuation byte.
fn window(bytes: &[u8]) -> &[u8] {
    if bytes.len() <= BYTE_CHUNK { return bytes; }
    let mut end = BYTE_CHUNK;
    for _ in 0..3 {
        if !bytes.get(end).is_some_and(|b| b & 0xc0 == 0x80) { break; }
        end -= 1;
    }
    bytes.get(..end).unwrap_or_default()
}

impl Sink<'_, '_> {
    // Copy runs between escapes directly into the bounded output.
    fn escape(&mut self, bytes: &[u8]) -> Result<(), Fail> {
        let (mut start, mut pos) = (0, 0);
        while pos < bytes.len() {
            let (cp, len) = decode_scalar(bytes, pos);
            let control;
            let escaped: &[u8] = match cp {
                8 => b"\\b", 9 => b"\\t", 10 => b"\\n", 12 => b"\\f", 13 => b"\\r",
                34 => b"\\\"", 92 => b"\\\\",
                0..=31 => {
                    let lo = (cp & 15) as u8;
                    control = [b'\\', b'u', b'0', b'0', b'0' + (cp >> 4) as u8,
                        if lo < 10 { b'0' + lo } else { b'a' + lo - 10 }];
                    &control
                }
                RAW_BYTE_BASE.. => "�".as_bytes(),
                _ => { pos += len; continue; }
            };
            self.put(bytes.get(start..pos).ok_or(Fail::Arguments)?)?;
            self.put(escaped)?;
            pos += len;
            start = pos;
        }
        self.put(bytes.get(start..).ok_or(Fail::Arguments)?)
    }
}

/// Half-open spans use the same byte coordinates as base. Text excludes LF.
/// For a single line with line-relative spans, pass base = 0.
#[derive(Clone, Copy)]
pub struct Line<'a> {
    pub text: &'a [u8],
    pub number: u64,
    pub base: usize,
    pub absolute_offset: u64,
    pub spans: &'a [Span],
    pub continued: bool,
}

impl Line<'_> {
    /// A crossing span belongs to its first line for -o. JSON reports only
    /// complete line-local matches, even when the file counters include more.
    fn local(&self) -> &[Span] {
        match self.spans.split_last() {
            Some((last, rest)) if last.end > self.base.saturating_add(self.text.len()) => rest,
            _ => self.spans,
        }
    }
}

pub enum Next<'a> { Yield, Line(Line<'a>), Done }

/// Single pass over a file and its ordered nonoverlapping R2 matches. No line
/// index or per-line allocation. R4 can use unmatched rows for context.
#[derive(Default)]
pub struct Projection {
    base: usize,
    pos: usize,
    number: u64,
    units: u64,
    offset: u64,
    first: usize,
    next: usize,
}

impl Projection {
    #[inline(never)]
    pub fn poll<'a>(&mut self, ctx: &mut CmdCtx<'_>, input: &'a [u8], spans: &'a [Span])
        -> Result<Next<'a>, Fail>
    {
        if spans.len() as u64 > ctx.limits().vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
        while !ctx.should_yield() {
            ctx.charge_work(1)?;
            if self.base >= input.len() { return Ok(Next::Done); }
            let part = window(input.get(self.pos..).ok_or(Fail::Arguments)?);
            let line = part.split(|&b| b == b'\n').next().ok_or(Fail::Arguments)?;
            self.pos += line.len();
            self.units += support::utf8::utf16_len(line);
            if line.len() == part.len() && self.pos < input.len() { continue; }

            let previous = self.next.checked_sub(1).and_then(|i| spans.get(i));
            if let Some(span) = spans.get(self.next) {
                if span.start > span.end || span.end > input.len()
                    || previous.is_some_and(|p| p.end > span.start) { return Err(Fail::Arguments); }
                if span.start <= self.pos {
                    self.next += 1;
                    continue;
                }
            }
            self.number += 1;
            let row = Line {
                text: input.get(self.base..self.pos).ok_or(Fail::Arguments)?,
                number: self.number, base: self.base, absolute_offset: self.offset,
                spans: spans.get(self.first..self.next).ok_or(Fail::Arguments)?,
                continued: self.first.checked_sub(1).and_then(|i| spans.get(i))
                    .is_some_and(|p| p.end > self.base),
            };
            self.first = self.next;
            self.pos += usize::from(self.pos < input.len());
            self.base = self.pos;
            self.offset = self.units + 1;
            self.units = self.offset;
            return Ok(Next::Line(row));
        }
        Ok(Next::Yield)
    }
}

#[derive(Clone, Copy)]
pub enum Event<'a> { Begin, Match(Line<'a>), End(Stats), Summary(Stats), Stats(Stats) }

#[derive(Default)]
enum Phase { #[default] Start, Path, Text, Gap, Match }

#[derive(Default)]
pub struct Events {
    phase: Phase,
    pos: usize,
    index: usize,
    units: u64,
    start: u64,
}

impl Events {
    /// Reuse the same path, event and output until true. Emit Begin and End
    /// for hits only, and a Summary even when all searches miss.
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, path: &[u8], event: Event<'_>)
        -> Result<bool, Fail>
    {
        loop {
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let mut sink = Sink { ctx, out };
            match self.phase {
                Phase::Start => {
                    let kind: &[u8] = match event {
                        Event::Stats(s) => { sink.stats(s, false)?; return Ok(true); }
                        Event::Summary(s) => {
                            sink.put(br#"{"type":"summary","data":{"elapsed_total":"#)?;
                            sink.put(TIME)?;
                            sink.stats(s, true)?;
                            return Ok(true);
                        }
                        Event::Begin => b"begin",
                        Event::End(_) => b"end",
                        Event::Match(row) => {
                            if row.spans.len() as u64 > ctx.limits().vals[I_ARRAY_ELEMENTS] {
                                return Err(Fail::Elements);
                            }
                            if row.local().is_empty() { return Ok(true); }
                            b"match"
                        }
                    };
                    sink.put(br#"{"type":""#)?;
                    sink.put(kind)?;
                    sink.put(br#"","data":{"path":{"text":""#)?;
                    self.phase = Phase::Path;
                }
                Phase::Path => {
                    let part = window(path.get(self.pos..).ok_or(Fail::Arguments)?);
                    sink.escape(part)?;
                    self.pos += part.len();
                    if self.pos < path.len() { continue; }
                    self.pos = 0;
                    sink.put(br#""}"#)?;
                    match event {
                        Event::Begin => sink.put(b"}}\n")?,
                        Event::End(s) => {
                            sink.put(br#","binary_offset":null"#)?;
                            sink.stats(s, true)?;
                        }
                        Event::Match(_) => {
                            sink.put(br#","lines":{"text":""#)?;
                            self.phase = Phase::Text;
                            continue;
                        }
                        _ => return Err(Fail::Arguments),
                    }
                    break;
                }
                Phase::Text => {
                    let Event::Match(row) = event else { return Err(Fail::Arguments); };
                    let part = window(row.text.get(self.pos..).ok_or(Fail::Arguments)?);
                    sink.escape(part)?;
                    self.pos += part.len();
                    if self.pos < row.text.len() { continue; }
                    sink.put(br#"\n"},"line_number":"#)?;
                    sink.number(row.number)?;
                    sink.put(br#","absolute_offset":"#)?;
                    sink.number(row.absolute_offset)?;
                    sink.put(br#","submatches":["#)?;
                    self.pos = 0;
                    self.phase = Phase::Gap;
                }
                Phase::Gap | Phase::Match => {
                    let Event::Match(row) = event else { return Err(Fail::Arguments); };
                    let Some(span) = row.local().get(self.index) else {
                        sink.put(b"]}}\n")?;
                        break;
                    };
                    let gap = matches!(self.phase, Phase::Gap);
                    let until = if gap { span.start } else { span.end };
                    let stop = until.checked_sub(row.base).ok_or(Fail::Arguments)?;
                    let part = window(row.text.get(self.pos..stop).ok_or(Fail::Arguments)?);
                    if !gap { sink.escape(part)?; }
                    self.pos += part.len();
                    self.units += support::utf8::utf16_len(part);
                    if self.pos < stop { continue; }
                    if gap {
                        if self.index != 0 { sink.put(b",")?; }
                        sink.put(br#"{"match":{"text":""#)?;
                        self.start = self.units;
                        self.phase = Phase::Match;
                    } else {
                        sink.put(br#""},"start":"#)?;
                        sink.number(self.start)?;
                        sink.put(br#","end":"#)?;
                        sink.number(self.units)?;
                        sink.put(b"}")?;
                        self.index += 1;
                        self.phase = Phase::Gap;
                    }
                }
            }
        }
        *self = Self::default();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::{dyn_frame, CmdFrame, CmdPoll};
    use crate::fiber::{CancelReason, Fiber, Opts, Outcome, Status, Step};
    use crate::fs::Vfs;
    use crate::mem::{Budget, KBox, KRc, LimitId};
    use crate::shell::{Config, Shell};

    type Check<T = ()> = Result<T, &'static str>;
    const DATA: &[u8] = b"foo food\nFOO\nnil\nfoo\n";
    const HITS: &[Span] = &[
        Span { start: 0, end: 3 }, Span { start: 4, end: 7 },
        Span { start: 9, end: 12 }, Span { start: 17, end: 20 },
    ];

    struct Probe {
        data: &'static [u8], spans: &'static [Span], stats: Stats, out: KChunks,
        projection: Projection, events: Events, pending: Option<Event<'static>>, written: u64, flushing: bool,
    }

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            loop {
                if self.flushing { return support::flush_chunks(ctx, &self.out, &mut self.written); }
                if let Some(event) = self.pending {
                    if !self.events.poll(ctx, &mut self.out, b"a.js", event)? { return Ok(CmdPoll::Yield); }
                    self.pending = match event {
                        Event::Stats(_) | Event::Summary(_) => { self.flushing = true; None },
                        Event::End(_) => Some(Event::Summary(self.stats)),
                        _ => None,
                    };
                    continue;
                }
                match self.projection.poll(ctx, self.data, self.spans)? {
                    Next::Yield => return Ok(CmdPoll::Yield),
                    Next::Done => self.pending = Some(Event::End(self.stats)),
                    Next::Line(row) => self.pending = Some(Event::Match(row)),
                }
            }
        }
    }

    fn probe(data: &'static [u8], spans: &'static [Span], matches: u64, plain: bool,
        overrides: &[(&str, u64)]) -> Check<Fiber>
    {
        let cap = 1 << 30;
        crate::mem::testing::reset(cap);
        let b = Budget::root(LimitId::HEADROOM, cap).map_err(|_| "budget")?;
        let root = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "fs")?;
        let cfg = Config { profile: 1, overrides, ..Config::default() };
        let sh = Shell::create(KRc::try_new_in(root, &b).map_err(|_| "vfs")?, &cfg, cap)
            .map_err(|_| "shell")?;
        let mut f = Fiber::spawn(KRc::try_new_in(sh, &b).map_err(|_| "rc")?, None,
            &Opts { script: b"exit $?", ..Opts::default() }).map_err(|_| "spawn")?;
        let stats = Stats { searches: 1, files_matched: u64::from(matches > 0), matches,
            bytes_searched: support::utf8::utf16_len(data) };
        let pending = if plain { Event::Stats(stats) } else if matches == 0 { Event::Summary(stats) } else { Event::Begin };
        let p = Probe { data, spans, stats, pending: Some(pending), out: KChunks::new_in(f.live_budget()),
            flushing: false, written: 0, projection: Projection::default(), events: Events::default() };
        f.active = Some(dyn_frame(KBox::try_new_in(p, f.live_budget()).map_err(|_| "frame")?));
        Ok(f)
    }

    fn run(mut f: Fiber, code: i32) -> Check<String> {
        for _ in 0..1000 {
            match f.run(1) {
                Step::OutOfFuel => continue,
                Step::Done(r) if r.exit == code && (code == 0 || r.status == Status::LimitExceeded) => {
                    let mut out = Vec::new();
                    f.drain_output(false, 1 << 20, |p| out.extend_from_slice(p));
                    return String::from_utf8(out).map_err(|_| "utf8");
                }
                _ => return Err("unexpected result"),
            }
        }
        Err("no progress")
    }

    #[test]
    fn recorded_events_and_stats() -> Check {
        let got = run(probe(DATA, HITS, 3, false, &[])?, 0)?;
        let expected = r#"{"type":"begin","data":{"path":{"text":"a.js"}}}
{"type":"match","data":{"path":{"text":"a.js"},"lines":{"text":"foo food\n"},"line_number":1,"absolute_offset":0,"submatches":[{"match":{"text":"foo"},"start":0,"end":3},{"match":{"text":"foo"},"start":4,"end":7}]}}
{"type":"match","data":{"path":{"text":"a.js"},"lines":{"text":"FOO\n"},"line_number":2,"absolute_offset":9,"submatches":[{"match":{"text":"FOO"},"start":0,"end":3}]}}
{"type":"match","data":{"path":{"text":"a.js"},"lines":{"text":"foo\n"},"line_number":4,"absolute_offset":17,"submatches":[{"match":{"text":"foo"},"start":0,"end":3}]}}
{"type":"end","data":{"path":{"text":"a.js"},"binary_offset":null,"stats":{"elapsed":{"secs":0,"nanos":0,"human":"0s"},"searches":1,"searches_with_match":1,"bytes_searched":21,"bytes_printed":0,"matched_lines":3,"matches":3}}}
{"type":"summary","data":{"elapsed_total":{"secs":0,"nanos":0,"human":"0s"},"stats":{"elapsed":{"secs":0,"nanos":0,"human":"0s"},"searches":1,"searches_with_match":1,"bytes_searched":21,"bytes_printed":0,"matched_lines":3,"matches":3}}}
"#;
        if got != expected { return Err("full stream"); }
        let miss = run(probe(b"none\n", &[], 0, false, &[])?, 0)?;
        if miss.lines().count() != 1 || !miss.starts_with(r#"{"type":"summary","#)
            || !miss.contains(r#""searches_with_match":0,"bytes_searched":5"#) { return Err("miss"); }
        let stats = run(probe(DATA, HITS, 3, true, &[])?, 0)?;
        if stats != "\n3 matches\n3 matched lines\n1 files contained matches\n1 files searched\n21 bytes searched\n" {
            return Err("stats");
        }
        Ok(())
    }

    #[test]
    fn unicode_binary_and_final_partial_line() -> Check {
        const INPUT: &[u8] = "é🎶\n\u{0}\t\"\\é🎶foo".as_bytes();
        let got = run(probe(INPUT, &[Span { start: 17, end: 20 }], 1, false, &[])?, 0)?;
        if !got.contains(r#""text":"\u0000\t\"\\é🎶foo\n"},"line_number":2,"absolute_offset":4,"submatches":[{"match":{"text":"foo"},"start":7,"end":10}"#) {
            return Err("offset or escape");
        }
        Ok(())
    }

    #[test]
    fn multiline_continuation_and_miss() -> Check {
        let mut f = probe(DATA, &[], 0, false, &[])?;
        if !matches!(f.run(100), Step::Done(_)) { return Err("setup"); }
        let ctx = &mut CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut p = Projection::default();
        use crate::regex::{CompiledRegex, RegexFlags, RegexMode};
        let b = ctx.live_budget();
        let find = |pat: &[u8]| -> Check<Option<Span>> {
            let flags = RegexFlags { multiline: true, ..RegexFlags::default() };
            let mut regex = CompiledRegex::compile(pat, RegexMode::Extended, flags, Default::default(), b)
                .map_err(|_| "compile")?;
            regex.find_at(DATA, 0, b, &mut |_| Ok(())).map_err(|_| "find")
        };
        if find(b"foo.*FOO")?.is_some() { return Err("dot crossed LF"); }
        let spans = &[find(b"nil\nfoo")?.ok_or("literal LF")?];
        for n in 1..=4 {
            let Next::Line(row) = p.poll(ctx, DATA, spans).map_err(|_| "projection")?
                else { return Err("missing line"); };
            if row.number != n || row.continued != (n == 4) || !row.local().is_empty()
                || row.spans.len() != usize::from(n == 3) { return Err("crossing span"); }
            if n == 3 && (row.base != 13 || row.text != b"nil") { return Err("first line"); }
        }
        if !matches!(p.poll(ctx, DATA, spans), Ok(Next::Done)) { return Err("extra line"); }
        Ok(())
    }

    #[test]
    fn caps_yield_and_cancel() -> Check {
        let size = run(probe(DATA, HITS, 3, false, &[])?, 0)?.len() as u64;
        run(probe(DATA, HITS, 3, false, &[("maxOutputSize", size), ("maxArrayElements", 4)])?, 0)?;
        for limit in [("maxOutputSize", size - 1), ("maxArrayElements", 3)] {
            run(probe(DATA, HITS, 3, false, &[limit])?, 126)?;
        }
        const LONG: &[u8] = &[b'a'; 8192];
        const FULL: &[Span] = &[Span { start: 0, end: LONG.len() }];
        let large = || probe(LONG, FULL, 1, false, &[]);
        let mut f = large()?;
        if !matches!(f.run(1), Step::OutOfFuel) || f.cancel(CancelReason::Aborted).status != Status::Aborted {
            return Err("cancel");
        }
        drop(f);
        if !run(large()?, 0)?.contains(r#""start":0,"end":8192"#) { return Err("resume"); }
        Ok(())
    }
}
