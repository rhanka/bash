//! The `grep` command line, read the way the kernel reads it.
//!
//! The kernel parses a command line through `getopt` over `argv`, so the family takes the same arguments
//! here and answers them with the same meaning: clusters (`-ivc`), arguments glued or separate
//! (`-m2`, `-m 2`), `--name=value`, `--` to end the options, and `-e`/`-f` inside a cluster. Only the
//! options the family serves are read; every other option is refused with `E_USAGE`, which is what makes
//! the host keep such a command on the monolith implementation.

use crate::mem::{Budget, KBytes, KVec};

/// Exit status of a use or a matching error, as `grep` reports it.
pub const E_USAGE: i32 = 2;

/// A pattern selection mode, as `grep -G`, `-E`, `-F` and `-P` name it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Basic,
    Extended,
    Fixed,
    Perl,
}

/// What `grep` prints: the matching lines, a count, or only the names of the files with and without a
/// match. `-q` prints nothing, so it names no output of its own: the quiet flag travels beside this.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Output {
    Lines,
    Count,
    FilesMatch,
    FilesNoMatch,
}

/// The options the family serves.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub mode: Mode,
    pub ignore_case: bool,
    pub invert_match: bool,
    pub whole_word: bool,
    pub line_regexp: bool,
    pub line_number: bool,
    pub no_filename: bool,
    pub quiet: bool,
    pub output: Output,
    pub max_count: Option<u64>,
}

impl Options {
    const DEFAULT: Self = Self {
        mode: Mode::Basic,
        ignore_case: false,
        invert_match: false,
        whole_word: false,
        line_regexp: false,
        line_number: false,
        no_filename: false,
        quiet: false,
        output: Output::Lines,
        max_count: None,
    };
}

/// The positional operands: the first is the pattern unless `-e` or `-f` named one, the rest are the
/// files to read (`-` is the standard input).
pub struct Args {
    pub opts: Options,
    pub patterns: KVec<KBytes>,
    pub pattern_files: KVec<KBytes>,
    pub operands: KVec<KBytes>,
}

impl Args {
    /// True once `-e` or `-f` named a pattern: the first operand is then a file, not the pattern.
    fn has_pattern_source(&self) -> bool {
        !self.patterns.is_empty() || !self.pattern_files.is_empty()
    }
}

fn invalid() -> i32 {
    E_USAGE
}

/// Appends a copy of `src` to `out` in the budget it was created with.
fn push_copy(out: &mut KVec<KBytes>, src: &[u8]) -> Result<(), i32> {
    let b = out.budget().clone();
    let mut v = KBytes::with_capacity_in(src.len(), &b).map_err(|_| E_USAGE)?;
    v.try_extend_from_slice(src).map_err(|_| E_USAGE)?;
    out.try_push(v).map_err(|_| E_USAGE)
}

/// Appends one argument's bytes to `out`, in the budget `out` carries.
fn push_operand(out: &mut KVec<KBytes>, src: &[u8]) -> Result<(), i32> {
    push_copy(out, src)
}

/// Parses an unsigned decimal in `[1, u64::MAX]`; `None` when empty, not digits, or zero.
fn parse_max_count(s: &[u8]) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let mut n: u64 = 0;
    for &c in s {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n.checked_mul(10)?.checked_add(u64::from(c - b'0'))?;
    }
    (n != 0).then_some(n)
}

/// Reads the arguments of `grep`, `egrep` or `fgrep`. `Err(E_USAGE)` names a command line the family does
/// not serve; the caller then reports it the way `grep` reports a usage error.
pub fn parse(argv: &[KBytes], forced: Mode, b: &Budget) -> Result<Args, i32> {
    let mut args = Args {
        opts: Options { mode: forced, ..Options::DEFAULT },
        patterns: KVec::new_in(b),
        pattern_files: KVec::new_in(b),
        operands: KVec::new_in(b),
    };    let mut i = 0;
    let mut only_operands = false;
    while let Some(arg) = argv.get(i) {
        i += 1;
        let bytes = arg.as_slice();
        if only_operands || bytes.len() < 2 || bytes.first() != Some(&b'-') {
            push_operand(&mut args.operands, bytes)?;
            continue;
        }
        if bytes == b"--" {
            only_operands = true;
            continue;
        }
        if bytes.starts_with(b"--") {
            let (name, value) = match bytes.iter().position(|&c| c == b'=') {
                Some(at) => (&bytes[2..at], Some(&bytes[at + 1..])),
                None => (&bytes[2..], None),
            };
            match (name, value) {
                (b"extended-regexp", None) => args.opts.mode = Mode::Extended,
                (b"fixed-strings", None) => args.opts.mode = Mode::Fixed,
                (b"perl-regexp", None) => args.opts.mode = Mode::Perl,
                (b"basic-regexp", None) => args.opts.mode = Mode::Basic,
                (b"ignore-case", None) => args.opts.ignore_case = true,
                (b"invert-match", None) => args.opts.invert_match = true,
                (b"word-regexp", None) => args.opts.whole_word = true,
                (b"line-regexp", None) => args.opts.line_regexp = true,
                (b"line-number", None) => args.opts.line_number = true,
                (b"no-filename", None) => args.opts.no_filename = true,
                (b"quiet" | b"silent", None) => args.opts.quiet = true,
                (b"count", None) => args.opts.output = Output::Count,
                (b"files-with-matches", None) => args.opts.output = Output::FilesMatch,
                (b"files-without-match", None) => args.opts.output = Output::FilesNoMatch,
                (b"regexp", Some(p)) => push_copy(&mut args.patterns, p)?,
                (b"file", Some(f)) => push_copy(&mut args.pattern_files, f)?,
                (b"regexp" | b"file", None) => {
                    let Some(next) = argv.get(i) else { return Err(invalid()) };
                    i += 1;
                    let target = if name == b"regexp" { &mut args.patterns } else { &mut args.pattern_files };
                    push_copy(target, next.as_slice())?;
                }
                (b"max-count", Some(v)) => args.opts.max_count = Some(parse_max_count(v).ok_or(E_USAGE)?),
                (b"max-count", None) => {
                    let Some(next) = argv.get(i) else { return Err(invalid()) };
                    i += 1;
                    args.opts.max_count = Some(parse_max_count(next.as_slice()).ok_or(E_USAGE)?);
                }
                _ => return Err(invalid()),
            }
            continue;
        }
        // A cluster of short options: `-ivc`, `-m2`, `-ematcher`.
        let mut at = 1usize;
        while let Some(&c) = bytes.get(at) {
            at += 1;
            let rest = &bytes[at..];
            let glued = |i: &mut usize| -> Result<&[u8], i32> {
                if !rest.is_empty() {
                    return Ok(rest);
                }
                let Some(next) = argv.get(*i) else { return Err(invalid()) };
                *i += 1;
                Ok(next.as_slice())
            };
            match c {
                b'E' => args.opts.mode = Mode::Extended,
                b'F' => args.opts.mode = Mode::Fixed,
                b'P' => args.opts.mode = Mode::Perl,
                b'G' => args.opts.mode = Mode::Basic,
                b'i' | b'y' => args.opts.ignore_case = true,
                b'v' => args.opts.invert_match = true,
                b'w' => args.opts.whole_word = true,
                b'x' => args.opts.line_regexp = true,
                b'n' => args.opts.line_number = true,
                b'h' => args.opts.no_filename = true,
                b'q' => args.opts.quiet = true,
                b'c' => args.opts.output = Output::Count,
                b'l' => args.opts.output = Output::FilesMatch,
                b'L' => args.opts.output = Output::FilesNoMatch,
                b'e' => {
                    let value = glued(&mut i)?;
                    at = bytes.len();
                    push_copy(&mut args.patterns, value)?;
                }
                b'f' => {
                    let value = glued(&mut i)?;
                    at = bytes.len();
                    push_copy(&mut args.pattern_files, value)?;
                }
                b'm' => {
                    let value = glued(&mut i)?;
                    at = bytes.len();
                    args.opts.max_count = Some(parse_max_count(value).ok_or(E_USAGE)?);
                }
                _ => return Err(invalid()),
            }
        }
    }
    if !args.has_pattern_source() && !args.operands.is_empty() {
        let first = &args.operands.as_slice()[0];
        let mut pattern = KBytes::new_in(b);
        pattern.try_extend_from_slice(first.as_slice()).map_err(|_| E_USAGE)?;
        args.operands.remove(0);
        args.patterns.try_push(pattern).map_err(|_| E_USAGE)?;
    }
    Ok(args)
}
