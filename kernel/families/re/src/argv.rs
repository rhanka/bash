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
