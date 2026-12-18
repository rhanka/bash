//! Text sink for rg. R5 owns the input, match counters and output across polls.
use super::rg_args::Options;
use crate::cmd::{support, CmdCtx, CmdPoll};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::KChunks;

/// Set names and numbers for multiple files or directory searches, numbers alone for stdin.
pub struct File<'a> {
    pub opts: &'a Options,
    pub path: &'a [u8],
    pub input: &'a [u8],
    pub names: bool,
    pub numbers: bool,
}

impl File<'_> {
    fn prefix(&self) -> &[u8] {
        let f = &self.opts.flags;
        if (self.names || f.with_filename) && !f.no_filename && !f.heading { self.path } else { b"" }
    }

    fn heading(&self, first: bool) -> &[u8] {
        let f = &self.opts.flags;
        if first && f.heading && !f.no_filename { self.path } else { b"" }
    }
}

/// Retain only offsets. Even a long path, separator or body can span fuel slices.
#[derive(Default)]
struct Row {
    part: usize,
    offset: usize,
}

impl Row {
    fn write(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, parts: &[&[u8]]) -> Result<bool, Fail> {
        while let Some(part) = parts.get(self.part) {
            if self.offset == part.len() {
                self.part += 1;
                self.offset = 0;
                continue;
            }
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let end = self.offset.saturating_add(BYTE_CHUNK).min(part.len());
            let bytes = part.get(self.offset..end).ok_or(Fail::Output)?;
            support::check_out_len(ctx, "rg", out.len().saturating_add(bytes.len() as u64))?;
            out.try_append(bytes)?;
            self.offset = end;
        }
        self.part = 0;
        Ok(true)
    }
}

fn suffix<'a>(part: &[u8], sep: &'a [u8]) -> &'a [u8] {
    if part.is_empty() { b"" } else { sep }
}

/// One instance per input. Retry a yielding operation with identical arguments.
#[derive(Default)]
pub struct Lines {
    row: Row,
    last: u64,
    through: u64,
    covered: usize,
    context: Option<Context>,
    occurrence: usize,
    base: Position,
    column: Position,
}

impl Lines {
    /// Finish with the totals before -m truncation. Done(0) contributes a hit to R5.
    /// For --files call this directly for each candidate, without opening it.
    #[inline(never)]
    pub fn finish(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        lines: u64, matches: u64) -> Result<CmdPoll, Fail> {
        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
        ctx.charge_work(1)?;
        let f = &file.opts.flags;
        let names = f.files || f.files_with_matches || f.files_without_match;
        let hit = if names {
            f.files || (f.files_with_matches && lines != 0) || (f.files_without_match && lines == 0)
        } else { lines != 0 };
        let done = CmdPoll::Done(i32::from(!hit));
        if f.quiet { return Ok(done); }
        let written = if names && hit {
            self.row.write(ctx, out, &[file.path, if f.null { b"\0" } else { b"\n" }])?
        } else if !names && (f.count || f.count_matches) && (hit || f.include_zero) {
            let count = if (f.count_matches || f.only_matching) && !f.invert { matches } else { lines };
            let mut buf = [0; 20];
            let heading = file.heading(hit);
            let path = file.prefix();
            self.row.write(ctx, out, &[heading, suffix(heading, b"\n"), path, suffix(path, b":"),
                support::fmt_u64(count, &mut buf), b"\n"])?
        } else { true };
        Ok(if written { done } else { CmdPoll::Yield })
    }
}

/// Supply each line without LF. Spans are relative to text. A selected line carries
/// its one-based hit ordinal (including inverted selections), a miss carries None.
pub struct Line<'a> {
    pub number: u64,
    pub base: usize,
    pub text: &'a [u8],
    pub hit: Option<u64>,
    pub spans: &'a [crate::regex::Span],
    /// R2 expansion, one whole line or one element per occurrence with -o.
    pub rendered: &'a [crate::mem::KBytes],
}

/// The oracle displays both -b and --column in UTF-16 units even for non-ASCII input.
/// Walk forward once per cursor, keeping complete scalars together at fuel boundaries.
#[derive(Default)]
struct Position {
    byte: usize,
    units: u64,
}

impl Position {
    fn advance(&mut self, ctx: &mut CmdCtx<'_>, data: &[u8], target: usize) -> Result<bool, Fail> {
        while self.byte < target {
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let rest = data.get(self.byte..target).ok_or(Fail::Input)?;
            let mut n = rest.len().min(BYTE_CHUNK);
            for _ in 0..3 {
                if !matches!(rest.get(n), Some(0x80..=0xbf)) { break; }
                n = n.saturating_sub(1);
            }
            self.units += support::utf8::utf16_len(rest.get(..n).ok_or(Fail::Input)?);
            self.byte += n;
        }
        Ok(true)
    }
}

impl Lines {
    fn emit(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        number: u64, body: &[u8], matched: bool, positioned: bool) -> Result<bool, Fail> {
        let f = &file.opts.flags;
        let columns = f.column || f.vimgrep;
        let sep = if matched { b":" } else { b"-" };
        let heading = file.heading(self.last == 0);
        let groups = f.before != 0 || f.after != 0 || (f.multiline && !f.invert);
        let gap = groups && self.last != 0 && number > self.last.saturating_add(1);
        let path = file.prefix();
        let (mut a, mut b, mut c) = ([0; 20], [0; 20], [0; 20]);
        let offset: &[u8] = if f.byte_offset && positioned {
            support::fmt_u64(self.base.units.saturating_add(self.column.units), &mut a)
        } else { b"" };
        let num: &[u8] = if f.line_number.unwrap_or(file.numbers || columns) {
            support::fmt_u64(number, &mut b)
        } else { b"" };
        let col: &[u8] = if columns && (positioned || (matched && f.only_matching && !f.passthru)) {
            support::fmt_u64(self.column.units.saturating_add(1), &mut c)
        } else { b"" };
        if !self.row.write(ctx, out, &[
            heading, suffix(heading, b"\n"),
            if gap { file.opts.separator() } else { b"" }, if gap { b"\n" } else { b"" },
            path, suffix(path, sep), offset, suffix(offset, sep), num, suffix(num, sep),
            col, suffix(col, sep), body, b"\n",
        ])? { return Ok(false); }
        self.last = self.last.max(number);
        Ok(true)
    }

    fn occurrences(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        line: &Line<'_>, context: bool) -> Result<bool, Fail> {
        let f = &file.opts.flags;
        let only = f.only_matching && !f.passthru;
        let repeated = only || (f.vimgrep && !context);
        // Multiline positions belong to the first span covering a row. With -o
        // each occurrence has its own position, even on a continuation row.
        let positioned = if f.multiline { !f.invert && (only || line.base >= self.covered) }
            else { !context };
        if f.byte_offset && positioned && !self.base.advance(ctx, file.input, line.base)? {
            return Ok(false);
        }
        loop {
            let span = line.spans.get(self.occurrence).filter(|_| !f.invert);
            if repeated && span.is_none() { break; }
            let at = span.map_or(0, |s| s.start);
            if (f.byte_offset || f.column || f.vimgrep) && (positioned || only)
                && !self.column.advance(ctx, line.text, at)? { return Ok(false); }
            let mut body = line.text;
            if only {
                let s = span.ok_or(Fail::Input)?;
                body = file.input.get(line.base..).and_then(|row| row.get(s.start..s.end)).ok_or(Fail::Input)?;
            }
            if only || f.multiline || (!context && !f.vimgrep) {
                if let Some(rendered) = line.rendered.get(self.occurrence) { body = rendered; }
            }
            // -U -o prints the trailing window before the next occurrence, even
            // when that occurrence starts on a row just printed as context.
            if self.context.is_none()
                && !self.emit(ctx, out, file, line.number, body, true, positioned)? { return Ok(false); }
            if only && f.multiline && f.after > 0 {
                let end = line.base + span.ok_or(Fail::Input)?.end;
                let start = line.base + line.text.len() + 1;
                let number = line.number + 1;
                let stop = number.saturating_add(f.after);
                if start < end || stop > self.last + 1 {
                    let cursor = self.context.take().unwrap_or(Context {
                        number, target: stop, start, end: start, seeking: false,
                    });
                    if !self.window(ctx, out, file, cursor, end)? { return Ok(false); }
                }
            }
            if !repeated { break; }
            self.occurrence += 1;
        }
        self.occurrence = 0;
        self.column = Position::default();
        Ok(true)
    }
}

/// Locate leading context in the retained input instead of staging a ring of lines.
/// Stop at the last emitted row even when -B exceeds the entire input.
struct Context {
    number: u64,
    target: u64,
    start: usize,
    end: usize,
    seeking: bool,
}

impl Context {
    fn locate(&mut self, ctx: &mut CmdCtx<'_>, input: &[u8]) -> Result<bool, Fail> {
        while self.seeking {
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let low = self.start.saturating_sub(BYTE_CHUNK);
            let bytes = input.get(low..self.start).ok_or(Fail::Input)?;
            for &b in bytes.iter().rev() {
                if b == b'\n' {
                    if self.number == self.target {
                        self.seeking = false;
                        break;
                    }
                    self.number = self.number.saturating_sub(1);
                }
                self.start -= 1;
            }
            if self.start == 0 { self.seeking = false; }
            self.end = self.start;
        }
        Ok(true)
    }
}

impl Lines {
    fn leading(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        line: &Line<'_>, count: u64) -> Result<bool, Fail> {
        let target = line.number.saturating_sub(count).max(self.last.saturating_add(1));
        if target >= line.number { return Ok(true); }
        let mut cursor = self.context.take().unwrap_or(Context {
            number: line.number, target, start: line.base, end: line.base, seeking: true,
        });
        if !cursor.locate(ctx, file.input)? {
            self.context = Some(cursor);
            return Ok(false);
        }
        cursor.target = line.number;
        self.window(ctx, out, file, cursor, 0)
    }

    fn window(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks, file: &File<'_>,
        mut cursor: Context, match_end: usize) -> Result<bool, Fail> {
        while cursor.number < cursor.target && cursor.start < file.input.len() {
            if ctx.should_yield() {
                self.context = Some(cursor);
                return Ok(false);
            }
            ctx.charge_work(1)?;
            let stop = cursor.end.saturating_add(BYTE_CHUNK).min(file.input.len());
            let bytes = file.input.get(cursor.end..stop).ok_or(Fail::Input)?;
            if let Some(n) = bytes.iter().position(|&b| b == b'\n') {
                cursor.end += n;
            } else {
                cursor.end = stop;
                if stop < file.input.len() { continue; }
            }
            if cursor.start < match_end {
                self.last = self.last.max(cursor.number);
                cursor.target = cursor.target.saturating_add(1);
            } else if cursor.number > self.last {
                let text = file.input.get(cursor.start..cursor.end).ok_or(Fail::Input)?;
                if !self.emit(ctx, out, file, cursor.number, text, false, false)? {
                    self.context = Some(cursor);
                    return Ok(false);
                }
            }
            cursor.number += 1;
            cursor.start = cursor.end + 1;
            cursor.end = cursor.start;
        }
        Ok(true)
    }

    /// Feed lines in order including misses. Done means the caller can advance.
    /// Count and file modes only need finish. The first hit unlocks --passthru.
    #[inline(never)]
    pub fn poll_line(&mut self, ctx: &mut CmdCtx<'_>, out: &mut KChunks,
        file: &File<'_>, line: &Line<'_>) -> Result<CmdPoll, Fail> {
        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
        ctx.charge_work(1)?;
        let f = &file.opts.flags;
        if f.quiet || f.files || f.files_with_matches || f.files_without_match || f.count || f.count_matches {
            return Ok(CmdPoll::Done(0));
        }
        if line.spans.len() as u64 > ctx.limits().vals[crate::limits::I_ARRAY_ELEMENTS] {
            return Err(Fail::Elements);
        }
        let hit = line.hit.is_some_and(|n| f.passthru || !matches!(f.max_count, Some(m) if m > 0 && n > m));
        let context = f.passthru || f.before != 0 || f.after != 0;
        // A later hit inside -A keeps the context dash but extends the window.
        let trailing = if f.passthru { !hit && self.last != 0 } else { line.number <= self.through };
        if trailing {
            if !self.emit(ctx, out, file, line.number, line.text, false, false)? {
                return Ok(CmdPoll::Yield);
            }
        } else if hit {
            let before = if f.passthru { u64::MAX } else { f.before };
            if !self.leading(ctx, out, file, line, before)?
                || !self.occurrences(ctx, out, file, line, context)? {
                return Ok(CmdPoll::Yield);
            }
        }
        if hit && f.multiline && f.only_matching {
            self.last = self.last.max(line.number);
        } else if hit {
            // Start -A at the end of each span, including one that ends on
            // the opening row of another span. A final LF belongs to this row.
            let next = line.base + line.text.len() + 1;
            let ends = (self.covered > line.base && self.covered <= next)
                || line.spans.first().is_some_and(|s| s.end <= line.text.len() + 1);
            if !f.multiline || ends { self.through = line.number.saturating_add(f.after); }
            if f.multiline {
                if let Some(s) = line.spans.last() { self.covered = line.base + s.end; }
            }
        }
        Ok(CmdPoll::Done(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::rg_args::{Pattern, Scan, Scanner};
    use crate::cmd::{dyn_frame, CmdFrame};
    use crate::fiber::{Fiber, Opts, Outcome, Step};
    use crate::fs::Vfs;
    use crate::mem::{Budget, KBox, KRc, KVec, LimitId};
    use crate::regex::Span;
    use crate::shell::{Config, Shell};
    use crate::util::bytes_in;

    type Check = Result<(), &'static str>;
    type Input<'a> = (&'a str, &'a [u8]);
    const A: Input = ("a.js", b"foo food\nFOO\nnil\nfoo\n");
    const Z: Input = ("z.ts", b"none\n");
    const SUB: Input = ("sub/t.js", b"Foo\nfoo\n");

    struct Probe {
        opts: Options,
        scanner: Option<Scanner>,
        inputs: Vec<(Vec<u8>, Vec<u8>)>,
        index: usize,
        base: usize,
        number: u64,
        hits: u64,
        matches: u64,
        sink: Lines,
        out: KChunks,
        written: u64,
        any: bool,
    }

    // Stand in for R5 with the literal, case-insensitive patterns in 07 and 08.
    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            if let Some(scanner) = &mut self.scanner {
                match scanner.poll(ctx, &mut self.opts)? {
                    Scan::Yield => return Ok(CmdPoll::Yield),
                    Scan::Ready => self.scanner = None,
                    _ => return Err(Fail::Arguments),
                }
            }
            let pattern = match self.opts.patterns.first() {
                Some(Pattern::Text(value)) => self.opts.value(*value),
                _ => b"foo",
            };
            while let Some((path, input)) = self.inputs.get(self.index) {
                let names = self.inputs.len() > 1;
                let file = File { opts: &self.opts, path, input, names, numbers: names };
                while self.base < input.len() && !self.opts.flags.files {
                    let tail = input.get(self.base..).ok_or(Fail::Input)?;
                    let text = tail.split(|&b| b == b'\n').next().ok_or(Fail::Input)?;
                    let spans: Vec<_> = text.windows(pattern.len().max(1)).enumerate()
                        .filter(|(_, s)| s.eq_ignore_ascii_case(pattern))
                        .map(|(start, s)| Span { start, end: start + s.len() }).collect();
                    let selected = spans.is_empty() == self.opts.flags.invert;
                    let line = Line { number: self.number, base: self.base, text,
                        hit: selected.then_some(self.hits + 1), spans: &spans, rendered: &[] };
                    if matches!(self.sink.poll_line(ctx, &mut self.out, &file, &line)?, CmdPoll::Yield) {
                        return Ok(CmdPoll::Yield);
                    }
                    self.hits += u64::from(selected);
                    self.matches += spans.len() as u64;
                    self.number += 1;
                    self.base += text.len() + 1;
                }
                let poll = self.sink.finish(ctx, &mut self.out, &file, self.hits, self.matches)?;
                let CmdPoll::Done(code) = poll else { return Ok(poll) };
                self.any |= code == 0;
                self.index += 1;
                self.base = 0;
                self.number = 1;
                self.hits = 0;
                self.matches = 0;
                self.sink = Lines::default();
            }
            match support::flush_chunks(ctx, &self.out, &mut self.written)? {
                CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(!self.any))),
                poll => Ok(poll),
            }
        }
    }

    fn probe(args: &str, inputs: &[Input<'_>], overrides: &[(&str, u64)]) -> Result<Fiber, &'static str> {
        let ceiling = 1 << 30;
        crate::mem::testing::reset(ceiling);
        let b = Budget::root(LimitId::HEADROOM, ceiling).map_err(|_| "budget")?;
        let root = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "fs")?;
        let cfg = Config { profile: 1, overrides, ..Config::default() };
        let sh = Shell::create(KRc::try_new_in(root, &b).map_err(|_| "vfs")?, &cfg, ceiling)
            .map_err(|_| "shell")?;
        let mut f = Fiber::spawn(KRc::try_new_in(sh, &b).map_err(|_| "rc")?, None,
            &Opts { script: b"exit $?", ..Opts::default() }).map_err(|_| "spawn")?;
        let mut argv = KVec::new_in(f.live_budget());
        for word in args.split_ascii_whitespace() {
            let arg = bytes_in(word.as_bytes(), f.live_budget()).map_err(|_| "arg")?;
            argv.try_push(arg).map_err(|_| "argv")?;
        }
        let frame = Probe {
            opts: Options::new(argv), scanner: Some(Scanner::default()),
            inputs: inputs.iter().map(|(name, data)| (name.as_bytes().to_vec(), data.to_vec())).collect(),
            index: 0, base: 0, number: 1, hits: 0, matches: 0, sink: Lines::default(),
            out: KChunks::new_in(f.live_budget()), written: 0, any: false,
        };
        f.active = Some(dyn_frame(KBox::try_new_in(frame, f.live_budget()).map_err(|_| "box")?));
        Ok(f)
    }

    fn verify(mut f: Fiber, code: i32, expected: &[u8]) -> Check {
        for _ in 0..10000 {
            match f.run(1) {
                Step::OutOfFuel => continue,
                Step::Host { .. } => return Err("unexpected host"),
                Step::Done(r) => {
                    let mut buf = Vec::new();
                    f.drain_output(false, 1 << 20, |chunk| buf.extend_from_slice(chunk));
                    if r.exit != code { return Err("status"); }
                    if buf != expected { return Err("stdout"); }
                    f.drain_output(true, 1 << 20, |chunk| buf.extend_from_slice(chunk));
                    return (buf == expected).then_some(()).ok_or("stderr");
                }
            }
        }
        Err("stalled")
    }

    #[test]
    fn heading_across_files() -> Check {
        verify(probe("--heading foo a.js sub", &[A, SUB], &[])?, 0,
            b"a.js\n1:foo food\n2:FOO\n4:foo\nsub/t.js\n1:Foo\n2:foo\n")
    }

    #[test]
    fn zero_count_keeps_miss_status() -> Check {
        verify(probe("-c --include-zero foo z.ts", &[Z], &[])?, 1, b"0\n")
    }

    fn check(args: &'static str, inputs: &[Input<'_>], code: i32, expected: &[u8]) -> Check {
        verify(probe(args, inputs, &[])?, code, expected).map_err(|_| args)
    }

    #[test]
    fn recorded_output() -> Check {
        check("-n foo a.js", &[A], 0, b"1:foo food\n2:FOO\n4:foo\n")?;
        check("-NI foo a.js z.ts", &[A, Z], 0, b"foo food\nFOO\nfoo\n")?;
        check("-b --column foo a.js", &[A], 0, b"0:1:1:foo food\n9:2:1:FOO\n17:4:1:foo\n")?;
        check("--vimgrep foo a.js", &[A], 0,
            b"1:1:foo food\n1:5:foo food\n2:1:FOO\n4:1:foo\n")?;
        for args in ["--passthru foo a.js", "-C 1 foo a.js", "-B1 -A1 --context-separator SEP foo a.js"] {
            check(args, &[A], 0, A.1)?;
        }
        check("-0 -l foo a.js", &[A], 0, b"a.js\0")
    }

    #[test]
    fn recorded_counts() -> Check {
        check("-c foo a.js z.ts", &[A, Z], 0, b"a.js:3\n")?;
        check("-c --include-zero foo a.js z.ts", &[A, Z], 0, b"a.js:3\nz.ts:0\n")?;
        check("--count-matches foo a.js", &[A], 0, b"4\n")?;
        check("-l foo a.js z.ts", &[A, Z], 0, b"a.js\n")?;
        check("--files-without-match foo a.js z.ts", &[A, Z], 0, b"z.ts\n")?;
        check("-q foo a.js", &[A], 0, b"")?;
        check("-q nomatch a.js", &[A], 1, b"")?;
        check("-m 1 foo a.js", &[A], 0, b"foo food\n")?;
        // R6 supplies the JSON stream and statistics following these text rows.
        check("--stats foo a.js", &[A], 0, b"foo food\nFOO\nfoo\n")
    }

    #[test]
    fn count_only_matching_uses_spans_unless_inverted() -> Check {
        check("-c -o foo a.js", &[A], 0, b"4\n")?;
        check("-c -o -m1 foo a.js", &[A], 0, b"4\n")?;
        check("-c -o -v foo a.js", &[A], 0, b"1\n")
    }

    #[test]
    fn disjoint_adjacent_and_overlapping_context() -> Check {
        let files: &[Input] = &[("f", b"a\nfoo\nb\nc\nd\ne\nfoo\nf"), ("g", b"a\nb\nfoo\nc\nd\nfoo\ne\n")];
        check("-C1 --context-separator SEP foo f g", files, 0,
            b"f-1-a\nf:2:foo\nf-3-b\nSEP\nf-6-e\nf:7:foo\nf-8-f\ng-2-b\ng:3:foo\ng-4-c\ng-5-d\ng:6:foo\ng-7-e\n")?;
        check("-C1 -n foo a.js", &[A], 0, b"1:foo food\n2-FOO\n3-nil\n4:foo\n")?;
        check("-C2 -n foo a.js", &[A], 0, b"1:foo food\n2-FOO\n3-nil\n4-foo\n")?;
        check("-C1 -n -o foo a.js", &[A], 0, b"1:foo\n1:foo\n2-FOO\n3-nil\n4:foo\n")?;
        check("-n --passthru foo z.ts", &[Z], 1, b"")?;
        check("-n --passthru foo f", &[("f", b"a\nfoo\nb")], 0, b"1-a\n2:foo\n3-b\n")
    }

    #[test]
    fn per_file_limits_and_suppression() -> Check {
        check("-m1 -n -C1 foo a.js", &[A], 0, b"1:foo food\n2-FOO\n")?;
        check("-m1 -o foo a.js sub", &[A, SUB], 0, b"a.js:1:foo\na.js:1:foo\nsub/t.js:1:Foo\n")?;
        check("-m 1 --count-matches foo a.js", &[A], 0, b"4\n")?;
        check("--files-without-match foo a.js", &[A], 1, b"")?;
        check("--files -0", &[A, Z], 0, b"a.js\0z.ts\0")?;
        check("-I foo a.js z.ts", &[A, Z], 0, b"1:foo food\n2:FOO\n4:foo\n")?;
        check("-N foo a.js z.ts", &[A, Z], 0, b"a.js:foo food\na.js:FOO\na.js:foo\n")?;
        check("-v --count-matches foo a.js", &[A], 0, b"1\n")?;
        check("-v -o foo a.js", &[A], 0, b"")
    }

    #[test]
    fn binary_and_unicode_positions() -> Check {
        check("-a -b --column foo nul", &[("nul", b"a\0foo\n")], 0, b"2:1:3:a\0foo\n")?;
        let file = ("f", "a\n💥é Foo Foo\nb\nc\nd\ne\nfoo\nf".as_bytes());
        check("-b --column -o foo f", &[file], 0, b"6:2:5:Foo\n10:2:9:Foo\n22:7:1:foo\n")?;
        let data = "a".repeat(BYTE_CHUNK - 1) + "💥foo";
        check("-b -o --column foo f", &[("f", data.as_bytes())], 0, b"257:1:258:foo\n")
    }

    #[test]
    fn caps_are_inclusive_and_typed() -> Check {
        use crate::fiber::Status;
        for (key, cap) in [("maxOutputSize", 17), ("maxStringLength", 17), ("maxArrayElements", 2)] {
            verify(probe("foo", &[A], &[(key, cap)])?, 0, b"foo food\nFOO\nfoo\n")?;
            let mut f = probe("foo", &[A], &[(key, cap - 1)])?;
            if !matches!(f.run(1000), Step::Done(r) if r.exit == 126 && r.status == Status::LimitExceeded) {
                return Err(key);
            }
        }
        Ok(())
    }

    #[test]
    fn long_rows_context_and_cancellation() -> Check {
        use crate::fiber::{CancelReason, Status};
        let path = "p".repeat(5000);
        let sep = "s".repeat(5000);
        let body = "x".repeat(9000);
        let data = body.clone() + "\nfoo\nx\ny\n" + &body + "\nfoo";
        let args = String::from("--heading -B1 --context-separator ") + &sep + " foo";
        let files = &[(path.as_str(), data.as_bytes())];
        let expected = path.clone() + "\n" + &body + "\nfoo\n" + &sep + "\n" + &body + "\nfoo\n";
        verify(probe(&args, files, &[])?, 0, expected.as_bytes())?;
        let mut f = probe(&args, files, &[])?;
        if !matches!(f.run(3), Step::OutOfFuel) || f.cancel(CancelReason::Aborted).status != Status::Aborted {
            return Err("cancel");
        }
        Ok(())
    }

    #[test]
    fn dense_spans_resume_without_repeating_prefixes() -> Check {
        let data = "foo".repeat(256);
        check("-no foo", &[("f", data.as_bytes())], 0, &b"1:foo\n".repeat(256))
    }
}
