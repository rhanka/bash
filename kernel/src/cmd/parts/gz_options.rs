//! Argument and report policy shared by gzip, gunzip and zcat (L16a-1 S4).
use crate::cmd::{support, CmdCtx, CmdPoll};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{Budget, KBytes, KVec};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialect { Gzip = 1, Gunzip = 2, Zcat = 4 }

const G: u8 = Dialect::Gzip as u8;
const U: u8 = Dialect::Gunzip as u8;
const Z: u8 = Dialect::Zcat as u8;
const ALL: u8 = G | U | Z;

// Help order also determines the accepted spellings. Coverage flags belong to
// the command specs, which deliberately advertise a smaller set.
type Row = (u8, u8, &'static [u8], &'static [u8]);
const ROWS: &[Row] = &[
    (G | U, b'c', b"--stdout", b"write to standard output, keep original files"),
    (G, b'd', b"--decompress", b"decompress"),
    (G | U, b'f', b"--force", b"force overwrite of output file"),
    (Z, b'f', b"--force", b"force; read compressed data even from a terminal"),
    (G | U, b'k', b"--keep", b"keep (don't delete) input files"),
    (ALL, b'l', b"--list", b"list compressed file contents"),
    (G, b'n', b"--no-name", b"do not save or restore the original name and timestamp"),
    (U, b'n', b"--no-name", b"do not restore the original name and timestamp"),
    (G, b'N', b"--name", b"save or restore the original file name and timestamp"),
    (U, b'N', b"--name", b"restore the original file name and timestamp"),
    (ALL, b'q', b"--quiet", b"suppress all warnings"),
    (G | U, b'r', b"--recursive", b"operate recursively on directories"),
    (ALL, b'S', b"--suffix", b"use suffix SUF on compressed files (default: .gz)"),
    (ALL, b't', b"--test", b"test compressed file integrity"),
    (ALL, b'v', b"--verbose", b"verbose mode"),
    (G, b'1', b"--fast", b"compress faster"),
    (G, b'9', b"--best", b"compress better"),
];

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gzip => "gzip",
            Self::Gunzip => "gunzip",
            Self::Zcat => "zcat",
        }
    }

    fn rows(self) -> impl Iterator<Item = Row> {
        ROWS.iter().copied().filter(move |r| r.0 & self as u8 != 0)
    }

    // Only static rows enter help. Render once for the report's length check and cursor.
    fn help(self, budget: &Budget) -> Result<KBytes, Fail> {
        let mut text = KBytes::with_capacity_in(4 * BYTE_CHUNK, budget)?;
        let (title, description) = match self {
            Self::Gzip => ("compress or expand files", "Compress FILEs (by default, in-place)."),
            Self::Gunzip => ("decompress files", "Decompress FILEs (by default, in-place)."),
            Self::Zcat => ("decompress files to stdout", "Decompress FILEs to standard output."),
        };
        for part in [
            self.name(), " - ", title, "\n\nUsage: ", self.name(),
            " [OPTION]... [FILE]...\n\nDescription:\n  ", description,
            "\n\n  When no FILE is given, or when FILE is -, read from standard input.\n\n",
        ] {
            text.try_extend_from_slice(part.as_bytes())?;
        }
        if self == Self::Gzip {
            text.try_extend_from_slice(b"  With -d, decompress instead.\n\n")?;
        }
        text.try_extend_from_slice(b"Options:\n")?;
        for (_, short, long, description) in self.rows() {
            text.try_extend_from_slice(&[b' ', b' ', b'-', short, b',', b' '])?;
            text.try_extend_from_slice(long)?;
            if short == b'S' {
                text.try_extend_from_slice(b"=SUF  ")?;
            } else if let Some(pad) = b"              ".get(long.len()..) {
                text.try_extend_from_slice(pad)?;
            }
            text.try_extend_from_slice(description)?;
            text.try_push(b'\n')?;
        }
        text.try_extend_from_slice(b"      --help        display this help and exit\n")?;
        Ok(text)
    }
}

/// Keep one cursor per message and pass the same fields after a yield.
#[derive(Default)]
pub struct Report {
    part: usize,
    offset: usize,
}

impl Report {
    fn write(&mut self, ctx: &mut CmdCtx<'_>, stderr: bool, parts: &[&[u8]]) -> Result<bool, Fail> {
        if self.part == 0 && self.offset == 0 {
            let n = parts.iter().try_fold(0u64, |n, s| n.checked_add(s.len() as u64))
                .ok_or(Fail::Output)?;
            if !ctx.fiber.out_len_ok(n) { return Err(Fail::Output); }
        }
        while let Some(part) = parts.get(self.part) {
            let rest = part.get(self.offset..).ok_or(Fail::Output)?;
            if rest.is_empty() {
                self.part += 1;
                self.offset = 0;
                continue;
            }
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1)?;
            let chunk = rest.get(..BYTE_CHUNK).unwrap_or(rest);
            if stderr { ctx.stderr(chunk)?; } else { ctx.stdout(chunk)?; }
            self.offset += chunk.len();
        }
        Ok(true)
    }
}

pub struct Options {
    pub dialect: Dialect,
    pub decompress: bool,
    pub stdout: bool,
    pub force: bool,
    pub keep: bool,
    pub list: bool,
    pub test: bool,
    pub name: Option<bool>,
    pub quiet: bool,
    pub recursive: bool,
    pub verbose: bool,
    pub level: u8,
    /// Indices into the original argv (excluding the command word).
    pub operands: KVec<usize>,
    suffix: Option<(usize, usize)>,
    arg: usize,
    pos: usize,
    literal: bool,
    help: Option<KBytes>,
    message: Report,
}

impl Options {
    pub fn new(dialect: Dialect, budget: &Budget) -> Self {
        Self {
            dialect, decompress: dialect != Dialect::Gzip, stdout: dialect == Dialect::Zcat,
            force: false, keep: false, list: false, test: false, name: None,
            quiet: false, recursive: false, verbose: false, level: 6,
            operands: KVec::new_in(budget), suffix: None, arg: 0, pos: 0,
            literal: false, help: None, message: Report::default(),
        }
    }

    pub fn suffix<'a>(&self, args: &'a [KBytes]) -> &'a [u8] {
        if self.suffix.is_some() { support::slice_loc(args, self.suffix) } else { b".gz" }
    }

    /// Test and list decode without making a destination file or streaming data.
    pub fn writes_data(&self) -> bool {
        !self.test && !self.list
    }

    pub fn to_stdout(&self, stdin: bool) -> bool {
        self.writes_data() && (stdin || self.stdout)
    }

    /// A19 supplies the suffix match after checking that the file exists.
    pub fn rejects_suffix(&self, matches: bool) -> bool {
        self.decompress && self.writes_data() && !matches
    }

    fn set(&mut self, flag: u8) {
        match flag {
            b'c' => self.stdout = true,
            b'd' => self.decompress = true,
            b'f' => self.force = true,
            b'k' => self.keep = true,
            b'l' => self.list = true,
            b'n' | b'N' => self.name = Some(flag == b'N'),
            b'q' => self.quiet = true,
            b'r' => self.recursive = true,
            b't' => self.test = true,
            b'v' => self.verbose = true,
            b'1'..=b'9' => self.level = flag - b'0',
            _ => {}
        }
        self.decompress |= self.list || self.test;
    }
}

impl Options {
    /// None means parsing succeeded. Return any poll to the VM before opening input.
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, args: &[KBytes]) -> Result<Option<CmdPoll>, Fail> {
        // Position zero marks the first poll, before any short option bundle.
        if self.pos == 0 {
            self.pos = 1;
            if support::wants_help(args) {
                self.help = Some(self.dialect.help(ctx.live_budget())?);
            }
        }
        if let Some(text) = &self.help {
            let done = self.message.write(ctx, false, &[text])?;
            return Ok(Some(if done { CmdPoll::Done(0) } else { CmdPoll::Yield }));
        }
        let cmd = self.dialect.name();
        while let Some(word) = args.get(self.arg).map(KBytes::as_slice) {
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            if self.literal || word == b"-" || !word.starts_with(b"-") {
                self.operands.try_push(self.arg)?;
            } else if word == b"--" {
                self.literal = true;
            } else if word.starts_with(b"--suffix=") {
                self.suffix = Some((self.arg, b"--suffix=".len()));
            } else {
                let long = word.starts_with(b"--");
                let flag = if long {
                    let Some(row) = self.dialect.rows().find(|row| row.2 == word) else {
                        if word.len() <= BYTE_CHUNK {
                            return support::unknown_option(ctx, cmd, word).map(Some);
                        }
                        let parts = [cmd.as_bytes(), b": unrecognized option '", word, b"'\n"];
                        return Ok(Some(if self.message.write(ctx, true, &parts)? {
                            CmdPoll::Done(1)
                        } else {
                            CmdPoll::Yield
                        }));
                    };
                    row.1
                } else {
                    let rest = word.get(self.pos..).ok_or(Fail::Output)?;
                    let flag = *rest.first().ok_or(Fail::Output)?;
                    let level = self.dialect == Dialect::Gzip && matches!(flag, b'1'..=b'9');
                    if !level && !self.dialect.rows().any(|row| row.1 == flag) {
                        return support::invalid_bundle_opt(ctx, cmd, rest).map(Some);
                    }
                    self.pos += 1;
                    flag
                };
                if flag == b'S' {
                    if !long && self.pos < word.len() {
                        self.suffix = Some((self.arg, self.pos));
                    } else {
                        self.arg += 1;
                        if self.arg == args.len() {
                            let why: &[u8] = if long {
                                b"option '--suffix' requires an argument"
                            } else {
                                b"option requires an argument -- 'S'"
                            };
                            return support::usage_error(ctx, cmd, why, 1).map(Some);
                        }
                        self.suffix = Some((self.arg, 0));
                    }
                } else {
                    self.set(flag);
                    if !long && self.pos < word.len() { continue; }
                }
            }
            self.arg += 1;
            self.pos = 1;
        }
        if self.operands.is_empty() { self.stdout = true; }
        Ok(None)
    }
}

pub enum Problem {
    File(crate::fs::Code),
    Suffix,
    Format(&'static [u8]),
}

const HEADER: &[u8] = b"  compressed uncompressed  ratio uncompressed_name\n";

impl Report {
    /// The caller records status 1 even when quiet mode hides the diagnostic.
    pub fn failure(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, operand: &[u8], problem: Problem)
        -> Result<bool, Fail>
    {
        let reason = match problem {
            Problem::File(code) => support::fs_err::reason(code).as_bytes(),
            _ if opts.quiet => return Ok(true),
            Problem::Suffix => b"unknown suffix -- ignored",
            Problem::Format(message) => message,
        };
        self.write(ctx, true, &[
            opts.dialect.name().as_bytes(), b": ", operand, b": ", reason, b"\n",
        ])
    }

    /// Called after a successful integrity check. A stdout decode (including
    /// verbose zcat) leaves the byte stream and stderr alone.
    pub fn tested(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, operand: &[u8])
        -> Result<bool, Fail>
    {
        if !opts.test || !opts.verbose { return Ok(true); }
        self.write(ctx, true, &[operand, b":\tOK\n"])
    }

    /// Supply the complete gzip size, including envelope, and the output name
    /// derived by the file layer. Only the first listed operand needs a header.
    pub fn list(&mut self, ctx: &mut CmdCtx<'_>, first: bool, name: &[u8], compressed: u64, plain: u64)
        -> Result<bool, Fail>
    {
        let (mut a, mut b) = ([0; 20], [0; 20]);
        let savings = if plain == 0 { 0.0 } else {
            (1.0 - compressed as f64 / plain as f64) * 100.0
        };
        ctx.charge_work(1)?;
        let ratio = crate::num::fmt_f64_fixed(savings, 1, ctx.live_budget())
            .map_err(|e| e.into_mem_error())?;
        let left = support::fmt_u64(compressed, &mut a);
        let right = support::fmt_u64(plain, &mut b);
        let pad = |width: usize, len| b"          ".get(..width.saturating_sub(len)).unwrap_or(b"");
        self.write(ctx, false, &[
            if first { HEADER } else { b"" },
            pad(10, left.len()), left, b" ", pad(10, right.len()), right,
            b" ", pad(5, ratio.len()), ratio.as_bytes(), b"% ", name, b"\n",
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::diff::input::tests::{chk, fiber_with, run_frame, TRes};
    use crate::cmd::CmdFrame;
    use crate::fiber::{Fiber, Outcome, Status};
    use crate::util::bytes_in;

    // Exercise the A4 part of the recorded inputs before A5 supplies a codec
    // and VFS. The f.gz fixture has 23 bytes and an ISIZE of 3.
    struct Probe {
        opts: Options,
        args: KVec<KBytes>,
        report: Report,
        verify: Option<fn(&Options, &[KBytes]) -> bool>,
    }

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let o = &mut self.opts;
            if let Some(poll) = o.poll(ctx, &self.args)? { return Ok(poll); }
            if let Some(check) = self.verify {
                return Ok(CmdPoll::Done(i32::from(!check(o, &self.args))));
            }
            let file = o.operands.first().and_then(|&i| self.args.get(i)).ok_or(Fail::Output)?;
            let (status, done) = match file.as_slice() {
                b"f.gz" if o.list && o.decompress && !o.writes_data() => {
                    let name = file.strip_suffix(o.suffix(&self.args)).ok_or(Fail::Output)?;
                    (0, self.report.list(ctx, true, name, 23, 3)?)
                }
                b"f.gz" | b"-" if o.decompress && (o.test || o.to_stdout(false)) => {
                    (0, self.report.tested(ctx, o, file)?)
                }
                b"bad" if o.rejects_suffix(false) => {
                    (1, self.report.failure(ctx, o, file, Problem::Suffix)?)
                }
                b"bad" if o.test && !o.writes_data() => {
                    let problem = Problem::Format(b"not in gzip format");
                    (1, self.report.failure(ctx, o, file, problem)?)
                }
                _ => {
                    let problem = Problem::File(crate::fs::Code::NotFound);
                    (1, self.report.failure(ctx, o, file, problem)?)
                }
            };
            Ok(if done { CmdPoll::Done(status) } else { CmdPoll::Yield })
        }
    }

    fn probe(f: &Fiber, script: &str) -> Result<Probe, String> {
        let mut words = script.split_ascii_whitespace();
        let dialect = match words.next() {
            Some("gzip") => Dialect::Gzip,
            Some("gunzip") => Dialect::Gunzip,
            Some("zcat") => Dialect::Zcat,
            _ => return Err("command".into()),
        };
        let budget = f.live_budget();
        let mut args = KVec::new_in(budget);
        for word in words.take_while(|w| *w != "|") {
            let bytes = bytes_in(word.as_bytes(), budget).map_err(|_| "arg")?;
            args.try_push(bytes).map_err(|_| "argv")?;
        }
        Ok(Probe { opts: Options::new(dialect, budget), args, report: Report::default(), verify: None })
    }

    fn output(f: &mut Fiber, stderr: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        f.drain_output(stderr, 1 << 20, |chunk| bytes.extend_from_slice(chunk));
        bytes
    }

    // These fixtures contain only simple commands and LF/tab escapes.
    fn field<'a>(s: &'a str, key: &str) -> Result<&'a str, String> {
        s.split_once(key).and_then(|(_, v)| v.split_once('"')).map(|(v, _)| v)
            .ok_or_else(|| key.into())
    }

    fn compare(case: &str, snap: &str, count: usize) -> TRes {
        let scripts = case.split("\"script\":\"").skip(1);
        let steps = snap.split("\"exitCode\": ").skip(1);
        chk(scripts.clone().count() == count && steps.clone().count() == count, "steps")?;
        for (src, step) in scripts.zip(steps) {
            let script = src.split_once('"').ok_or("script")?.0;
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            let frame = probe(&f, script)?;
            let (exit, status, _, _) = run_frame(&mut f, frame, 1)?;
            chk(status == Status::Completed && step.split_once(',').and_then(|(s, _)| s.parse().ok()) == Some(exit), script)?;
            for (stderr, key) in [(true, "\"stderr\": \""), (false, "\"stdout\": \"")] {
                let expected = field(step, key)?.replace("\\n", "\n").replace("\\t", "\t");
                // The three decoded bytes come from A5. A4 emits no report here.
                let text = if !stderr && script == "zcat -v f.gz" { "" } else { &expected };
                chk(output(&mut f, stderr) == text.as_bytes(), script)?;
            }
        }
        Ok(())
    }

    macro_rules! fixture {
        ($name:literal) => {
            include_str!(concat!("../../../../test/cases/l16a1-s4/", $name))
        };
    }

    #[test]
    fn options_and_reports() -> TRes {
        compare(fixture!("15-options.case.json"), fixture!("15-options.snap.json"), 8)?;
        compare(fixture!("16-reports.case.json"), fixture!("16-reports.snap.json"), 8)
    }

    #[test]
    fn coverage_pipelines_produce_the_matching_help_before_head() -> TRes {
        let helps = fixture!("15-options.snap.json");
        for (case, step) in [
            (fixture!("90-gzip-flags.case.json"), 0),
            (fixture!("90-gunzip-flags.case.json"), 1),
            (fixture!("90-zcat-flags.case.json"), 2),
        ] {
            let script = field(case, "\"script\":\"")?;
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            let frame = probe(&f, script)?;
            let (exit, _, _, _) = run_frame(&mut f, frame, 1)?;
            let expected = helps.split("\"exitCode\": ").nth(step + 1).ok_or("step")?;
            let help = field(expected, "\"stdout\": \"")?.replace("\\n", "\n");
            chk(exit == 0 && output(&mut f, true).is_empty(), script)?;
            chk(output(&mut f, false) == help.as_bytes(), script)?;
        }
        Ok(())
    }

    #[test]
    fn policy_and_operand_order() -> TRes {
        type Check = fn(&Options, &[KBytes]) -> bool;
        for (script, verify) in [
            ("gzip", (|o: &Options, _: &[KBytes]| {
                o.to_stdout(true) && !o.decompress && o.level == 6
            }) as Check),
            ("gzip --fast -nc a - b", |o, _| {
                o.name == Some(false) && o.level == 1 && o.stdout && o.operands.as_slice() == [2, 3, 4]
            }),
            ("gzip --best --keep --suffix=.bin f", |o, args| {
                o.level == 9 && o.keep && o.suffix(args) == b".bin" && !o.to_stdout(false)
            }),
            ("gzip -6c -", |o, _| o.level == 6 && o.to_stdout(true)),
            ("gunzip -rfkN -S .Z a.Z", |o, args| {
                o.force && o.keep && o.recursive && o.decompress && o.name == Some(true)
                    && o.suffix(args) == b".Z" && o.operands.as_slice() == [3]
            }),
            ("zcat -fv a.gz", |o, _| {
                o.force && o.verbose && o.to_stdout(false) && o.rejects_suffix(false)
            }),
            ("gzip --test --quiet bad", |o, _| o.test && o.quiet && !o.to_stdout(false)),
        ] {
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            let mut frame = probe(&f, script)?;
            frame.verify = Some(verify);
            chk(run_frame(&mut f, frame, 1)?.0 == 0, script)?;
        }
        Ok(())
    }

    #[test]
    fn bounded_bundles_diagnostics_and_cancellation() -> TRes {
        use crate::fiber::{CancelReason, Step};
        use crate::mem::KBox;
        let bundle = ["gzip -", &"f".repeat(1024), "S .Z x"].concat();
        for cancel in [false, true] {
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            let mut frame = probe(&f, &bundle)?;
            frame.verify = Some(|o, a| o.force && o.suffix(a) == b".Z" && o.operands.len() == 1);
            if cancel {
                let boxed = KBox::try_new_in(frame, f.live_budget()).map_err(|_| "box")?;
                f.active = Some(crate::cmd::dyn_frame(boxed));
                chk(matches!(f.run(1), Step::OutOfFuel), "bundle never yielded")?;
                chk(f.cancel(CancelReason::Aborted).status == Status::Aborted, "abort")?;
            } else {
                let (exit, _, _, yields) = run_frame(&mut f, frame, 1)?;
                chk(exit == 0 && yields > 20, "bundle cursor")?;
            }
        }
        let long = ["--", &"x".repeat(10000)].concat();
        let mut f = fiber_with(0, &[], |_| Ok(()))?;
        let frame = probe(&f, &["gzip ", &long].concat())?;
        let (exit, _, _, yields) = run_frame(&mut f, frame, 1)?;
        chk(exit == 1 && yields > 1, "long option")?;
        let err = ["gzip: unrecognized option '", &long, "'\n"].concat();
        chk(output(&mut f, true) == err.as_bytes(), "resumed diagnostic")
    }

    #[test]
    fn quiet_verbose_integrity() -> TRes {
        compare(fixture!("91-quiet-test.case.json"), fixture!("91-quiet-test.snap.json"), 7)
    }

    #[test]
    fn exact_help_precedes_parsing() -> TRes {
        compare(fixture!("92-help-check.case.json"), fixture!("92-help-check.snap.json"), 6)
    }

    #[test]
    fn help_output_limit() -> TRes {
        // Leave one tick of each fuel unit so even the shortest help must resume.
        struct SlowHelp(Probe);
        impl CmdFrame for SlowHelp {
            fn resume(&mut self, ctx: &mut CmdCtx<'_>, out: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
                ctx.fiber.burn_ticks(15);
                self.0.resume(ctx, out)
            }
        }
        let steps = fixture!("15-options.snap.json").split("\"exitCode\": ").skip(1);
        for (script, step) in ["gzip --help", "gunzip --help", "zcat --help"].into_iter().zip(steps) {
            let help = field(step, "\"stdout\": \"")?.replace("\\n", "\n");
            let len = help.len() as u64;
            for cap in [10, len - 1, len] {
                let mut f = fiber_with(0, &[("maxOutputSize", cap)], |_| Ok(()))?;
                let frame = probe(&f, script)?;
                let (exit, status, limit, yields) = run_frame(&mut f, SlowHelp(frame), 1)?;
                if cap < len {
                    chk(exit == 126 && status == Status::LimitExceeded, script)?;
                    chk(limit.as_deref() == Some("maxOutputSize"), script)?;
                    chk(output(&mut f, false).is_empty(), "partial help")?;
                } else {
                    chk(exit == 0 && yields > 1, script)?;
                    chk(output(&mut f, false) == help.as_bytes(), script)?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn output_limit() -> TRes {
        for (cap, want) in [(9, 0), (8, 126)] {
            let mut f = fiber_with(0, &[("maxOutputSize", cap)], |_| Ok(()))?;
            let frame = probe(&f, "gzip -tv f.gz")?;
            chk(run_frame(&mut f, frame, 1)?.0 == want, "verbose output cap")?;
        }
        Ok(())
    }
}
