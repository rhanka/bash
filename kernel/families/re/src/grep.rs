//! `grep` over one input: the line split, the pattern test, and what the run prints.
//!
//! Every line the run reads is decided here: it is printed when the pattern selects it (and `-v` does not
//! invert that choice), `-c` replaces the lines with their count, `-l`/`-L` replace them with the file name,
//! `-q` prints nothing and stops at the first selected line, and `-m` stops the input after that many. The
//! exit status is `grep`'s: 0 when a line was selected, 1 when none was, 2 when a pattern or an input was
//! refused.

use crate::mem::Budget;
use crate::regex::RegexFlags;

use crate::argv::{Args, Options, Output};
use crate::input::{lines, Input};
use crate::matcher::{has_any_needle, Matcher};
use crate::out::Out;

/// The exit status of a run whose pattern or input was refused.
pub const E_USAGE: i32 = 2;
/// The exit status of a run whose pattern selected nothing.
pub const E_NOMATCH: i32 = 1;

/// What one run printed and where it stopped.
struct Scan {
    selected: u64,
    failed: bool,
    stop: bool,
}

impl Scan {
    fn new() -> Self {
        Self { selected: 0, failed: false, stop: false }
    }

    /// Decides one line, whose bytes are `line` without its newline and whose number in `name` is `num`.
    fn line(
        &mut self,
        opts: &Options,
        show_filename: bool,
        matcher: &mut Matcher,
        out: &mut Out,
        b: &Budget,
        name: &[u8],
        num: u64,
        line: &[u8],
    ) {
        if self.stop {
            return;
        }
        let mut work = |_units: u64| Ok(());
        let matched = match matcher.is_match(line, b, &mut work) {
            Ok(v) => v,
            Err(_) => {
                self.failed = true;
                return;
            }
        };
        if matched == opts.invert_match {
            return;
        }
        self.selected += 1;
        let file = (show_filename && !opts.no_filename).then_some(name);
        let printed = if opts.quiet {
            Ok(())
        } else {
            match opts.output {
                Output::Lines => out.line(file, opts.line_number, num, line),
                Output::Count | Output::FilesMatch | Output::FilesNoMatch => Ok(()),
            }
        };
        if printed.is_err() {
            self.failed = true;
            return;
        }
        self.stop = if opts.quiet {
            true
        } else {
            match opts.output {
                Output::Lines | Output::Count | Output::FilesNoMatch => {
                    opts.max_count.is_some_and(|m| self.selected >= m)
                }
                Output::FilesMatch => true,
            }
        };
    }
}

/// Runs `grep` on the input the host copied into the arena, and returns its exit status.
pub fn run(args: &Args, input: Input<'_>, name_override: Option<&[u8]>, b: &Budget) -> i32 {
    let flags = RegexFlags {
        ignore_case: args.opts.ignore_case,
        whole_word: args.opts.whole_word,
        line_regexp: args.opts.line_regexp,
        ..Default::default()
    };
    let mut matcher = match Matcher::compile(args.patterns.as_slice(), args.opts.mode, flags, b) {
        Ok(Ok(m)) => m,
        Ok(Err(_refused)) => return refused(E_USAGE),
        Err(_) => return refused(E_USAGE),
    };
    // With an exact literal the matcher's own shortcut already searches for that one needle, so
    // the prefilter would only repeat the search on matching lines. Otherwise take (never clone)
    // the prefilter: the scan holds it while `is_match` borrows the matcher mutably.
    let needles = if matcher.exact().is_some() { None } else { matcher.take_prefilter() };
    let icase = args.opts.ignore_case;
    // A caller running one file per call names each input itself (`name_override`); its presence
    // means the full multi-file command had several operands, so names print as they would there.
    let show_filename = args.operands.len() > 1 || name_override.is_some();
    let name = name_override.unwrap_or_else(|| args.operands.first().map_or(b"" as &[u8], |n| n.as_slice()));
    let mut out = Out::new(b);
    let mut scan = Scan::new();
    let mut input = input;
    let scanned = lines(&mut input, b, |line, num| {
        // The prefilter rejects a line only when no literal of the pattern occurs in it, so the engine cannot
        // select it and only `-v` can; a line the prefilter keeps is decided by the engine.
        let shortcut = match &needles {
            Some(list) => !has_any_needle(line, list, icase),
            None => false,
        };
        if !shortcut || args.opts.invert_match {
            scan.line(&args.opts, show_filename, &mut matcher, &mut out, b, name, num, line);
        }
        !scan.stop && !scan.failed
    });
    if scanned.is_err() {
        return refused(E_USAGE);
    }
    let file = (show_filename && !args.opts.no_filename).then_some(name);
    let tail = match args.opts.output {
        Output::Count => out.count_line(file, scan.selected),
        Output::FilesMatch if scan.selected > 0 => out.push(name).and_then(|()| out.push(b"\n")),
        Output::FilesNoMatch if scan.selected == 0 => out.push(name).and_then(|()| out.push(b"\n")),
        _ => Ok(()),
    };
    if tail.is_err() || out.flush().is_err() || scan.failed {
        return refused(E_USAGE);
    }
    if scan.selected > 0 {
        0
    } else {
        E_NOMATCH
    }
}

/// Reports `status` as the run's status, and as the kernel error code when it is not a plain no-match.
fn refused(status: i32) -> i32 {
    let _ = crate::region::k_err(status as u32);
    status
}
