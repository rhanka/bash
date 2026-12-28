use super::{
    finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes,
    KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply,
};
use super::parts::grep_walk::{
    accept_file, heap_step, join_path, kind_to_u8, u8_to_kind, META_STRIDE, SIFT_NONE,
};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};
use crate::limits::{self, id_of_index, I_ARRAY_ELEMENTS, I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::mem::{Budget, MemError, MemResult};
use crate::regex::{
    char_matches_icase, decode_scalar, BreDialect, CompileLimits, CompiledRegex, MatchError,
    PikeSearch, RegexError, RegexFlags, RegexMode, Span,
};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[
    CommandSpec {
        name: "grep",
        kind: CommandKind::Standard,
        flags: &[
            "-E", "-F", "-P", "-i", "-v", "-w", "-x", "-c", "-l", "-L", "-n", "-h", "-o", "-q",
            "-r", "-m", "-A", "-B", "-C", "-e", "-f",
            "-R", "--recursive", "--include", "--exclude", "--exclude-dir",
        ],
        start: start_grep,
    },
    CommandSpec { name: "egrep", kind: CommandKind::Standard, flags: &[], start: start_egrep },
    CommandSpec { name: "fgrep", kind: CommandKind::Standard, flags: &[], start: start_fgrep },
];

const HELP: &str = "grep - print lines that match patterns\n\nUsage: grep [OPTION]... PATTERN [FILE]...\n\nDescription:\n  Search for PATTERN in each FILE.\n  With no FILE, or when FILE is -, read standard input.\n\nOptions:\n  -E, --extended-regexp    PATTERN is an extended regular expression\n  -P, --perl-regexp        PATTERN is a Perl regular expression\n  -F, --fixed-strings      PATTERN is a set of newline-separated strings\n  -i, --ignore-case        ignore case distinctions\n  -v, --invert-match       select non-matching lines\n  -w, --word-regexp        match only whole words\n  -x, --line-regexp        match only whole lines\n  -c, --count              print only a count of matching lines\n  -l, --files-with-matches print only names of files with matches\n  -L, --files-without-match print names of files with no matches\n  -m NUM, --max-count=NUM  stop after NUM matches\n  -n, --line-number        print line number with output lines\n  -h, --no-filename        suppress the file name prefix on output\n  -o, --only-matching      show only nonempty parts of lines that match\n  -q, --quiet, --silent    suppress all normal output\n  -r, -R, --recursive      search directories recursively\n  -A NUM                   print NUM lines of trailing context\n  -B NUM                   print NUM lines of leading context\n  -C NUM                   print NUM lines of context\n  -e PATTERN               use PATTERN for matching\n  -f FILE, --file=FILE     obtain patterns from FILE, one per line\n      --include=GLOB       search only files matching GLOB\n      --exclude=GLOB       skip files matching GLOB\n      --exclude-dir=DIR    skip directories matching DIR\n      --help               display this help and exit\n";

const SCAN_STEP: usize = 16_384;
const LONG_LINE: usize = 1024;
const MAX_NEEDLE: usize = 4096;

/// Operand origins after file-pattern expansion: as typed, or selected by a single-level
/// pattern or by a `**` pattern.
const TYPED: u8 = 0;
const LISTED: u8 = 1;
const WALKED: u8 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode { Basic, Extended, Fixed, Perl }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OutputMode { Quiet, FilesMatch, FilesNoMatch, Count, Lines }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CtxVal { Invalid, Neg, Num(u64) }

impl CtxVal {
    fn pos(self) -> usize {
        match self { CtxVal::Num(n) => usize::try_from(n).unwrap_or(usize::MAX), _ => 0 }
    }

    fn sep_val(self) -> Option<u64> {
        match self { CtxVal::Invalid => None, CtxVal::Neg => Some(0), CtxVal::Num(n) => Some(n) }
    }
}

#[derive(Clone, Copy, Debug)]
struct GrepOpts {
    mode: Mode,
    ignore_case: bool,
    invert_match: bool,
    whole_word: bool,
    line_regexp: bool,
    line_number: bool,
    no_filename: bool,
    only_matching: bool,
    output: OutputMode,
    max_count: Option<u64>,
    ctx_after: CtxVal,
    ctx_before: CtxVal,
    recursive: bool,
}

impl GrepOpts {
    fn ctx_active(&self) -> bool {
        matches!(self.output, OutputMode::Lines)
            && (self.ctx_after != CtxVal::Num(0) || self.ctx_before != CtxVal::Num(0))
    }
}

struct ParsedArgs {
    opts: GrepOpts,
    patterns: KVec<KBytes>,
    pattern_files: KVec<KBytes>,
    operands: KVec<KBytes>,
    includes: KVec<KBytes>,
    excludes: KVec<KBytes>,
    exclude_dirs: KVec<KBytes>,
}

fn start_grep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Basic) }
fn start_egrep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Extended) }
fn start_fgrep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Fixed) }

#[inline(never)]
fn start_mode(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>, forced: Mode) -> Result<CmdPoll, Fail> {
    let parsed = match parse_args(ctx, &args, forced)? {
        Ok(p) => p,
        Err(poll) => return Ok(poll),
    };
    let frame = GrepFrame::new(parsed, ctx.live_budget());
    finish_frame(ctx, frame)
}

fn push_diag(out: &mut KBytes, parts: &[&[u8]]) -> MemResult<()> {
    out.try_extend_from_slice(b"grep: ")?;
    for p in parts { out.try_extend_from_slice(p)?; }
    out.try_push(b'\n')
}

fn diag_usage(ctx: &mut CmdCtx<'_>, parts: &[&[u8]], status: i32) -> Result<CmdPoll, Fail> {
    let mut msg = KBytes::new_in(ctx.live_budget());
    for p in parts { msg.try_extend_from_slice(p)?; }
    support::usage_error(ctx, "grep", &msg, status)
}

fn parse_ctx_num(s: &[u8]) -> CtxVal {
    let mut i = 0;
    while s.get(i).is_some_and(|&b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)) { i += 1; }
    let neg = match s.get(i) { Some(&b'-') => { i += 1; true } Some(&b'+') => { i += 1; false } _ => false };
    let (mut any, mut val) = (false, 0u64);
    while let Some(&b) = s.get(i) {
        if !b.is_ascii_digit() { break; }
        any = true;
        val = val.saturating_mul(10).saturating_add(u64::from(b - b'0'));
        i += 1;
    }
    if !any { CtxVal::Invalid } else if val == 0 { CtxVal::Num(0) } else if neg { CtxVal::Neg } else { CtxVal::Num(val) }
}

fn parse_max_count(s: &[u8]) -> Option<u64> {
    match parse_ctx_num(s) { CtxVal::Num(n) if n > 0 => Some(n), _ => None }
}

/// Long options sorted by name, with their slot: 0 = help, 1 = file, 2..14 = boolean flags,
/// 15 = quiet, 16 = recursive. The `--include`/`--exclude`/`--exclude-dir` values are only
/// admitted in their `--opt=value` form, which the prefix arms below handle.
const LONG_OPTS: &[(&[u8], u8)] = &[
    (b"--count", 9),
    (b"--extended-regexp", 2),
    (b"--file", 1),
    (b"--files-with-matches", 10),
    (b"--files-without-match", 11),
    (b"--fixed-strings", 3),
    (b"--help", 0),
    (b"--ignore-case", 5),
    (b"--invert-match", 6),
    (b"--line-number", 12),
    (b"--line-regexp", 8),
    (b"--no-filename", 13),
    (b"--only-matching", 14),
    (b"--perl-regexp", 4),
    (b"--quiet", 15),
    (b"--recursive", 16),
    (b"--silent", 15),
    (b"--word-regexp", 7),
];

fn long_slot(arg: &[u8]) -> Option<u8> {
    LONG_OPTS.binary_search_by(|(name, _)| name.cmp(&arg)).ok().map(|i| LONG_OPTS[i].1)
}

#[inline(never)]
fn parse_args(ctx: &mut CmdCtx<'_>, args: &[KBytes], forced: Mode) -> Result<Result<ParsedArgs, CmdPoll>, Fail> {
    let b = ctx.live_budget().clone();
    let (mut has_e, mut has_f, mut has_p) = (forced == Mode::Extended, forced == Mode::Fixed, forced == Mode::Perl);
    let (mut ignore_case, mut invert_match, mut whole_word, mut line_regexp) = (false, false, false, false);
    let (mut count, mut files_match, mut files_nomatch, mut line_number) = (false, false, false, false);
    let (mut no_filename, mut only_matching, mut quiet) = (false, false, false);
    let (mut recursive, mut max_count) = (false, None);
    let (mut ctx_after, mut ctx_before) = (CtxVal::Num(0), CtxVal::Num(0));
    let (mut e_args, mut pattern_files, mut operands) = (KVec::new_in(&b), KVec::new_in(&b), KVec::new_in(&b));
    let (mut includes, mut excludes, mut exclude_dirs) = (KVec::new_in(&b), KVec::new_in(&b), KVec::new_in(&b));
    let (mut ended, mut idx) = (false, 0usize);

    while let Some(arg_buf) = args.get(idx) {
        let arg = arg_buf.as_slice();
        if ended || !arg.starts_with(b"-") || arg == b"-" {
            operands.try_push(bytes_in(arg, &b)?)?;
            idx += 1;
            continue;
        }
        if arg == b"--" { ended = true; idx += 1; continue; }
        if arg.starts_with(b"--") {
            match long_slot(arg) {
                Some(0) => return Ok(Err(support::help(ctx, HELP)?)),
                Some(1) => {
                    let Some(next) = args.get(idx + 1) else {
                        return Ok(Err(support::usage_error(ctx, "grep", b"option '--file' requires an argument", 2)?));
                    };
                    idx += 1;
                    pattern_files.try_push(bytes_in(next, &b)?)?;
                }
                Some(slot) => match slot {
                    2 => has_e = true,
                    3 => has_f = true,
                    4 => has_p = true,
                    5 => ignore_case = true,
                    6 => invert_match = true,
                    7 => whole_word = true,
                    8 => line_regexp = true,
                    9 => count = true,
                    10 => files_match = true,
                    11 => files_nomatch = true,
                    12 => line_number = true,
                    13 => no_filename = true,
                    14 => only_matching = true,
                    16 => recursive = true,
                    _ => quiet = true,
                },
                None => {
                    if let Some(v) = arg.strip_prefix(b"--max-count=") { max_count = parse_max_count(v); }
                    else if let Some((v, dst)) = [
                        (b"--file=".as_slice(), &mut pattern_files),
                        (b"--include=".as_slice(), &mut includes),
                        (b"--exclude-dir=".as_slice(), &mut exclude_dirs),
                        (b"--exclude=".as_slice(), &mut excludes),
                    ].into_iter().find_map(|(p, dst)| arg.strip_prefix(p).map(|v| (v, dst))) {
                        dst.try_push(bytes_in(v, &b)?)?;
                    }
                    else { return Ok(Err(support::unknown_option(ctx, "grep", arg)?)); }
                }
            }
            idx += 1;
            continue;
        }
        if matches!(arg, b"-e" | b"-m" | b"-A" | b"-B" | b"-C") {
            let Some(next) = args.get(idx + 1) else {
                return Ok(Err(support::unknown_option(ctx, "grep", arg)?));
            };
            match arg {
                b"-e" => e_args.try_push(bytes_in(next, &b)?)?,
                b"-m" => max_count = parse_max_count(next),
                b"-A" => ctx_after = parse_ctx_num(next),
                b"-B" => ctx_before = parse_ctx_num(next),
                _ => { let v = parse_ctx_num(next); ctx_after = v; ctx_before = v; }
            }
            idx += 2;
            continue;
        }
        if let (Some(&flag), Some(num)) = (arg.get(1), arg.get(2..)) {
            if matches!(flag, b'm' | b'A' | b'B' | b'C') && !num.is_empty() && num.iter().all(|c| c.is_ascii_digit()) {
                let v = parse_ctx_num(num);
                match flag {
                    b'm' => max_count = match v { CtxVal::Num(n) if n > 0 => Some(n), _ => None },
                    b'A' => ctx_after = v,
                    b'B' => ctx_before = v,
                    _ => { ctx_after = v; ctx_before = v; }
                }
                idx += 1;
                continue;
            }
        }
        let rest = arg.get(1..).unwrap_or(b"");
        let mut j = 0;
        while let Some(&c) = rest.get(j) {
            match c {
                b'E' => has_e = true, b'F' => has_f = true, b'P' => has_p = true,
                b'i' => ignore_case = true, b'v' => invert_match = true, b'w' => whole_word = true,
                b'x' => line_regexp = true, b'c' => count = true, b'l' => files_match = true,
                b'L' => files_nomatch = true, b'n' => line_number = true, b'h' => no_filename = true,
                b'o' => only_matching = true, b'q' => quiet = true,
                b'r' | b'R' => recursive = true,
                b'f' => {
                    let tail = rest.get(j + 1..).unwrap_or(b"");
                    if !tail.is_empty() { pattern_files.try_push(bytes_in(tail, &b)?)?; }
                    else if let Some(next) = args.get(idx + 1) { idx += 1; pattern_files.try_push(bytes_in(next, &b)?)?; }
                    else { return Ok(Err(support::usage_error(ctx, "grep", b"option requires an argument -- 'f'", 2)?)); }
                    break;
                }
                _ => return Ok(Err(support::invalid_bundle_opt(ctx, "grep", rest.get(j..).unwrap_or(b""))?)),
            }
            j += 1;
        }
        idx += 1;
    }

    let mut patterns = KVec::new_in(&b);
    if e_args.is_empty() && pattern_files.is_empty() {
        if operands.is_empty() {
            return Ok(Err(support::usage_error(ctx, "grep", b"missing pattern", 2)?));
        }
        e_args.try_push(operands.remove(0))?;
    }
    for a in e_args.as_slice() {
        for p in a.split(|&c| c == b'\n') { patterns.try_push(bytes_in(p, &b)?)?; }
    }
    let mode = if has_f { Mode::Fixed } else if has_e { Mode::Extended } else if has_p { Mode::Perl } else { Mode::Basic };
    let output = if quiet { OutputMode::Quiet }
        else if files_match { OutputMode::FilesMatch }
        else if files_nomatch { OutputMode::FilesNoMatch }
        else if count { OutputMode::Count }
        else { OutputMode::Lines };
    Ok(Ok(ParsedArgs {
        opts: GrepOpts { mode, ignore_case, invert_match, whole_word, line_regexp, line_number, no_filename, only_matching, output, max_count, ctx_after, ctx_before, recursive },
        patterns, pattern_files, operands, includes, excludes, exclude_dirs,
    }))
}

// ---------------------------------------------------------------------------
// Matcher & literal prefilter (independent of option scan for S2 & L16d `rg`)

struct Matcher {
    regexes: KVec<CompiledRegex>,
    prefilter: Option<KVec<KBytes>>,
    prefilter_overlap: usize,
    exact_ascii: Option<KBytes>,
}

impl Matcher {
    fn empty(b: &Budget) -> Self {
        Self { regexes: KVec::new_in(b), prefilter: None, prefilter_overlap: 0, exact_ascii: None }
    }

    #[inline(never)]
    fn compile(
        patterns: &[KBytes], mode: Mode, flags: RegexFlags,
        allow_prefilter: bool, allow_exact: bool, b: &Budget,
    ) -> Result<Result<Self, KBytes>, Fail> {
        let rmode = match mode {
            Mode::Basic => RegexMode::Basic(BreDialect::Grep),
            Mode::Extended => RegexMode::Extended,
            Mode::Fixed => RegexMode::Fixed,
            Mode::Perl => RegexMode::Perl,
        };
        let mut regexes = KVec::new_in(b);
        regexes.try_reserve(patterns.len())?;
        for pat in patterns {
            match CompiledRegex::compile(pat, rmode, flags, CompileLimits::default(), b) {
                Ok(re) => regexes.try_push(re)?,
                Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
                Err(_) => return Ok(Err(bytes_in(pat, b)?)),
            }
        }
        let prefilter = if allow_prefilter { extract_prefilter(patterns, mode, b)? } else { None };
        let prefilter_overlap = prefilter.as_ref().map_or(0, |ns| {
            let max_len = ns.as_slice().iter().map(|n| n.len()).max().unwrap_or(0);
            if flags.ignore_case { max_len.saturating_mul(2).max(4) } else { max_len.saturating_sub(1) }
        });
        let exact_ascii = if allow_exact && !flags.ignore_case && !flags.whole_word && !flags.line_regexp && patterns.len() == 1 {
            extract_exact_ascii(patterns.first().map_or(b"".as_slice(), KBytes::as_slice), mode, b)?
        } else { None };
        Ok(Ok(Self { regexes, prefilter, prefilter_overlap, exact_ascii }))
    }

    fn is_match_short(&mut self, line: &[u8], b: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<bool, MatchError> {
        if let Some(lit) = &self.exact_ascii { return Ok(find_bytes(line, 0, lit).is_some()); }
        for re in self.regexes.as_mut_slice() {
            if re.is_match(line, b, work)? { return Ok(true); }
        }
        Ok(false)
    }

    fn find_next_part(&mut self, line: &[u8], at: usize, b: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Option<Span>, MatchError> {
        let mut best: Option<Span> = None;
        for re in self.regexes.as_mut_slice() {
            if let Some(span) = re.find_at(line, at, b, work)? {
                if best.is_none_or(|p| span.start < p.start) {
                    best = Some(span);
                    if span.start == at { break; }
                }
            }
        }
        Ok(best)
    }
}

fn is_lit_esc(c: u8, bre: bool) -> bool {
    c.is_ascii_punctuation() && !(bre && matches!(c, b'(' | b')' | b'{' | b'}' | b'<' | b'>' | b'|'))
}

fn is_meta(c: u8, bre: bool) -> bool {
    if bre { matches!(c, b'.' | b'*' | b'[') }
    else { matches!(c, b'.' | b'*' | b'+' | b'?' | b'[' | b'(' | b')' | b'{' | b'}' | b'|') }
}

fn parse_literal_branches(pat: &[u8], bre: bool, allow_alt_anchor: bool, out: &mut KVec<KBytes>, b: &Budget) -> MemResult<bool> {
    let mut cur = KBytes::new_in(b);
    let (mut at_start, mut i) = (true, 0usize);
    while let Some(&c) = pat.get(i) {
        let is_alt = allow_alt_anchor && ((bre && c == b'\\' && pat.get(i + 1) == Some(&b'|')) || (!bre && c == b'|'));
        if is_alt {
            if cur.is_empty() || cur.len() > MAX_NEEDLE { return Ok(false); }
            out.try_push(core::mem::replace(&mut cur, KBytes::new_in(b)))?;
            at_start = true;
            i += if bre { 2 } else { 1 };
            continue;
        }
        if allow_alt_anchor && at_start && c == b'^' { at_start = false; i += 1; continue; }
        at_start = false;
        if c == b'$' {
            let at_end = allow_alt_anchor && (i + 1 == pat.len()
                || (bre && pat.get(i + 1) == Some(&b'\\') && pat.get(i + 2) == Some(&b'|'))
                || (!bre && pat.get(i + 1) == Some(&b'|')));
            if at_end { i += 1; continue; }
            return Ok(false);
        }
        if c == b'^' { return Ok(false); }
        if c == b'\\' {
            let Some(&next) = pat.get(i + 1) else { return Ok(false) };
            if !is_lit_esc(next, bre) { return Ok(false); }
            cur.try_push(next)?;
            i += 2;
            continue;
        }
        if is_meta(c, bre) { return Ok(false); }
        cur.try_push(c)?;
        i += 1;
    }
    if cur.is_empty() || cur.len() > MAX_NEEDLE { return Ok(false); }
    out.try_push(cur)?;
    Ok(true)
}

fn extract_exact_ascii(pat: &[u8], mode: Mode, b: &Budget) -> MemResult<Option<KBytes>> {
    if pat.is_empty() { return Ok(None); }
    if mode == Mode::Fixed { return Ok(pat.is_ascii().then(|| bytes_in(pat, b)).transpose()?); }
    let mut out = KVec::new_in(b);
    if !parse_literal_branches(pat, mode == Mode::Basic, false, &mut out, b)? { return Ok(None); }
    Ok(out.pop().filter(|v| v.is_ascii()))
}

fn extract_prefilter(patterns: &[KBytes], mode: Mode, b: &Budget) -> MemResult<Option<KVec<KBytes>>> {
    if patterns.is_empty() { return Ok(None); }
    let mut needles = KVec::new_in(b);
    if mode == Mode::Basic {
        for pat in patterns {
            if !parse_literal_branches(pat, true, true, &mut needles, b)? { return Ok(None); }
        }
    } else {
        let Some(pat) = (patterns.len() == 1).then(|| patterns.first().map(KBytes::as_slice)).flatten() else { return Ok(None); };
        if mode == Mode::Fixed {
            if pat.is_empty() || pat.len() > MAX_NEEDLE { return Ok(None); }
            needles.try_push(bytes_in(pat, b)?)?;
        } else if !parse_literal_branches(pat, false, true, &mut needles, b)? {
            return Ok(None);
        }
    }
    Ok((!needles.is_empty()).then_some(needles))
}

fn find_bytes(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    let Some(&first) = needle.first() else { return Some(start) };
    if needle.len() > haystack.len().saturating_sub(start) { return None; }
    let (last, mut i) = (haystack.len() - needle.len(), start);
    while i <= last {
        if haystack.get(i) == Some(&first) && haystack.get(i..i + needle.len()) == Some(needle) { return Some(i); }
        i += 1;
    }
    None
}

#[inline(never)]
fn count_exact_lines(ctx: &mut CmdCtx<'_>, mut rem: &[u8], lit: &[u8], limit: u64) -> Result<(usize, u64, u64), Fail> {
    let (len, mut lines, mut matches) = (rem.len(), 0, 0);
    while lines < limit {
        let Some(end) = rem.iter().take(LONG_LINE + 1).position(|&c| c == b'\n') else { break };
        if lines > 0 && ctx.should_yield() { break; }
        // The bc2 slice budget observes the global work counter between lines.
        ctx.charge_work(1)?;
        matches += u64::from(rem.get(..end).is_some_and(|line| find_bytes(line, 0, lit).is_some()));
        lines += 1;
        rem = rem.get(end + 1..).unwrap_or(b"");
    }
    Ok((len - rem.len(), lines, matches))
}

fn contains_icase(haystack: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else { return true };
    if needle.is_ascii() {
        if needle.len() > haystack.len() { return false; }
        let (lo, hi, last) = (first.to_ascii_lowercase(), first.to_ascii_uppercase(), haystack.len() - needle.len());
        let mut i = 0;
        while i <= last {
            let Some(&c) = haystack.get(i) else { break };
            if (c == lo || c == hi) && haystack.get(i..i + needle.len()).is_some_and(|s| s.eq_ignore_ascii_case(needle)) {
                return true;
            }
            i += 1;
        }
        return false;
    }
    let mut h_pos = 0;
    while h_pos < haystack.len() {
        let (mut hi, mut ni, mut ok) = (h_pos, 0, true);
        while ni < needle.len() {
            if hi >= haystack.len() { ok = false; break; }
            let ((nc, nl), (hc, hl)) = (decode_scalar(needle, ni), decode_scalar(haystack, hi));
            if !char_matches_icase(nc, hc) { ok = false; break; }
            ni += nl; hi += hl;
        }
        if ok { return true; }
        h_pos += decode_scalar(haystack, h_pos).1;
    }
    false
}

fn slice_has_any_needle(haystack: &[u8], needles: &[KBytes], icase: bool) -> bool {
    needles.iter().any(|n| if icase { contains_icase(haystack, n) } else { find_bytes(haystack, 0, n).is_some() })
}

fn glob_meta(p: &[u8]) -> bool { p.iter().any(|&c| matches!(c, b'*' | b'?' | b'[')) }

fn one_pat(v: KBytes, b: &Budget) -> MemResult<KVec<KBytes>> {
    let mut list = KVec::new_in(b);
    list.try_push(v)?;
    Ok(list)
}

fn join_disp(parent: &[u8], name: &[u8], b: &Budget) -> MemResult<KBytes> {
    if parent.is_empty() || parent == b"." { return bytes_in(name, b); }
    let mut out = bytes_in(parent, b)?;
    if !parent.ends_with(b"/") { out.try_push(b'/')?; }
    out.try_extend_from_slice(name)?;
    Ok(out)
}

fn map_match_err(e: MatchError) -> Fail {
    match e { MatchError::Mem(m) => Fail::Mem(m), _ => Fail::Work }
}

// ---------------------------------------------------------------------------
// Resumable frame state machine

enum Phase {
    LoadPatternFile { pf_idx: usize, vfs: Option<VfsAccess> },
    Compile,
    Expand,
    AfterExpand,
    /// Recursive mode: the walk yields the next file to search.
    Walk,
    NextInput { idx: usize },
    ReadInput { idx: usize, name: KBytes, vfs: VfsAccess },
    Scan(InputScan),
    Flush { out_charged: bool, err_pos: usize, exit_code: i32 },
}

enum ScanStage {
    Prefilter { chunk_idx: usize, offset: usize, tail: KBytes },
    CountNewlines { chunk_idx: usize, offset: usize, newlines: u64 },
    Lines,
}

struct OnlyMatchState { pos: usize, matched_any: bool, ctx_flushed: bool, line_num: u64 }

struct InputScan {
    idx: usize, name: KBytes, data: KChunks, stage: ScanStage,
    chunk_idx: usize, chunk_off: usize, line_buf: KBytes, reading_line: bool,
    line_num: u64, selected_count: u64, match_count: u64, records: u64, match_work: u64,
    before_offs: KVec<usize>, before_head: usize, before_first_ln: u64,
    data_pos: usize, cur_line_start: usize,
    after_left: u64, last_printed: u64, stop_after_ctx: bool,
    // The window-match fields are plain fields with an active flag rather than an
    // `Option<WindowState>`, so dropping a scan needs no drop for that wrapper type.
    window_active: bool, window_pat: usize, window_search: PikeSearch, window_line: u64,
    only_match: Option<OnlyMatchState>,
}

impl InputScan {
    fn materialize_line(line_buf: &mut KBytes, borrowed: Option<&[u8]>) -> MemResult<()> {
        if let Some(line) = borrowed { line_buf.try_extend_from_slice(line)?; }
        Ok(())
    }

    fn bump_work(work: &mut u64, ctx: &CmdCtx<'_>, delta: u64, cap: u64) -> Result<(), Fail> {
        *work = work.saturating_add(delta);
        if *work > cap {
            return Err(support::limit(ctx, "search", "matching work", cap, false, "maxLoopIterations"));
        }
        Ok(())
    }

    fn bump_record(&mut self, ctx: &CmdCtx<'_>, cap: u64) -> Result<(), Fail> {
        self.records += 1;
        if self.records > cap {
            return Err(support::limit(ctx, "search", "result", cap, false, "maxArrayElements"));
        }
        Ok(())
    }
}

struct GrepFrame {
    opts: GrepOpts,
    patterns: KVec<KBytes>,
    pattern_files: KVec<KBytes>,
    operands: KVec<KBytes>,
    includes: KVec<KBytes>,
    excludes: KVec<KBytes>,
    exclude_dirs: KVec<KBytes>,
    matcher: Matcher,
    walking: bool, walk_stage: u8, walk_pending: Option<VfsAccess>,
    walk_read_stk: KVec<KBytes>, walk_disp_stk: KVec<KBytes>,
    walk_names: KVec<KBytes>, walk_kinds: KVec<u8>, walk_meta: KVec<usize>,
    walk_root: usize,
    walk_cur_display: KBytes, walk_cur_read: KBytes,
    walk_cur_explicit: bool, walk_cur_linked: bool, walk_cur_literal: Kind, walk_entries_left: u64,
    glob_ops: u64, glob_cap: u64, walk_files: u64, stdin_credit: u64, exp_out: KVec<KBytes>, exp_tags: KVec<u8>, expanded: bool,
    stdin_cache: Option<KChunks>,
    stdin_loaded: bool,
    stdin_used_by_pfile: bool,
    stdin_used_by_operand: bool,
    any_selected: bool,
    had_error: bool,
    out_buf: KChunks,
    err_buf: KBytes,
    phase: Phase,
}

impl GrepFrame {
    fn new(p: ParsedArgs, b: &Budget) -> Self {
        let phase = if p.pattern_files.is_empty() { Phase::Compile } else { Phase::LoadPatternFile { pf_idx: 0, vfs: None } };
        Self {
            opts: p.opts, patterns: p.patterns, pattern_files: p.pattern_files, operands: p.operands,
            includes: p.includes, excludes: p.excludes, exclude_dirs: p.exclude_dirs,
            matcher: Matcher::empty(b), walking: false, walk_stage: 0, walk_pending: None,
            walk_read_stk: KVec::new_in(b), walk_disp_stk: KVec::new_in(b),
            walk_names: KVec::new_in(b), walk_kinds: KVec::new_in(b),
            walk_meta: KVec::new_in(b), walk_root: 0,
            walk_cur_display: KBytes::new_in(b), walk_cur_read: KBytes::new_in(b),
            walk_cur_explicit: false, walk_cur_linked: false, walk_cur_literal: Kind::File,
            walk_entries_left: 0, glob_ops: 0, glob_cap: u64::MAX, walk_files: 0, stdin_credit: 0,
            exp_out: KVec::new_in(b), exp_tags: KVec::new_in(b), expanded: false,
            stdin_cache: None, stdin_loaded: false,
            stdin_used_by_pfile: false, stdin_used_by_operand: false,
            any_selected: false, had_error: false, out_buf: KChunks::new_in(b), err_buf: KBytes::new_in(b), phase,
        }
    }

    /// The name prefix is shown when two or more operands are given, as in non-recursive mode,
    /// and in recursive mode for every file operand. Standard input is prefixed only when two
    /// or more operands are given, exactly as the oracle behaves in both modes.
    fn show_filename(&self, name: &[u8]) -> bool {
        !self.opts.no_filename
            && (self.operands.len() > 1 || (self.opts.recursive && name != b"(standard input)"))
    }
    fn max_array(&self, ctx: &CmdCtx<'_>) -> u64 { ctx.limits().vals[I_ARRAY_ELEMENTS] }
    fn work_cap(&self, ctx: &CmdCtx<'_>) -> u64 {
        let max_arr = self.max_array(ctx);
        let max_loop = limits::index_of("maxLoopIterations").and_then(|i| ctx.limits().vals.get(i).copied()).unwrap_or(u64::MAX);
        max_loop.max(max_arr.min(max_loop.saturating_mul(10)))
    }

    fn glob_tick(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        self.glob_ops = self.glob_ops.saturating_add(1);
        if self.glob_ops > self.glob_cap {
            return Err(support::limit(ctx, "grep", "glob operation", self.glob_cap, false, "maxGlobOperations"));
        }
        Ok(())
    }

    /// Counts one collected file: `maxArrayElements` bounds the total over the operands, walks and
    /// file patterns of the command.
    fn count_walk_file(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        self.walk_files = self.walk_files.saturating_add(1);
        let cap = self.max_array(ctx);
        if self.walk_files > cap {
            return Err(support::limit(ctx, "grep", "array element", cap, false, "maxArrayElements"));
        }
        Ok(())
    }

    fn append_out(&mut self, ctx: &CmdCtx<'_>, data: &[u8]) -> Result<(), Fail> {
        self.out_buf.try_append(data)?;
        if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
        Ok(())
    }

    fn append_line(&mut self, ctx: &CmdCtx<'_>, name: &[u8], line_num: u64, content: &[u8], sep: &[u8]) -> Result<(), Fail> {
        if self.show_filename(name) { self.out_buf.try_append(name)?; self.out_buf.try_append(sep)?; }
        if self.opts.line_number {
            let mut num = [0u8; 20];
            self.out_buf.try_append(support::fmt_u64(line_num, &mut num))?;
            self.out_buf.try_append(sep)?;
        }
        self.out_buf.try_append(content)?;
        self.append_out(ctx, b"\n")
    }

    fn ensure_stdin(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        if self.stdin_loaded { return Ok(true); }
        let b = ctx.live_budget().clone();
        let cache = self.stdin_cache.get_or_insert_with(|| KChunks::new_in(&b));
        let mut buf = [0u8; BYTE_CHUNK];
        let mut copied = 0;
        while !ctx.stdin().is_empty() && copied < SCAN_STEP {
            let n = ctx.stdin().read_at(0, &mut buf);
            if n == 0 { break; }
            ctx.stdin().drain_front(n, |_| {});
            if let Some(s) = buf.get(..n) { cache.try_append(s)?; }
            ctx.charge_work(1)?;
            copied += n;
        }
        if ctx.stdin().is_empty() { self.stdin_loaded = true; Ok(true) } else { Ok(false) }
    }

    /// Where operand `idx` comes from: `TYPED`, `LISTED` or `WALKED`.
    fn op_tag(&self, idx: usize) -> u8 { self.exp_tags.get(idx).copied().unwrap_or(TYPED) }

    fn exp_push(&mut self, ctx: &CmdCtx<'_>, path: KBytes, tag: u8) -> Result<(), Fail> {
        self.exp_out.try_push(path)?;
        self.exp_tags.try_push(tag)?;
        // With `-r` a typed operand counts when the walk reads it, a selected path both times.
        if tag == TYPED && self.opts.recursive { return Ok(()); }
        if tag != TYPED { self.stdin_credit += 1; }
        self.count_walk_file(ctx)
    }

    /// The name pattern of the operand being expanded: the last component, or the text
    /// between the first `**` and the next one.
    fn exp_pattern(&self, b: &Budget) -> Result<KBytes, Fail> {
        let op = self.operands.get(self.walk_root).ok_or(Fail::Work)?.as_slice();
        let pat = match find_bytes(op, 0, b"**") {
            Some(pos) => {
                let rest = op.get(pos + 2..).unwrap_or(b"");
                let rest = rest.get(..find_bytes(rest, 0, b"**").unwrap_or(rest.len())).unwrap_or(b"");
                rest.strip_prefix(b"/").unwrap_or(rest)
            }
            None => op.rsplit(|&c| c == b'/').next().unwrap_or(b""),
        };
        Ok(bytes_in(pat, b)?)
    }

    /// Pushes a directory frame for `walk_cur_read` / `walk_cur_display` over its unsorted entries.
    fn push_frame(&mut self, mut entries: KVec<(KBytes, Kind)>, b: &Budget) -> Result<(), Fail> {
        let (start, len) = (self.walk_names.len(), entries.len());
        while let Some((n, k)) = entries.pop() {
            self.walk_names.try_push(n)?;
            self.walk_kinds.try_push(kind_to_u8(k))?;
        }
        let r = core::mem::replace(&mut self.walk_cur_read, KBytes::new_in(b));
        let d = core::mem::replace(&mut self.walk_cur_display, KBytes::new_in(b));
        self.walk_read_stk.try_push(r)?;
        self.walk_disp_stk.try_push(d)?;
        self.walk_meta.try_extend_from_slice(&[start, len, len / 2, SIFT_NONE, usize::from(self.walk_cur_linked)])?;
        Ok(())
    }

    /// One bounded step over the top frame's heap. 0: sift work is left; 1: the frame was empty
    /// and is popped; 2: its smallest entry is now last in `walk_names` and `walk_kinds`.
    #[inline(never)]
    fn heap_min(&mut self) -> Result<u8, Fail> {
        if !heap_step(&mut self.walk_names, &mut self.walk_kinds, &mut self.walk_meta)? { return Ok(0); }
        let base = self.walk_meta.len().checked_sub(META_STRIDE).ok_or(Fail::Work)?;
        let [start, len, _, sift, _] = self.walk_meta.as_mut_slice().get_mut(base..).ok_or(Fail::Work)? else { return Err(Fail::Work); };
        if *len == 0 { self.walk_meta.truncate(base); self.walk_read_stk.pop(); self.walk_disp_stk.pop(); return Ok(1); }
        *len -= 1;
        if *len > 0 { *sift = 0; }
        let (first, last) = (*start, *start + *len);
        self.walk_names.as_mut_slice().swap(first, last);
        self.walk_kinds.as_mut_slice().swap(first, last);
        Ok(2)
    }

    fn push_pattern(&mut self, ctx: &CmdCtx<'_>, pat: KBytes, max_arr: u64) -> Result<(), Fail> {
        self.patterns.try_push(pat)?;
        if self.patterns.len() as u64 > max_arr {
            return Err(support::limit(ctx, "grep", "array element", max_arr, false, "maxArrayElements"));
        }
        Ok(())
    }

    fn add_patterns_from_chunks(&mut self, ctx: &CmdCtx<'_>, chunks: &KChunks) -> Result<(), Fail> {
        if chunks.is_empty() { return Ok(()); }
        let (b, max_arr) = (ctx.live_budget().clone(), self.max_array(ctx));
        let mut cur = KBytes::new_in(&b);
        for slice in chunks.chunks() {
            for &c in slice {
                if c == b'\n' { self.push_pattern(ctx, core::mem::replace(&mut cur, KBytes::new_in(&b)), max_arr)?; }
                else { cur.try_push(c)?; }
            }
        }
        if chunks.chunks().last().and_then(|s| s.last().copied()) != Some(b'\n') {
            self.push_pattern(ctx, cur, max_arr)?;
        }
        Ok(())
    }

    fn start_scan(&self, ctx: &CmdCtx<'_>, idx: usize, name: KBytes, data: KChunks) -> MemResult<InputScan> {
        let b = ctx.live_budget();
        let stage = if !self.operands.is_empty() && self.matcher.prefilter.is_some() {
            ScanStage::Prefilter { chunk_idx: 0, offset: 0, tail: KBytes::new_in(b) }
        } else {
            ScanStage::CountNewlines { chunk_idx: 0, offset: 0, newlines: 0 }
        };
        Ok(InputScan {
            idx, name, data, stage, chunk_idx: 0, chunk_off: 0, line_buf: KBytes::new_in(b),
            reading_line: false, line_num: 1, selected_count: 0, match_count: 0, records: 0,
            match_work: 0, before_offs: KVec::new_in(b), before_head: 0, before_first_ln: 0,
            data_pos: 0, cur_line_start: 0,
            after_left: 0, last_printed: 0, stop_after_ctx: false,
            window_active: false, window_pat: 0,
            window_search: PikeSearch::new(0, 0, b)?, window_line: 0, only_match: None,
        })
    }

    fn finish_input(&mut self, ctx: &CmdCtx<'_>, name: &[u8], selected: u64, count: u64, idx: usize) -> Result<(), Fail> {
        match self.opts.output {
            OutputMode::FilesNoMatch if selected == 0 => { self.out_buf.try_append(name)?; self.append_out(ctx, b"\n")?; }
            OutputMode::Count => {
                if self.show_filename(name) { self.out_buf.try_append(name)?; self.out_buf.try_append(b":")?; }
                let mut num = [0u8; 20];
                self.out_buf.try_append(support::fmt_u64(count, &mut num))?;
                self.append_out(ctx, b"\n")?;
            }
            _ => {}
        }
        self.phase = self.next_phase(idx + 1);
        Ok(())
    }

    /// After one input, the recursive walk yields the next file; otherwise the operand list
    /// advances. `idx` is only meaningful for the operand list.
    fn next_phase(&self, idx: usize) -> Phase {
        if self.walking { Phase::Walk } else { Phase::NextInput { idx } }
    }

    fn walk_count(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        self.walk_entries_left = self.walk_entries_left.checked_sub(1)
            .ok_or(MemError::Limit(id_of_index(I_TRAVERSAL_ENTRIES)))?;
        if self.walk_read_stk.len() as u64 > ctx.limits().vals[I_TRAVERSAL_DEPTH] {
            return Err(MemError::Limit(id_of_index(I_TRAVERSAL_DEPTH)).into());
        }
        Ok(())
    }

    fn walk_read_cur(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        self.count_walk_file(ctx)?;
        let b = ctx.live_budget().clone();
        let display = core::mem::replace(&mut self.walk_cur_display, KBytes::new_in(&b));
        let read = core::mem::replace(&mut self.walk_cur_read, KBytes::new_in(&b));
        ctx.charge_work((read.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
        self.phase = Phase::ReadInput { idx: 0, name: display, vfs: VfsAccess::read_all(ctx, &read, u64::MAX)? };
        Ok(())
    }

    #[inline(never)]
    fn walk_poll(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        let b = ctx.live_budget().clone();
        loop {
            if let Some(mut io) = self.walk_pending.take() {
                match io.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => { self.walk_pending = Some(io); return Ok(Some(poll)); }
                    VfsPoll::Ready(reply) => {
                        let st = self.walk_stage;
                        self.walk_stage = 4;
                        match (st, reply) {
                            (1, Ok(VfsReply::Info(info))) => {
                                self.walk_cur_literal = info.kind;
                                self.walk_cur_linked = info.kind == Kind::Symlink;
                                self.walk_pending = Some(VfsAccess::stat(ctx, &self.walk_cur_read, true)?);
                                self.walk_stage = 2;
                            }
                            (2, Ok(VfsReply::Info(info))) => {
                                let name = self.walk_cur_display.rsplit(|&c| c == b'/').next().unwrap_or(b"");
                                let hidden = !self.walk_cur_explicit && name.starts_with(b".");
                                let disc_link = !self.walk_cur_explicit && self.walk_cur_literal == Kind::Symlink;
                                match info.kind {
                                    Kind::Dir if !hidden && accept_file(ctx, name, &[], self.exclude_dirs.as_slice(), None)? => {
                                        self.glob_tick(ctx)?;
                                        self.walk_pending = Some(VfsAccess::read_dir(ctx, &self.walk_cur_read, false)?);
                                        self.walk_stage = 3;
                                    }
                                    Kind::File if !disc_link && !hidden && accept_file(ctx, name, self.includes.as_slice(), self.excludes.as_slice(), None)? => {
                                        self.walk_read_cur(ctx)?;
                                        return Ok(None);
                                    }
                                    _ => {}
                                }
                            }
                            (3, Ok(VfsReply::Entries(entries))) => {
                                self.push_frame(entries, &b)?;
                            }
                            _ => {}
                        }
                        continue;
                    }
                }
            }
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            match self.walk_stage {
                0 => {
                    let (display, read) = {
                        let Some(op) = self.operands.get(self.walk_root) else {
                            self.walking = false; self.phase = self.done_phase(); return Ok(None);
                        };
                        let raw = op.as_slice();
                        if raw.is_empty() || raw.contains(&0) { self.walk_root += 1; continue; }
                        if raw == b"-" && self.op_tag(self.walk_root) == TYPED { (None, KBytes::new_in(&b)) }
                        else {
                            let r = ctx.vfs().resolve(ctx.cwd(), raw).map_err(|_| MemError::Ceiling)?;
                            (Some(bytes_in(raw, &b)?), bytes_in(&r, &b)?)
                        }
                    };
                    self.walk_root += 1;
                    let Some(display) = display else {
                        if !self.ensure_stdin(ctx)? { self.walk_root -= 1; return Ok(Some(CmdPoll::Yield)); }
                        self.walk_count(ctx)?;
                        // Standard input adds to the total only past the selected paths, as on
                        // the reference.
                        if self.stdin_credit > 0 { self.stdin_credit -= 1; } else { self.count_walk_file(ctx)?; }
                        ctx.charge_work(2)?;
                        self.stdin_used_by_operand = true;
                        let data = self.stdin_cache.take().unwrap_or_else(|| KChunks::new_in(&b));
                        self.phase = Phase::Scan(self.start_scan(ctx, 0, bytes_in(b"(standard input)", &b)?, data)?);
                        return Ok(None);
                    };
                    self.walk_count(ctx)?;
                    // The listing that selected a single-level path already charged it.
                    if self.op_tag(self.walk_root - 1) != LISTED { self.glob_tick(ctx)?; }
                    ctx.charge_work(1 + (display.len() + read.len()) as u64)?;
                    self.walk_cur_display = display; self.walk_cur_read = read;
                    self.walk_cur_explicit = true; self.walk_cur_linked = false; self.walk_cur_literal = Kind::File;
                    self.walk_pending = Some(VfsAccess::stat(ctx, &self.walk_cur_read, false)?);
                    self.walk_stage = 1;
                }
                4 => {
                    if self.walk_meta.is_empty() { self.walk_stage = 0; continue; }
                    match self.heap_min()? { 0 => return Ok(Some(CmdPoll::Yield)), 1 => continue, _ => {} }
                    let linked_p = self.walk_meta.last().is_some_and(|&v| v != 0);
                    let (Some(name), Some(ktag)) = (self.walk_names.pop(), self.walk_kinds.pop()) else { return Err(Fail::Work); };
                    self.walk_count(ctx)?;
                    self.glob_tick(ctx)?;
                    let (rp, dp) = (self.walk_read_stk.last().ok_or(Fail::Work)?, self.walk_disp_stk.last().ok_or(Fail::Work)?);
                    let (read, display) = (join_path(rp, &name, false, &b)?, join_path(dp, &name, true, &b)?);
                    ctx.charge_work((read.len() + display.len()) as u64)?;
                    let kind = u8_to_kind(ktag);
                    if linked_p && kind != Kind::File { continue; }
                    self.walk_cur_read = read; self.walk_cur_display = display;
                    self.walk_cur_explicit = false; self.walk_cur_literal = kind; self.walk_cur_linked = linked_p || kind == Kind::Symlink;
                    if kind == Kind::File {
                        let bn = name.as_slice();
                        if bn.starts_with(b".") || !accept_file(ctx, bn, self.includes.as_slice(), self.excludes.as_slice(), None)? { continue; }
                        self.walk_read_cur(ctx)?;
                        return Ok(None);
                    }
                    self.walk_pending = Some(VfsAccess::stat(ctx, &self.walk_cur_read, true)?);
                    self.walk_stage = 2;
                }
                _ => return Err(Fail::Work),
            }
        }
    }

    /// Quoted file-pattern expansion. Reuses the walk scratch stacks (`walk_pending`,
    /// `walk_stage`, `walk_root`, names/kinds/meta frames) because expansion completes
    /// before the recursive walk starts. Stages: 0 classify, 1/6 single-level listing
    /// and scan, 5/2 `**` listing issue and reply, 3 `**` scan, 4 symlink stat. Both scans take
    /// one heap step per turn of the poll loop, so a wide directory yields like the walk does.
    #[inline(never)]
    fn exp_reply(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>, b: &Budget) -> Result<(), Fail> {
        match (self.walk_stage, reply) {
            (1, Ok(VfsReply::Entries(entries))) => {
                self.push_frame(entries, b)?;
                self.walk_stage = 6;
            }
            (1, _) => { self.walk_root += 1; self.walk_stage = 0; }
            (2, Ok(VfsReply::Entries(entries))) => {
                // A directory that `**` could list costs a second operation.
                self.glob_tick(ctx)?;
                self.push_frame(entries, b)?;
                self.walk_stage = 3;
            }
            (2, _) => {
                if self.walk_meta.is_empty() { self.walk_root += 1; self.walk_stage = 0; }
                else { self.walk_stage = 3; }
            }
            (4, Ok(VfsReply::Info(info))) => {
                if info.kind == Kind::Dir {
                    self.walk_stage = 5;
                } else {
                    if info.kind == Kind::File {
                        let disp = bytes_in(self.walk_cur_display.as_slice(), b)?;
                        let bn = bytes_in(disp.as_slice().rsplit(|&c| c == b'/').next().unwrap_or(b""), b)?;
                        let suf = one_pat(self.exp_pattern(b)?, b)?;
                        if accept_file(ctx, bn.as_slice(), suf.as_slice(), &[], None)? {
                            self.exp_push(ctx, disp, WALKED)?;
                        }
                    }
                    self.walk_stage = 3;
                }
            }
            (4, _) => { self.walk_stage = 3; }
            _ => return Err(Fail::Work),
        }
        Ok(())
    }

    /// Takes the next entry of the top expansion frame in name order, or one sort step.
    #[inline(never)]
    fn exp_scan(&mut self, ctx: &mut CmdCtx<'_>, b: &Budget) -> Result<(), Fail> {
        match self.heap_min()? {
            0 => return Ok(()),
            1 => {
                if self.walk_meta.is_empty() { self.walk_root += 1; self.walk_stage = 0; }
                return Ok(());
            }
            _ => {}
        }
        let (Some(name), Some(ktag)) = (self.walk_names.pop(), self.walk_kinds.pop()) else { return Err(Fail::Work); };
        self.glob_tick(ctx)?;
        let kind = u8_to_kind(ktag);
        let select = self.walk_stage == 6 || kind == Kind::File;
        if select && !accept_file(ctx, &name, one_pat(self.exp_pattern(b)?, b)?.as_slice(), &[], None)? { return Ok(()); }
        let disp = join_disp(self.walk_disp_stk.last().ok_or(Fail::Work)?, &name, b)?;
        if select { return self.exp_push(ctx, disp, if self.walk_stage == 6 { LISTED } else { WALKED }); }
        self.walk_cur_read = join_path(self.walk_read_stk.last().ok_or(Fail::Work)?, &name, false, b)?;
        self.walk_cur_display = disp;
        self.walk_stage = 5;
        if kind == Kind::Symlink {
            self.walk_pending = Some(VfsAccess::stat(ctx, &self.walk_cur_read, true)?);
            self.walk_stage = 4;
        }
        Ok(())
    }

    #[inline(never)]
    fn expand_poll(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        let b = ctx.live_budget().clone();
        loop {
            if let Some(mut io) = self.walk_pending.take() {
                match io.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => { self.walk_pending = Some(io); return Ok(Some(poll)); }
                    VfsPoll::Ready(reply) => {
                        self.exp_reply(ctx, reply, &b)?;
                        continue;
                    }
                }
            }
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            match self.walk_stage {
                0 => {
                    let op = match self.operands.get(self.walk_root) {
                        Some(o) => bytes_in(o.as_slice(), &b)?,
                        None => { self.phase = Phase::AfterExpand; return Ok(None); }
                    };
                    if !glob_meta(op.as_slice()) {
                        self.exp_push(ctx, op, TYPED)?;
                        self.walk_root += 1;
                        continue;
                    }
                    if let Some(pos) = find_bytes(op.as_slice(), 0, b"**") {
                        let base = op.as_slice().get(..pos).unwrap_or(b"");
                        self.walk_cur_read = bytes_in(if base.is_empty() { b".".as_slice() } else { base }, &b)?;
                        // The paths below `./` are shown relative, as they are for `.`.
                        self.walk_cur_display = bytes_in(if base == b"./" { b"".as_slice() } else { base }, &b)?;
                        self.walk_stage = 5;
                        continue;
                    }
                    self.glob_tick(ctx)?;
                    let cut = op.as_slice().iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
                    self.walk_cur_display = bytes_in(op.as_slice().get(..cut).unwrap_or(b""), &b)?;
                    let dir = if cut == 0 { b".".as_slice() } else { self.walk_cur_display.as_slice() };
                    self.walk_pending = Some(VfsAccess::read_dir(ctx, dir, false)?);
                    self.walk_stage = 1;
                }
                5 => {
                    self.glob_tick(ctx)?;
                    self.walk_pending = Some(VfsAccess::read_dir(ctx, &self.walk_cur_read, false)?);
                    self.walk_stage = 2;
                }
                3 | 6 => self.exp_scan(ctx, &b)?,
                _ => return Err(Fail::Work),
            }
        }
    }

    fn done_phase(&self) -> Phase {
        let exit_code = if self.had_error { 2 } else if self.any_selected { 0 } else { 1 };
        Phase::Flush { out_charged: false, err_pos: 0, exit_code }
    }

    fn maybe_stop_input(&mut self, scan: &mut InputScan) {
        if matches!(self.opts.output, OutputMode::Lines) && self.opts.max_count.is_some_and(|m| scan.selected_count >= m) {
            if scan.after_left > 0 { scan.stop_after_ctx = true; }
            else { self.phase = self.next_phase(scan.idx + 1); }
        }
    }
}

impl CmdFrame for GrepFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let b = ctx.live_budget().clone();
        loop {
            if outcome.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
            match core::mem::replace(&mut self.phase, Phase::Compile) {
                Phase::LoadPatternFile { pf_idx, vfs } => {
                    let Some(pf_name) = self.pattern_files.get(pf_idx) else { self.phase = Phase::Compile; continue; };
                    let next_phase = if pf_idx + 1 < self.pattern_files.len() {
                        Phase::LoadPatternFile { pf_idx: pf_idx + 1, vfs: None }
                    } else { Phase::Compile };
                    if pf_name.as_slice() == b"-" {
                        if !self.stdin_used_by_pfile {
                            if !self.ensure_stdin(ctx)? {
                                self.phase = Phase::LoadPatternFile { pf_idx, vfs: None };
                                return Ok(CmdPoll::Yield);
                            }
                            self.stdin_used_by_pfile = true;
                            if let Some(cache) = self.stdin_cache.take() {
                                let res = self.add_patterns_from_chunks(ctx, &cache);
                                self.stdin_cache = Some(cache);
                                res?;
                            }
                        }
                        self.phase = next_phase;
                        continue;
                    }
                    let mut access = match vfs {
                        Some(v) => v,
                        None => {
                            let path = pf_name.as_slice();
                            if path.is_empty() || path.contains(&0) {
                                return diag_usage(ctx, &[path, b": No such file or directory"], 2);
                            }
                            ctx.charge_work((path.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                            VfsAccess::read_all(ctx, path, u64::MAX)?
                        }
                    };
                    match access.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(poll) => { self.phase = Phase::LoadPatternFile { pf_idx, vfs: Some(access) }; return Ok(poll); }
                        VfsPoll::Ready(Ok(VfsReply::Bytes(chunks))) => {
                            ctx.charge_work(chunks.len().div_ceil(BYTE_CHUNK as u64))?;
                            self.add_patterns_from_chunks(ctx, &chunks)?;
                            self.phase = next_phase;
                        }
                        VfsPoll::Ready(Err(Code::NoSpace)) => return Err(Fail::Mem(MemError::Ceiling)),
                        VfsPoll::Ready(res) => {
                            let path = self.pattern_files.get(pf_idx).map_or(b"".as_slice(), KBytes::as_slice);
                            let msg = if matches!(res, Err(Code::IsDirectory)) { b": Is a directory".as_slice() } else { b": No such file or directory".as_slice() };
                            return diag_usage(ctx, &[path, msg], 2);
                        }
                    }
                }
                Phase::Compile => {
                    if self.patterns.is_empty() && !self.opts.invert_match && !matches!(self.opts.output, OutputMode::FilesNoMatch) {
                        return Ok(CmdPoll::Done(1));
                    }
                    if self.opts.mode == Mode::Perl && self.patterns.len() > 1 {
                        let first = self.patterns.first().map_or(b"".as_slice(), KBytes::as_slice);
                        if self.patterns.as_slice().iter().any(|p| p.as_slice() != first) {
                            return support::usage_error(ctx, "grep", b"the -P option only supports a single pattern", 2);
                        }
                        self.patterns.truncate(1);
                    }
                    let flags = RegexFlags {
                        ignore_case: self.opts.ignore_case, whole_word: self.opts.whole_word,
                        line_regexp: self.opts.line_regexp, ..Default::default()
                    };
                    let allow_pf = !self.operands.is_empty() && !self.opts.invert_match && !self.opts.line_regexp;
                    match Matcher::compile(self.patterns.as_slice(), self.opts.mode, flags, allow_pf, !self.opts.only_matching, &b)? {
                        Ok(m) => self.matcher = m,
                        Err(bad) => return diag_usage(ctx, &[b"invalid regular expression: ", &bad], 2),
                    }
                    self.glob_cap = limits::index_of("maxGlobOperations")
                        .and_then(|i| ctx.limits().vals.get(i).copied()).unwrap_or(u64::MAX);
                    if self.operands.as_slice().iter().any(|op| glob_meta(op.as_slice())) {
                        self.expanded = true;
                        self.walk_stage = 0;
                        self.walk_root = 0;
                        self.phase = Phase::Expand;
                    } else {
                        self.phase = Phase::AfterExpand;
                    }
                }
                Phase::Expand => {
                    if let Some(poll) = self.expand_poll(ctx, outcome.take())? {
                        self.phase = Phase::Expand;
                        return Ok(poll);
                    }
                }
                Phase::AfterExpand => {
                    let had_operands = !self.operands.is_empty();
                    let max_arr = self.max_array(ctx);
                    if self.expanded {
                        self.operands = core::mem::replace(&mut self.exp_out, KVec::new_in(&b));
                    } else if self.operands.len() as u64 > max_arr {
                        return Err(support::limit(ctx, "grep", "array element", max_arr, false, "maxArrayElements"));
                    }
                    if self.opts.recursive && !self.operands.is_empty() {
                        self.walking = true;
                        self.walk_stage = 0;
                        self.walk_root = 0;
                        self.walk_entries_left = ctx.limits().vals[I_TRAVERSAL_ENTRIES];
                        self.phase = Phase::Walk;
                        continue;
                    }
                    if self.operands.is_empty() && had_operands {
                        self.phase = self.done_phase();
                        continue;
                    }
                    self.phase = Phase::NextInput { idx: 0 };
                }
                Phase::Walk => {
                    if let Some(poll) = self.walk_poll(ctx, outcome.take())? {
                        self.phase = Phase::Walk;
                        return Ok(poll);
                    }
                }
                Phase::NextInput { idx } => {
                    let is_default = self.operands.is_empty();
                    if is_default && idx > 0 { self.phase = self.done_phase(); continue; }
                    let op_bytes = if is_default { b"-".as_slice() } else {
                        let Some(op) = self.operands.get(idx) else { self.phase = self.done_phase(); continue; };
                        op.as_slice()
                    };
                    // A file named `-` that a pattern selected is not standard input.
                    if op_bytes == b"-" && self.op_tag(idx) == TYPED {
                        let used = if is_default { self.stdin_used_by_pfile } else { self.stdin_used_by_operand };
                        let data = if used { KChunks::new_in(&b) } else {
                            if !self.ensure_stdin(ctx)? { self.phase = Phase::NextInput { idx }; return Ok(CmdPoll::Yield); }
                            if !is_default { self.stdin_used_by_operand = true; }
                            self.stdin_cache.take().unwrap_or_else(|| KChunks::new_in(&b))
                        };
                        let scan = self.start_scan(ctx, idx, bytes_in(b"(standard input)", &b)?, data)?;
                        self.phase = Phase::Scan(scan);
                        continue;
                    }
                    if !self.includes.is_empty() || !self.excludes.is_empty() {
                        let base = op_bytes.rsplit(|&c| c == b'/').next().unwrap_or(b"");
                        let mut err = KBytes::new_in(&b);
                        let ok = accept_file(ctx, base, self.includes.as_slice(), self.excludes.as_slice(), Some(&mut err))?;
                        if !err.is_empty() { return diag_usage(ctx, &[&err], 1); }
                        if !ok { self.phase = Phase::NextInput { idx: idx + 1 }; continue; }
                    }
                    if op_bytes.is_empty() || op_bytes.contains(&0) {
                        self.had_error = true;
                        if !matches!(self.opts.output, OutputMode::Quiet) {
                            push_diag(&mut self.err_buf, &[op_bytes, b": No such file or directory"])?;
                        }
                        self.phase = Phase::NextInput { idx: idx + 1 };
                        continue;
                    }
                    let name = bytes_in(op_bytes, &b)?;
                    ctx.charge_work((name.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                    let vfs = VfsAccess::read_all(ctx, &name, u64::MAX)?;
                    self.phase = Phase::ReadInput { idx, name, vfs };
                }
                Phase::ReadInput { idx, name, mut vfs } => {
                    match vfs.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(poll) => { self.phase = Phase::ReadInput { idx, name, vfs }; return Ok(poll); }
                        VfsPoll::Ready(Ok(VfsReply::Bytes(chunks))) => {
                            ctx.charge_work(chunks.len().div_ceil(BYTE_CHUNK as u64))?;
                            let scan = self.start_scan(ctx, idx, name, chunks)?;
                            self.phase = Phase::Scan(scan);
                        }
                        VfsPoll::Ready(Err(Code::NoSpace)) => return Err(Fail::Mem(MemError::Ceiling)),
                        VfsPoll::Ready(res) => {
                            let is_dir = matches!(res, Err(Code::IsDirectory));
                            // In recursive mode a file that cannot be read is silent, as the
                            // oracle skips unreadable entries without a diagnostic or status.
                            let recursive = self.walking;
                            if !is_dir && !recursive { self.had_error = true; }
                            if !recursive && !matches!(self.opts.output, OutputMode::Quiet) {
                                let msg = if is_dir { b": Is a directory".as_slice() } else { b": No such file or directory".as_slice() };
                                push_diag(&mut self.err_buf, &[&name, msg])?;
                            }
                            self.phase = self.next_phase(idx + 1);
                        }
                    }
                }
                Phase::Scan(mut scan) => {
                    if let Some(poll) = self.step_scan(ctx, &mut scan, &b)? {
                        self.phase = Phase::Scan(scan);
                        return Ok(poll);
                    }
                    if matches!(self.phase, Phase::Compile) { self.phase = Phase::Scan(scan); }
                }
                Phase::Flush { mut out_charged, mut err_pos, exit_code } => {
                    if !out_charged {
                        if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
                        ctx.charge_work(self.out_buf.len().div_ceil(BYTE_CHUNK as u64))?;
                        out_charged = true;
                    }
                    let mut buf = [0u8; BYTE_CHUNK];
                    while !self.out_buf.is_empty() {
                        if ctx.should_yield() { self.phase = Phase::Flush { out_charged, err_pos, exit_code }; return Ok(CmdPoll::Yield); }
                        let n = self.out_buf.read_at(0, &mut buf);
                        if n == 0 { break; }
                        self.out_buf.drain_front(n, |_| {});
                        if let Some(s) = buf.get(..n) { ctx.stdout(s)?; }
                    }
                    while err_pos < self.err_buf.len() {
                        if ctx.should_yield() { self.phase = Phase::Flush { out_charged, err_pos, exit_code }; return Ok(CmdPoll::Yield); }
                        let end = (err_pos + BYTE_CHUNK).min(self.err_buf.len());
                        if let Some(s) = self.err_buf.get(err_pos..end) { ctx.stderr(s)?; }
                        err_pos = end;
                    }
                    return Ok(CmdPoll::Done(exit_code));
                }
            }
        }
    }
}

impl GrepFrame {
    fn step_scan(&mut self, ctx: &mut CmdCtx<'_>, scan: &mut InputScan, b: &Budget) -> Result<Option<CmdPoll>, Fail> {
        let (max_arr, work_cap) = (self.max_array(ctx), self.work_cap(ctx));
        match &mut scan.stage {
            ScanStage::Prefilter { chunk_idx, offset, tail } => {
                let (overlap, icase) = (self.matcher.prefilter_overlap, self.opts.ignore_case);
                let Some(needles) = self.matcher.prefilter.as_deref() else {
                    scan.stage = ScanStage::CountNewlines { chunk_idx: 0, offset: 0, newlines: 0 };
                    return Ok(None);
                };
                if let Some(chunk) = scan.data.chunks().nth(*chunk_idx) {
                    if *offset == 0 && !tail.is_empty() && overlap > 0 {
                        let take = chunk.len().min(overlap);
                        let mut bridge = KBytes::with_capacity_in(tail.len() + take, b)?;
                        bridge.try_extend_from_slice(tail)?;
                        if let Some(h) = chunk.get(..take) { bridge.try_extend_from_slice(h)?; }
                        if slice_has_any_needle(&bridge, needles, icase) {
                            scan.stage = ScanStage::CountNewlines { chunk_idx: 0, offset: 0, newlines: 0 };
                            return Ok(None);
                        }
                    }
                    let (start, end) = ((*offset).saturating_sub(overlap), (*offset + SCAN_STEP).min(chunk.len()));
                    if chunk.get(start..end).is_some_and(|w| slice_has_any_needle(w, needles, icase)) {
                        scan.stage = ScanStage::CountNewlines { chunk_idx: 0, offset: 0, newlines: 0 };
                        return Ok(None);
                    }
                    if end >= chunk.len() {
                        tail.clear();
                        if overlap > 0 {
                            if let Some(t) = chunk.get(chunk.len().saturating_sub(overlap)..) { tail.try_extend_from_slice(t)?; }
                        }
                        *chunk_idx += 1; *offset = 0;
                    } else { *offset = end; }
                    return Ok(None);
                }
                self.finish_input(ctx, &scan.name, 0, 0, scan.idx)?;
                return Ok(None);
            }
            ScanStage::CountNewlines { chunk_idx, offset, newlines } => {
                if let Some(chunk) = scan.data.chunks().nth(*chunk_idx) {
                    let end = (*offset + SCAN_STEP).min(chunk.len());
                    if let Some(s) = chunk.get(*offset..end) {
                        for &c in s {
                            if c == b'\n' {
                                *newlines += 1;
                                if *newlines >= max_arr {
                                    return Err(support::limit(ctx, "search", "line", max_arr, false, "maxArrayElements"));
                                }
                            }
                        }
                    }
                    if end >= chunk.len() { *chunk_idx += 1; *offset = 0; } else { *offset = end; }
                    return Ok(None);
                }
                InputScan::bump_work(&mut scan.match_work, ctx, scan.data.len().div_ceil(1024), work_cap)?;
                scan.stage = ScanStage::Lines;
                return Ok(None);
            }
            ScanStage::Lines => {}
        }

        if scan.window_active {
            let mut charge = |u| ctx.fiber.charge_work(u).map_err(|_| ());
            let res = self.matcher.regexes.as_mut_slice().get_mut(scan.window_pat)
                .map_or(Ok(Some(false)), |re| re.is_match_window(&scan.line_buf, &mut scan.window_search, BYTE_CHUNK, b, &mut charge))
                .map_err(map_match_err)?;
            return match res {
                None => Ok(None),
                Some(true) => {
                    scan.window_active = false;
                    self.on_line_matched(ctx, scan, scan.window_line, true, max_arr, b)
                }
                Some(false) => {
                    if let Some(re) = self.matcher.regexes.as_slice().get(scan.window_pat + 1) {
                        scan.window_pat += 1;
                        scan.window_search = re.start_match(b)?;
                        Ok(None)
                    } else {
                        scan.window_active = false;
                        self.on_line_matched(ctx, scan, scan.window_line, false, max_arr, b)
                    }
                }
            };
        }

        if let Some(om) = scan.only_match.take() {
            return self.step_only_matching(ctx, scan, om, max_arr, work_cap, b);
        }

        if !scan.reading_line { scan.line_buf.clear(); scan.cur_line_start = scan.data_pos; }
        let line_num = scan.line_num;
        let (mut borrowed, mut has_line) = (None, scan.reading_line);
        while let Some(chunk) = scan.data.chunks().nth(scan.chunk_idx) {
            if scan.chunk_off >= chunk.len() { scan.chunk_idx += 1; scan.chunk_off = 0; continue; }
            let rem = chunk.get(scan.chunk_off..).unwrap_or(b"");
            if let Some(lit) = self.matcher.exact_ascii.as_deref().filter(|lit| {
                !scan.reading_line && scan.line_buf.is_empty() && !scan.stop_after_ctx
                    && !self.opts.only_matching && !self.opts.invert_match && !self.opts.ctx_active()
                    && self.opts.max_count.is_none() && matches!(self.opts.output, OutputMode::Count)
                    && self.matcher.regexes.len() == 1 && !lit.is_empty() && !lit.contains(&b'\n')
            }) {
                // The normal path handles the first line beyond the matching-work cap.
                let limit = work_cap.saturating_sub(scan.match_work);
                let (bytes, lines, matches) = count_exact_lines(ctx, rem, lit, limit)?;
                if lines > 0 {
                    InputScan::bump_work(&mut scan.match_work, ctx, lines, work_cap)?;
                    scan.chunk_off += bytes;
                    scan.data_pos += bytes;
                    scan.line_num += lines;
                    scan.selected_count += matches;
                    scan.match_count += matches;
                    self.any_selected |= matches != 0;
                    return Ok(None);
                }
            }
            if let Some(rel) = rem.iter().position(|&c| c == b'\n') {
                if !scan.reading_line && scan.line_buf.is_empty() {
                    borrowed = rem.get(..rel);
                } else if let Some(p) = rem.get(..rel) { scan.line_buf.try_extend_from_slice(p)?; }
                scan.chunk_off += rel + 1;
                scan.data_pos += rel + 1;
                if scan.chunk_off >= chunk.len() { scan.chunk_idx += 1; scan.chunk_off = 0; }
                scan.reading_line = false;
                has_line = true;
                break;
            }
            scan.line_buf.try_extend_from_slice(rem)?;
            scan.data_pos += rem.len();
            scan.chunk_idx += 1; scan.chunk_off = 0; has_line = true;
            if scan.data.chunks().nth(scan.chunk_idx).is_some() && ctx.should_yield() {
                scan.reading_line = true;
                return Ok(Some(CmdPoll::Yield));
            }
        }
        scan.reading_line = false;
        if !has_line {
            self.finish_input(ctx, &scan.name, scan.selected_count, scan.match_count, scan.idx)?;
            return Ok(None);
        }

        scan.line_num += 1;
        ctx.charge_work(1)?;
        InputScan::bump_work(&mut scan.match_work, ctx, 1, work_cap)?;

        if scan.stop_after_ctx {
            InputScan::materialize_line(&mut scan.line_buf, borrowed)?;
            self.on_line_unselected(ctx, scan, line_num, max_arr)?;
            if scan.after_left == 0 {
                self.finish_input(ctx, &scan.name, scan.selected_count, scan.match_count, scan.idx)?;
            }
            return Ok(None);
        }

        let only_mode = self.opts.only_matching && !self.opts.invert_match && matches!(self.opts.output, OutputMode::Lines | OutputMode::Count);
        let line_len = borrowed.map_or(scan.line_buf.len(), <[u8]>::len);
        if only_mode || (line_len > LONG_LINE && !self.matcher.regexes.is_empty()) {
            InputScan::materialize_line(&mut scan.line_buf, borrowed)?;
            if only_mode {
                return self.step_only_matching(ctx, scan, OnlyMatchState { pos: 0, matched_any: false, ctx_flushed: false, line_num }, max_arr, work_cap, b);
            }
            if let Some(re) = self.matcher.regexes.first() {
                scan.window_search = re.start_match(b)?;
                scan.window_pat = 0;
                scan.window_line = line_num;
                scan.window_active = true;
                return Ok(None);
            }
        }

        let matched = if self.matcher.regexes.is_empty() { false } else {
            let line = borrowed.unwrap_or(scan.line_buf.as_slice());
            let mut charge = |u| ctx.fiber.charge_work(u).map_err(|_| ());
            self.matcher.is_match_short(line, b, &mut charge).map_err(map_match_err)?
        };
        if matched ^ self.opts.invert_match {
            if matches!(self.opts.output, OutputMode::Lines) && !self.opts.only_matching {
                InputScan::materialize_line(&mut scan.line_buf, borrowed)?;
            }
            return self.on_line_matched(ctx, scan, line_num, matched, max_arr, b);
        }
        if self.opts.ctx_active() && (scan.after_left > 0 || self.opts.ctx_before.pos() > 0) {
            if scan.after_left > 0 { InputScan::materialize_line(&mut scan.line_buf, borrowed)?; }
            self.on_line_unselected(ctx, scan, line_num, max_arr)?;
        }
        Ok(None)
    }

    fn emit_before_ctx(&mut self, ctx: &CmdCtx<'_>, scan: &mut InputScan, line_num: u64, max_arr: u64, b: &Budget) -> Result<(), Fail> {
        if !self.opts.ctx_active() { return Ok(()); }
        if let Some(b_val) = self.opts.ctx_before.sep_val() {
            let lead_start = line_num.saturating_sub(b_val).max(1);
            if scan.last_printed > 0 && lead_start > scan.last_printed.saturating_add(1) {
                self.append_out(ctx, b"--\n")?;
            }
        }
        let len = scan.before_offs.len();
        if len > 0 {
            let (mut ln, mut buf, mut tmp) = (scan.before_first_ln, KBytes::new_in(b), [0u8; BYTE_CHUNK]);
            for k in 0..len {
                let idx = if scan.before_head + k < len { scan.before_head + k } else { scan.before_head + k - len };
                let s = scan.before_offs.get(idx).copied().unwrap_or(0);
                let next_s = if k + 1 < len {
                    let ni = if scan.before_head + k + 1 < len { scan.before_head + k + 1 } else { scan.before_head + k + 1 - len };
                    scan.before_offs.get(ni).copied().unwrap_or(scan.cur_line_start)
                } else {
                    scan.cur_line_start
                };
                let (mut pos, end) = (s as u64, next_s.saturating_sub(1) as u64);
                buf.clear();
                while pos < end {
                    let want = (end - pos).min(BYTE_CHUNK as u64) as usize;
                    let n = scan.data.read_at(pos, tmp.get_mut(..want).unwrap_or(&mut []));
                    if n == 0 { break; }
                    buf.try_extend_from_slice(tmp.get(..n).unwrap_or(&[]))?;
                    pos += n as u64;
                }
                scan.bump_record(ctx, max_arr)?;
                self.append_line(ctx, &scan.name, ln, &buf, b"-")?;
                ln += 1;
            }
            scan.before_offs.clear();
            scan.before_head = 0;
        }
        scan.last_printed = line_num;
        Ok(())
    }

    fn on_line_unselected(&mut self, ctx: &CmdCtx<'_>, scan: &mut InputScan, line_num: u64, max_arr: u64) -> Result<(), Fail> {
        if !self.opts.ctx_active() { return Ok(()); }
        if scan.after_left > 0 {
            scan.after_left -= 1;
            scan.last_printed = line_num;
            scan.bump_record(ctx, max_arr)?;
            return self.append_line(ctx, &scan.name, line_num, &scan.line_buf, b"-");
        }
        let bcap = self.opts.ctx_before.pos();
        if bcap > 0 {
            if scan.before_offs.len() < bcap {
                if scan.before_offs.is_empty() { scan.before_first_ln = line_num; scan.before_head = 0; }
                scan.before_offs.try_push(scan.cur_line_start)?;
            } else {
                if let Some(slot) = scan.before_offs.as_mut_slice().get_mut(scan.before_head) { *slot = scan.cur_line_start; }
                scan.before_head += 1;
                if scan.before_head >= bcap { scan.before_head = 0; }
                scan.before_first_ln += 1;
            }
        }
        Ok(())
    }

    fn on_line_matched(&mut self, ctx: &CmdCtx<'_>, scan: &mut InputScan, line_num: u64, matched: bool, max_arr: u64, b: &Budget) -> Result<Option<CmdPoll>, Fail> {
        if !(matched ^ self.opts.invert_match) {
            self.on_line_unselected(ctx, scan, line_num, max_arr)?;
            return Ok(None);
        }
        self.any_selected = true;
        scan.selected_count += 1;
        match self.opts.output {
            OutputMode::Quiet => return Ok(Some(CmdPoll::Done(0))),
            OutputMode::FilesMatch => {
                self.out_buf.try_append(&scan.name)?;
                self.append_out(ctx, b"\n")?;
                self.phase = self.next_phase(scan.idx + 1);
            }
            OutputMode::FilesNoMatch => self.phase = self.next_phase(scan.idx + 1),
            OutputMode::Count => scan.match_count += 1,
            OutputMode::Lines => {
                if !self.opts.only_matching {
                    self.emit_before_ctx(ctx, scan, line_num, max_arr, b)?;
                    scan.bump_record(ctx, max_arr)?;
                    self.append_line(ctx, &scan.name, line_num, &scan.line_buf, b":")?;
                    if self.opts.ctx_active() { scan.after_left = self.opts.ctx_after.pos() as u64; }
                }
                self.maybe_stop_input(scan);
            }
        }
        Ok(None)
    }

    fn step_only_matching(
        &mut self, ctx: &mut CmdCtx<'_>, scan: &mut InputScan, mut om: OnlyMatchState,
        max_arr: u64, work_cap: u64, b: &Budget,
    ) -> Result<Option<CmdPoll>, Fail> {
        let mut steps = 0usize;
        while om.pos <= scan.line_buf.len() {
            if steps > 0 && ctx.should_yield() { scan.only_match = Some(om); return Ok(Some(CmdPoll::Yield)); }
            steps += 1;
            let span = if self.matcher.regexes.is_empty() { None } else {
                let mut charge = |u| ctx.fiber.charge_work(u).map_err(|_| ());
                self.matcher.find_next_part(&scan.line_buf, om.pos, b, &mut charge).map_err(map_match_err)?
            };
            let Some(span) = span else { break };
            om.matched_any = true;
            InputScan::bump_work(&mut scan.match_work, ctx, 1, work_cap)?;
            if span.end > span.start {
                match self.opts.output {
                    OutputMode::Count => scan.match_count += 1,
                    OutputMode::Lines => {
                        if !om.ctx_flushed {
                            self.emit_before_ctx(ctx, scan, om.line_num, max_arr, b)?;
                            om.ctx_flushed = true;
                        }
                        scan.bump_record(ctx, max_arr)?;
                        self.append_line(ctx, &scan.name, om.line_num, scan.line_buf.get(span.start..span.end).unwrap_or(b""), b":")?;
                    }
                    _ => {}
                }
            }
            if span.end > om.pos { om.pos = span.end; }
            else if om.pos >= scan.line_buf.len() { break; }
            else { om.pos += decode_scalar(&scan.line_buf, om.pos).1; }
        }
        if om.matched_any {
            if self.opts.ctx_active() {
                if !om.ctx_flushed { self.emit_before_ctx(ctx, scan, om.line_num, max_arr, b)?; }
                scan.after_left = self.opts.ctx_after.pos() as u64;
            }
            self.any_selected = true;
            scan.selected_count += 1;
            self.maybe_stop_input(scan);
        } else {
            self.on_line_unselected(ctx, scan, om.line_num, max_arr)?;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fiber::{ExecResult, Fiber, HostReq, Opts, Status, Step};
    use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, HostKind, Op, Vfs};
    use crate::mem::{KRc, LimitId};
    use crate::shell::{Config, Shell, G_HOST_FS};

    const CEIL: u64 = 1 << 30;
    #[test]
    fn long_opts_sorted_and_complete() {
        assert!(LONG_OPTS.windows(2).all(|w| w[0].0 < w[1].0));
        for (name, slot) in [(b"--help".as_slice(), Some(0)), (b"--file".as_slice(), Some(1)), (b"--extended-regexp".as_slice(), Some(2)), (b"--fixed-strings".as_slice(), Some(3)), (b"--perl-regexp".as_slice(), Some(4)), (b"--ignore-case".as_slice(), Some(5)), (b"--invert-match".as_slice(), Some(6)), (b"--word-regexp".as_slice(), Some(7)), (b"--line-regexp".as_slice(), Some(8)), (b"--count".as_slice(), Some(9)), (b"--files-with-matches".as_slice(), Some(10)), (b"--files-without-match".as_slice(), Some(11)), (b"--line-number".as_slice(), Some(12)), (b"--no-filename".as_slice(), Some(13)), (b"--only-matching".as_slice(), Some(14)), (b"--quiet".as_slice(), Some(15)), (b"--silent".as_slice(), Some(15)), (b"--file=x".as_slice(), None), (b"--unknown".as_slice(), None)] {
            assert_eq!(long_slot(name), slot);
        }
    }
    fn budget() -> Budget { crate::mem::testing::reset(CEIL); Budget::root(LimitId::HEADROOM, u64::MAX).unwrap() }
    fn mk_args(b: &Budget, list: &[&[u8]]) -> KVec<KBytes> {
        let mut out = KVec::new_in(b);
        for s in list { out.try_push(bytes_in(s, b).unwrap()).unwrap(); }
        out
    }
    fn make_shell(files: &[(&[u8], &[u8])], overrides: &[(&str, u64)], host: Option<&[u8]>) -> KRc<Shell> {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = Vfs::create(8 << 20, LimitId(30)).unwrap();
        vfs.op(Op::Mkdir { path: b"/w", recursive: true, mode: None }).unwrap();
        for &(p, data) in files {
            vfs.op(Op::WriteFile { path: p, data, offset: Some(0), truncate: true, mode: None, mtime_ms: None }).unwrap();
        }
        let grants = if let Some(mp) = host { vfs.mount_host(mp, 1).unwrap(); G_HOST_FS } else { 0 };
        let vfs = KRc::try_new_in(vfs, &meta).ok().unwrap();
        let cfg = Config { profile: 1, overrides, grants, cwd: Some(b"/w"), ..Config::default() };
        KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap()
    }
    fn drain(f: &mut Fiber, stderr: bool) -> std::vec::Vec<u8> {
        let mut out = std::vec::Vec::new();
        f.drain_output(stderr, usize::MAX, |s| out.extend_from_slice(s));
        out
    }
    fn run(sh: &KRc<Shell>, script: &str, stdin: &[u8], fuel: u64) -> (ExecResult, std::vec::Vec<u8>, std::vec::Vec<u8>, usize) {
        let mut f = Fiber::spawn(sh.clone(), None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
        if !stdin.is_empty() { f.write_stdin(stdin, true).unwrap(); }
        let (mut out, mut err, mut yields) = (std::vec::Vec::new(), std::vec::Vec::new(), 0);
        let r = loop {
            match f.run(fuel) {
                Step::Done(r) => { out.extend_from_slice(&drain(&mut f, false)); err.extend_from_slice(&drain(&mut f, true)); break r; }
                Step::OutOfFuel => { yields += 1; out.extend_from_slice(&drain(&mut f, false)); err.extend_from_slice(&drain(&mut f, true)); }
                Step::Host { .. } => panic!("unexpected host"),
            }
        };
        (r, out, err, yields)
    }

    #[test]
    fn max_count_and_option_scan_rules() {
        for (s, w) in [(b"1".as_slice(), Some(1)), (b"1x", Some(1)), (b"+1", Some(1)), (b" \t2z", Some(2)),
            (b"0", None), (b"0x2", None), (b"-1", None), (b"x", None), (b"", None)] {
            assert_eq!(parse_max_count(s), w);
        }
        let sh = make_shell(&[(b"/w/a.txt", b"a+\nfoo\nFOO\nbar\n"), (b"/w/p.txt", b"foo\n")], &[], None);
        for (cmd, code, out, err) in [
            ("grep -in -ifp.txt -m2 --max-count=1 a.txt", 0, "2:foo\n", ""),
            ("grep -E -F 'a+' a.txt", 0, "a+\n", ""),
            ("fgrep -E 'a+' a.txt", 0, "a+\n", ""),
            ("grep -P -E 'fo+|bar' a.txt", 0, "foo\nbar\n", ""),
            ("grep -qlLc foo a.txt", 0, "", ""),
            ("grep -lLc foo a.txt", 0, "a.txt\n", ""),
            ("grep -Lc zzz a.txt", 1, "a.txt\n", ""),
            ("grep -- --help", 0, "--help\n", ""),
            ("grep", 2, "", "grep: missing pattern\n"),
            ("grep -e", 1, "", "grep: invalid option -- 'e'\n"),
            ("grep -m", 1, "", "grep: invalid option -- 'm'\n"),
            ("grep -m1x a", 1, "", "grep: invalid option -- 'm'\n"),
            ("grep -ie a", 1, "", "grep: invalid option -- 'e'\n"),
            ("grep -f", 2, "", "grep: option requires an argument -- 'f'\n"),
            ("grep --file", 2, "", "grep: option '--file' requires an argument\n"),
            ("grep --bogus a", 1, "", "grep: unrecognized option '--bogus'\n"),
            // `-r` is now accepted: the missing operand `a` is silent in recursive mode.
            ("grep -r a", 1, "", ""),
            // `-A 1` is accepted: `a` is the pattern and stdin is `--help\n`.
            ("grep -A 1 a", 1, "", ""),
            // Non-recursive `--include` is accepted but has no effect; `a` is the pattern and
            // the input is stdin.
            ("grep --include=*.txt a", 1, "", ""),
            ("grep -i --help", 0, HELP, ""),
        ] {
            let (r, o, e, _) = run(&sh, cmd, b"--help\n", 100_000);
            assert_eq!((r.exit, o.as_slice(), e.as_slice()), (code, out.as_bytes(), err.as_bytes()), "{cmd}");
        }
    }

    #[test]
    fn prefilter_and_divergences() {
        let b = budget();
        assert!(extract_prefilter(&mk_args(&b, &[b"foo"]), Mode::Fixed, &b).unwrap().is_some());
        assert!(extract_prefilter(&mk_args(&b, &[b""]), Mode::Fixed, &b).unwrap().is_none());
        assert_eq!(extract_prefilter(&mk_args(&b, &[b"^foo\\|bar$"]), Mode::Basic, &b).unwrap().unwrap().len(), 2);
        assert!(extract_prefilter(&mk_args(&b, &[b"[z]"]), Mode::Basic, &b).unwrap().is_none());
        assert!(extract_prefilter(&mk_args(&b, &[b"a\\Kb"]), Mode::Perl, &b).unwrap().is_none());
        assert!(slice_has_any_needle("été".as_bytes(), &mk_args(&b, &["ÉTÉ".as_bytes()]), true));

        let sh = make_shell(&[(b"/w/bin.txt", b"\xffa\n\xfeb\n")], &[], None);
        assert_eq!(run(&sh, "grep -o 'b*'", b"abbc\nxyz\n", 100_000).1, b"bb\n");
        assert_eq!(run(&sh, "grep -n -w -- -y", b"x-y\n -y\n-y z\nab\n\n", 100_000).1, b"2: -y\n3:-y z\n");
        assert_eq!(run(&sh, "grep -n -w ''", b"x-y\n -y\n-y z\nab\n\n", 100_000).1, b"2: -y\n3:-y z\n5:\n");
        assert_eq!(run(&sh, "grep a bin.txt", b"", 100_000).1, b"\xffa\n");
        assert_eq!(run(&sh, "grep -v a bin.txt", b"", 100_000).1, b"\xfeb\n");
    }

    #[test]
    fn each_s1_option_and_egrep_fgrep() {
        let sh = make_shell(&[
            (b"/w/a.txt", b"foo\nFOO\nbar\nfoo bar\nbaz qux\nfoo2\n"),
            (b"/w/b.txt", b"bar\nfoo\n"),
            (b"/w/p.txt", b"^bar\nqux$\n"),
        ], &[], None);
        for (cmd, want_exit, want_out) in [
            ("grep -E 'fo+2|qux' a.txt", 0, "baz qux\nfoo2\n"),
            ("grep -F 'foo bar' a.txt", 0, "foo bar\n"),
            ("grep -P 'fo+\\d' a.txt", 0, "foo2\n"),
            ("grep -i foo2 a.txt", 0, "foo2\n"),
            ("grep -v foo b.txt", 0, "bar\n"),
            ("grep -w foo a.txt", 0, "foo\nfoo bar\n"),
            ("grep -x foo a.txt", 0, "foo\n"),
            ("grep -c foo a.txt", 0, "3\n"),
            ("grep -l foo a.txt b.txt", 0, "a.txt\nb.txt\n"),
            ("grep -L qux a.txt b.txt", 0, "b.txt\n"),
            ("grep -n bar b.txt", 0, "1:bar\n"),
            ("grep -h bar a.txt b.txt", 0, "bar\nfoo bar\nbar\n"),
            ("grep -o 'o' b.txt", 0, "o\no\n"),
            ("grep -q foo a.txt", 0, ""),
            ("grep -m 1 foo a.txt", 0, "foo\n"),
            ("grep -e foo2 -e qux a.txt", 0, "baz qux\nfoo2\n"),
            ("grep -f p.txt a.txt", 0, "bar\nbaz qux\n"),
            ("egrep 'fo+2|qux' a.txt", 0, "baz qux\nfoo2\n"),
            ("fgrep '.' a.txt", 1, ""),
        ] {
            let (r, out, err, _) = run(&sh, cmd, b"", 100_000);
            assert_eq!((r.exit, out.as_slice(), err.as_slice()), (want_exit, want_out.as_bytes(), b"".as_slice()), "{cmd}");
        }
        let (r, out, err, _) = run(&sh, "grep --help", b"", 100_000);
        assert_eq!((r.exit, err.as_slice(), out.len()), (0, b"".as_slice(), 1687));
    }

    fn make_tree(dirs: &[&[u8]], files: &[(&[u8], &[u8])], links: &[(&[u8], &[u8])]) -> Result<KRc<Shell>, &'static str> {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "b")?;
        let vfs = Vfs::create(8 << 20, LimitId(30)).map_err(|_| "v")?;
        vfs.op(Op::Mkdir { path: b"/w", recursive: true, mode: None }).map_err(|_| "m")?;
        for d in dirs { vfs.op(Op::Mkdir { path: d, recursive: true, mode: None }).map_err(|_| "m")?; }
        for &(p, data) in files { vfs.op(Op::WriteFile { path: p, data, offset: Some(0), truncate: true, mode: None, mtime_ms: None }).map_err(|_| "w")?; }
        for &(source, target) in links { vfs.op(Op::Symlink { source, target }).map_err(|_| "s")?; }
        let vfs = KRc::try_new_in(vfs, &meta).map_err(|_| "r")?;
        let sh = Shell::create(vfs, &Config { profile: 1, cwd: Some(b"/w"), ..Config::default() }, CEIL).map_err(|_| "sh")?;
        KRc::try_new_in(sh, &meta).map_err(|_| "rs")
    }

    fn check_cases(sh: &KRc<Shell>, cases: &[(&str, &[u8], i32, &str, &str)]) -> Result<(), String> {
        for &(cmd, stdin, code, out, err) in cases {
            let (r, o, e, _) = run(sh, cmd, stdin, 100_000);
            if r.exit != code || o.as_slice() != out.as_bytes() || e.as_slice() != err.as_bytes() {
                return Err(format!("{cmd}: ({}, {:?}, {:?})", r.exit, String::from_utf8_lossy(&o), String::from_utf8_lossy(&e)));
            }
        }
        Ok(())
    }

    #[test]
    fn recursive_walk_and_symlinks() -> Result<(), String> {
        let sh = make_tree(
            &[b"/w/sub", b"/w/sub/deep", b"/w/.hidden"],
            &[(b"/w/a.txt", b"foo\n"), (b"/w/sub/c.txt", b"foo\n"), (b"/w/sub/deep/d.txt", b"foo\n"), (b"/w/.hidden/h.txt", b"foo\n"), (b"/w/bin.dat", b"foo\0bar\n")],
            &[(b"a.txt", b"/w/alink"), (b"sub", b"/w/dirlink"), (b"/nonexistent", b"/w/dang"), (b"/w", b"/w/loop")],
        )?;
        check_cases(&sh, &[
            ("grep -r foo .", b"", 0, "a.txt:foo\nbin.dat:foo\0bar\ndirlink/c.txt:foo\nloop/a.txt:foo\nloop/bin.dat:foo\0bar\nsub/c.txt:foo\nsub/deep/d.txt:foo\n", ""),
            ("grep -R foo sub/", b"", 0, "sub//c.txt:foo\nsub//deep/d.txt:foo\n", ""),
            ("grep --recursive -h foo sub", b"", 0, "foo\nfoo\n", ""),
            ("grep -r foo .hidden", b"", 0, ".hidden/h.txt:foo\n", ""),
            ("grep -r foo dirlink", b"", 0, "dirlink/c.txt:foo\n", ""),
            ("grep -r foo dirlink/deep", b"", 1, "", ""),
            ("grep -r foo alink", b"", 0, "alink:foo\n", ""),
            ("grep -r foo loop", b"", 0, "loop/a.txt:foo\nloop/bin.dat:foo\0bar\n", ""),
            ("grep -r foo dang", b"", 1, "", ""),
            ("grep -r foo ''", b"", 1, "", ""),
            ("grep -r foo - a.txt", b"foo\n", 0, "(standard input):foo\na.txt:foo\n", ""),
            ("grep -r foo -", b"foo\n", 0, "foo\n", ""),
            ("grep -r -L zzz -", b"foo\n", 1, "(standard input)\n", ""),
        ])
    }

    #[test]
    fn recursive_and_operand_filters() -> Result<(), String> {
        let sh = make_tree(
            &[b"/w/sub", b"/w/other"],
            &[(b"/w/a.txt", b"foo\n"), (b"/w/b.md", b"foo\n"), (b"/w/sub/c.txt", b"foo\n"), (b"/w/other/d.md", b"foo\n")],
            &[],
        )?;
        let e_br = "grep: Invalid regular expression: /^[$/: error parsing regexp: missing closing ]: `[$\x60\n";
        check_cases(&sh, &[
            ("grep -r --include=*.txt foo .", b"", 0, "a.txt:foo\nsub/c.txt:foo\n", ""),
            ("grep -r --exclude=*.txt foo .", b"", 0, "b.md:foo\nother/d.md:foo\n", ""),
            ("grep -r --exclude-dir=sub foo sub", b"", 1, "", ""),
            ("grep -r --exclude-dir=sub foo sub/", b"", 0, "sub//c.txt:foo\n", ""),
            ("grep -r --include=[ foo .", b"", 1, "", ""),
            ("grep -r --exclude=[ foo .", b"", 1, "", ""),
            ("grep -r --exclude=[] foo .", b"", 1, "", ""),
            ("grep -r --exclude=[a foo .", b"", 1, "", ""),
            ("grep -r --exclude=a[ foo .", b"", 1, "", ""),
            ("grep -r --exclude=\\\\ foo .", b"", 0, "a.txt:foo\nb.md:foo\nother/d.md:foo\nsub/c.txt:foo\n", ""),
            ("grep -r --exclude-dir=[ foo .", b"", 1, "", ""),
            ("grep -r --exclude-dir=\\\\ foo .", b"", 0, "a.txt:foo\nb.md:foo\nother/d.md:foo\nsub/c.txt:foo\n", ""),
            ("grep -r --include=[ --include=*.txt foo a.txt", b"", 1, "", ""),
            ("grep -r --include=*.txt --include=[ foo .", b"", 0, "a.txt:foo\nsub/c.txt:foo\n", ""),
            ("grep --include=*.txt foo a.txt b.md", b"", 0, "a.txt:foo\n", ""),
            ("grep --include=*.md foo a.txt b.md", b"", 0, "b.md:foo\n", ""),
            ("grep --exclude=*.txt foo a.txt b.md", b"", 0, "b.md:foo\n", ""),
            ("grep --exclude=* foo a.txt", b"", 1, "", ""),
            ("grep --exclude=a* foo a.txt b.md", b"", 0, "b.md:foo\n", ""),
            ("grep --include=[ foo", b"foo\n", 0, "foo\n", ""),
            ("grep --exclude-dir=[ foo a.txt", b"", 0, "foo\n", ""),
            ("grep --include=[ foo a.txt", b"", 1, "", e_br),
            ("grep --exclude=[ foo a.txt", b"", 1, "", e_br),
            ("grep --include=[z-a] foo a.txt", b"", 1, "", "grep: Invalid regular expression: /^[z-a]$/: error parsing regexp: invalid character class range: `z-a`\n"),
            ("grep --include=[[:bogus:]] foo a.txt", b"", 1, "", "grep: Invalid regular expression: /^[[:bogus:]]$/: error parsing regexp: invalid character class range: `[:bogus:]`\n"),
        ])
    }

    #[test]
    fn empty_and_nul_paths_rejected_before_vfs() {
        let sh = make_shell(&[], &[], Some(b"/m"));
        for s in ["grep foo ''", "grep -f '' /m/x", "grep foo $'a\\0b'", "grep -f $'a\\0b' /m/x"] {
            let mut f = Fiber::spawn(sh.clone(), None, &Opts { script: s.as_bytes(), cwd: Some(b"/m"), ..Opts::default() }).unwrap();
            loop {
                match f.run(100_000) {
                    Step::Done(r) => { assert_eq!(r.exit, 2, "{s}"); break; }
                    Step::OutOfFuel => {}
                    Step::Host { .. } => panic!("reached VfsAccess: {s}"),
                }
            }
        }
    }

    struct DataReply<'a>(&'a [u8]);
    impl<'a> BatchList<'a, BatchResult<'a>> for DataReply<'a> {
        fn len(&self) -> usize { 1 }
        fn at(&'a self, i: usize) -> Option<BatchResult<'a>> { (i == 0).then_some(Ok(BatchOk::Data(self.0))) }
    }

    #[test]
    fn resumption_fuel_and_pending_vfs_and_limits() {
        let mut big = std::vec::Vec::new();
        for i in 0..1100 {
            big.extend_from_slice(if i % 64 == 0 { b"needle_0123456789_0123456789_0123456789_0123456789_01234567890\n" }
                else { b"normal_0123456789_0123456789_0123456789_0123456789_01234567890\n" });
        }
        assert!(big.len() > 65_536);
        let sh = make_shell(&[(b"/w/a", &big), (b"/w/b", b"needle\nother\n")], &[], None);
        for (cmd, count) in [("grep -n needle a b", None), ("grep -c needle a b", Some(b"a:18\nb:1\n".as_slice()))] {
            let (r1, o1, e1, _) = run(&sh, cmd, b"", 1_000_000);
            let (r2, o2, e2, yields) = run(&sh, cmd, b"", 1);
            assert!(yields > 10 && count.is_none_or(|expected| o1 == expected)
                && (r1.exit, o1, e1) == (r2.exit, o2, e2));
        }

        let sh_h = make_shell(&[], &[], Some(b"/m"));
        let mut f = Fiber::spawn(sh_h, None, &Opts { script: b"grep -n -f /m/p /m/a /m/b", ..Opts::default() }).unwrap();
        let (mut calls, mut step) = (0usize, f.run(100_000));
        let rh = loop {
            match step {
                Step::Done(r) => break r,
                Step::OutOfFuel => step = f.run(100_000),
                Step::Host { epoch, req } => {
                    calls += 1;
                    let data: &[u8] = match req {
                        HostReq::FsBatch { ops, .. } => match ops.as_slice() {
                            [BatchOp::ReadFile { path, .. }] => match path.as_slice() {
                                b"/p" => b"foo\n", b"/a" => b"foo\nbar\n", b"/b" => b"baz\nfoo\n", _ => panic!(),
                            },
                            _ => panic!(),
                        },
                        _ => panic!(),
                    };
                    step = f.resume(epoch, Outcome::Fs(&DataReply(data))).unwrap();
                }
            }
        };
        assert_eq!((calls, rh.exit, drain(&mut f, false)), (3, 0, b"/m/a:1:foo\n/m/b:2:foo\n".to_vec()));

        let small_big = b"ab ab\n".repeat(40);
        let sh_l = make_shell(&[(b"/w/big.txt", &small_big), (b"/w/a.txt", b"foo\n")], &[("maxArrayElements", 12)], None);
        let (r, o, e, _) = run(&sh_l, "echo before; grep ab big.txt; echo after", b"", 100_000);
        assert_eq!((r.exit, r.status, r.limit_name.as_deref(), o.as_slice(), e.as_slice()),
            (126, Status::LimitExceeded, Some("maxArrayElements"), b"before\n".as_slice(), b"bash: search: line limit exceeded (12)\n".as_slice()));
        let (r, _, e, _) = run(&sh_l, "grep -f big.txt a.txt", b"", 100_000);
        assert_eq!((r.exit, r.limit_name.as_deref(), e.as_slice()), (126, Some("maxArrayElements"), b"bash: grep: array element limit exceeded (12)\n".as_slice()));
        let sh_r = make_shell(&[(b"/w/big.txt", &small_big)], &[("maxArrayElements", 80), ("maxLoopIterations", 1000)], None);
        let (r, _, e, _) = run(&sh_r, "grep -o '[ab]' big.txt", b"", 100_000);
        assert_eq!((r.exit, r.limit_name.as_deref(), e.as_slice()), (126, Some("maxArrayElements"), b"bash: search: result limit exceeded (80)\n".as_slice()));
        let sh_w = make_shell(&[(b"/w/big.txt", &small_big)], &[("maxLoopIterations", 2), ("maxArrayElements", 1000)], None);
        for cmd in ["grep ab big.txt", "grep -c ab big.txt"] {
            let (r, _, e, _) = run(&sh_w, cmd, b"", 100_000);
            assert_eq!((r.exit, r.limit_name.as_deref(), e.as_slice()), (126, Some("maxLoopIterations"), b"bash: search: matching work limit exceeded (20)\n".as_slice()));
        }
    }

    #[test]
    fn context_options_and_edge_cases() -> Result<(), String> {
        for (s, want) in [
            (b"0".as_slice(), CtxVal::Num(0)), (b"-0", CtxVal::Num(0)), (b"+0", CtxVal::Num(0)),
            (b" 2z", CtxVal::Num(2)), (b"+3", CtxVal::Num(3)), (b"-1", CtxVal::Neg),
            (b"x", CtxVal::Invalid), (b"", CtxVal::Invalid), (b"999999999999999999999", CtxVal::Num(u64::MAX)),
        ] {
            if parse_ctx_num(s) != want { return Err(format!("parse_ctx_num({s:?}) != {want:?}")); }
        }
        let sh = make_tree(
            &[b"/w/d"],
            &[
                (b"/w/c.txt", b"1 foo\n2 x\n3 x\n4 foo\n5 x\n6 x\n7 x\n8 foo\n9 x\n10 x\n"),
                (b"/w/adj.txt", b"1 foo\n2 x\n3 x\n4 foo\n5 foo\n6 x\n"),
                (b"/w/e.txt", b"b1 x\nb2 foo\nb3 x\n"),
                (b"/w/d/a.txt", b"a1 foo\na2 x\n"),
                (b"/w/d/b.txt", b"b1 x\nb2 foo\n"),
                (b"/w/bin.txt", b"\xffa\n\xfeb\n"),
                (b"/w/nt.txt", b"p\nfoo\nq"),
            ],
            &[],
        )?;
        check_cases(&sh, &[
            ("grep -A 1 foo c.txt", b"", 0, "1 foo\n2 x\n--\n4 foo\n5 x\n--\n8 foo\n9 x\n", ""),
            ("grep -B 1 foo c.txt", b"", 0, "1 foo\n--\n3 x\n4 foo\n--\n7 x\n8 foo\n", ""),
            ("grep -C 1 foo c.txt", b"", 0, "1 foo\n2 x\n3 x\n4 foo\n5 x\n--\n7 x\n8 foo\n9 x\n", ""),
            ("grep -A1 -n foo adj.txt", b"", 0, "1:1 foo\n2-2 x\n--\n4:4 foo\n5:5 foo\n6-6 x\n", ""),
            ("grep -A 2 -B 1 foo c.txt", b"", 0, "1 foo\n2 x\n3 x\n4 foo\n5 x\n6 x\n7 x\n8 foo\n9 x\n10 x\n", ""),
            ("grep -A x foo c.txt", b"", 0, "1 foo\n--\n4 foo\n--\n8 foo\n", ""),
            ("grep -B x foo c.txt", b"", 0, "1 foo\n4 foo\n8 foo\n", ""),
            ("grep -C -1 foo c.txt", b"", 0, "1 foo\n--\n4 foo\n--\n8 foo\n", ""),
            ("grep -A -0 -B -0 foo c.txt", b"", 0, "1 foo\n4 foo\n8 foo\n", ""),
            ("grep -A 1 -C 0 foo c.txt", b"", 0, "1 foo\n4 foo\n8 foo\n", ""),
            ("grep -A 1 -B x foo c.txt", b"", 0, "1 foo\n2 x\n4 foo\n5 x\n8 foo\n9 x\n", ""),
            ("grep -A 1 -m 1 foo adj.txt", b"", 0, "1 foo\n2 x\n", ""),
            ("grep -A 1 -m 2 -n foo adj.txt", b"", 0, "1:1 foo\n2-2 x\n--\n4:4 foo\n5-5 foo\n", ""),
            ("grep -B 1 -A 1 -o -n foo adj.txt", b"", 0, "1:foo\n2-2 x\n3-3 x\n4:foo\n5:foo\n6-6 x\n", ""),
            ("grep -c -A 1 foo c.txt", b"", 0, "3\n", ""),
            ("grep -c q nt.txt", b"", 0, "1\n", ""),
            ("grep -c foo nt.txt", b"", 0, "1\n", ""),
            ("grep -l -A 1 foo c.txt e.txt", b"", 0, "c.txt\ne.txt\n", ""),
            ("grep -L -A 1 zzz c.txt", b"", 1, "c.txt\n", ""),
            ("grep -q -A 1 foo c.txt", b"", 0, "", ""),
            ("grep -v -A 1 x c.txt", b"", 0, "1 foo\n2 x\n--\n4 foo\n5 x\n--\n8 foo\n9 x\n", ""),
            ("grep -r -A 1 foo d", b"", 0, "d/a.txt:a1 foo\nd/a.txt-a2 x\nd/b.txt:b2 foo\n", ""),
            ("grep -r -B 1 -n foo d", b"", 0, "d/a.txt:1:a1 foo\nd/b.txt-1-b1 x\nd/b.txt:2:b2 foo\n", ""),
            ("grep -A 1 foo nt.txt", b"", 0, "foo\nq\n", ""),
            ("grep -A 1 -o -m 1 foo e.txt", b"", 0, "foo\nb3 x\n", ""),
            ("grep -A 1 foo c.txt miss.txt e.txt", b"", 2, "c.txt:1 foo\nc.txt-2 x\n--\nc.txt:4 foo\nc.txt-5 x\n--\nc.txt:8 foo\nc.txt-9 x\ne.txt:b2 foo\ne.txt-b3 x\n", "grep: miss.txt: No such file or directory\n"),
            ("grep -A 1000 -B 1000 foo e.txt", b"", 0, "b1 x\nb2 foo\nb3 x\n", ""),
            ("grep -2 foo c.txt", b"", 1, "", "grep: invalid option -- '2'\n"),
            ("grep --no-group-separator -A 1 foo c.txt", b"", 1, "", "grep: unrecognized option '--no-group-separator'\n"),
            ("grep -A", b"", 1, "", "grep: invalid option -- 'A'\n"),
            ("grep -B", b"", 1, "", "grep: invalid option -- 'B'\n"),
            ("grep -C", b"", 1, "", "grep: invalid option -- 'C'\n"),
            ("grep -nA1 foo c.txt", b"", 1, "", "grep: invalid option -- 'A'\n"),
            ("grep -Ax foo c.txt", b"", 1, "", "grep: invalid option -- 'A'\n"),
            ("grep -A+1 foo c.txt", b"", 1, "", "grep: invalid option -- 'A'\n"),
            ("grep -A-1 foo c.txt", b"", 1, "", "grep: invalid option -- 'A'\n"),
        ])?;
        let (_, o, e, _) = run(&sh, "grep -A 1 a bin.txt", b"", 100_000);
        if o != b"\xffa\n\xfeb\n" || !e.is_empty() { return Err("binary context bytes altered".into()); }
        let long = b"x".repeat(LONG_LINE + 32);
        let mut data = std::vec::Vec::new();
        data.extend_from_slice(&long);
        data.extend_from_slice(b"\nhit\n");
        data.extend_from_slice(&long);
        data.push(b'\n');
        let sh2 = make_shell(&[(b"/w/long.txt", &data)], &[], None);
        check_cases(&sh2, &[("grep -c x long.txt", b"", 0, "2\n", "")])?;
        let (r1, o1, e1, _) = run(&sh2, "grep -C 1 hit long.txt", b"", 100_000);
        let (r2, o2, e2, yields) = run(&sh2, "grep -C 1 hit long.txt", b"", 1);
        if yields < 2 || (r1.exit, &o1, &e1) != (r2.exit, &o2, &e2) || o1 != data {
            return Err(format!("long/yield ctx mismatch: yields={yields} exit={}", r2.exit));
        }
        Ok(())
    }

    #[test]
    fn file_pattern_globs_and_literals() -> Result<(), String> {
        let sh = make_tree(
            &[b"/w/t", b"/w/t/.git", b"/w/t/sub", b"/w/t/sub/deep"],
            &[
                (b"/w/q?.txt", b"foo\n"), (b"/w/qa.txt", b"foo\n"), (b"/w/top.txt", b"foo\n"),
                (b"/w/t/.hid.txt", b"foo\n"), (b"/w/t/a.txt", b"foo\n"), (b"/w/t/b.md", b"foo\n"),
                (b"/w/t/.git/e.txt", b"foo\n"), (b"/w/t/sub/c.txt", b"foo\nbar\n"),
                (b"/w/t/sub/d.TXT", b"foo\n"), (b"/w/t/sub/deep/f.txt", b"nope\n"),
            ],
            &[],
        )?;
        check_cases(&sh, &[
            ("grep -l foo '*.txt'", b"", 0, "q?.txt\nqa.txt\ntop.txt\n", ""),
            ("grep -c foo 't/*'", b"", 0, "t/.hid.txt:1\nt/a.txt:1\nt/b.md:1\n", "grep: t/.git: Is a directory\ngrep: t/sub: Is a directory\n"),
            ("grep -l foo 't/sub/?.txt'", b"", 0, "t/sub/c.txt\n", ""),
            ("grep -l foo './*.txt'", b"", 0, "./q?.txt\n./qa.txt\n./top.txt\n", ""),
            ("grep -l foo '/w/t/*.md'", b"", 0, "/w/t/b.md\n", ""),
            ("grep -c foo 't/[ab].*'", b"", 0, "t/a.txt:1\nt/b.md:1\n", ""),
            ("grep -l foo 'q?.txt'", b"", 0, "q?.txt\nqa.txt\n", ""),
            ("grep -c foo 't/b*'", b"", 0, "1\n", ""),
            ("grep foo 'zz*'", b"foo\n", 1, "", ""),
            ("grep -c foo 'zz*' top.txt", b"", 0, "1\n", ""),
            ("grep -l foo 't/*/c.txt'", b"", 1, "", ""),
            ("grep foo 't/c.{txt,md}'", b"", 2, "", "grep: t/c.{txt,md}: No such file or directory\n"),
            ("grep -l foo 'T*'", b"", 1, "", ""),
            ("grep -l foo 't/**/*.txt'", b"", 0, "t/.git/e.txt\nt/.hid.txt\nt/a.txt\nt/sub/c.txt\n", ""),
            ("grep -l foo '**/b.md'", b"", 0, "t/b.md\n", ""),
            ("grep -l foo './t/**/*.md'", b"", 0, "./t/b.md\n", ""),
            ("grep -l foo './**/*.md'", b"", 0, "t/b.md\n", ""),
            ("grep -rl foo './**/*.md'", b"", 0, "t/b.md\n", ""),
            ("(cd t; grep -l foo './**/*.md')", b"", 0, "b.md\n", ""),
            ("grep -l foo '././**/*.md'", b"", 0, "././t/b.md\n", ""),
            ("grep -l foo './/**/*.md'", b"", 0, ".//t/b.md\n", ""),
            ("grep -l foo '**'", b"", 1, "", ""),
            ("grep -l foo 't/**'", b"", 1, "", ""),
            ("grep -l foo '**/sub/c.txt'", b"", 1, "", ""),
            ("grep -l foo 't/**/**/c.txt'", b"", 1, "", ""),
            ("grep -c nope 't/**/f*'", b"", 0, "1\n", ""),
            ("grep -rl foo 't/s*'", b"", 0, "t/sub/c.txt\nt/sub/d.TXT\n", ""),
            ("grep -rc foo 't/*.md' top.txt", b"", 0, "t/b.md:1\ntop.txt:1\n", ""),
            ("grep -rl bar 't/*'", b"", 0, "t/sub/c.txt\n", ""),
            ("grep -A 1 foo 't/sub/c*'", b"", 0, "foo\nbar\n", ""),
            ("grep -l foo 't/**.txt'", b"", 1, "", ""),
        ])?;
        let sh2 = make_tree(
            &[b"/w/t", b"/w/g"],
            &[
                (b"/w/t/lit.{txt,md}", b"foo\n"), (b"/w/t/a.txt", b"foo\n"),
                (b"/w/g/!", b"foo\n"), (b"/w/g/a", b"foo\n"), (b"/w/g/a*b", b"foo\n"), (b"/w/g/b", b"foo\n"),
            ],
            &[],
        )?;
        check_cases(&sh2, &[
            ("grep -l foo 't/lit.{txt,md}'", b"", 0, "t/lit.{txt,md}\n", ""),
            ("grep -l foo 'g/[!a]'", b"", 0, "g/!\ng/a\n", ""),
            ("grep -l foo 'g/[^a]'", b"", 0, "g/!\ng/b\n", ""),
            ("grep -l foo 'g/a\\*b'", b"", 1, "", ""),
            ("grep -rl --include='[!a]' foo g", b"", 0, "g/!\ng/a\n", ""),
            ("grep -rl --include='a\\*b' foo g", b"", 1, "", ""),
            ("grep -rl --exclude='[!a]' foo g", b"", 0, "g/a*b\ng/b\n", ""),
        ])
    }

    #[test]
    fn file_pattern_second_globstar() -> Result<(), String> {
        let files = ["/w/test", "/w/test1.txt", "/w/a", "/w/ab", "/w/s/a", "/w/s/b.x", "/w/s/yy"].map(|p| (p.as_bytes(), b"foo\n".as_slice()));
        let sh = make_tree(&[b"/w/s"], &files, &[])?;
        check_cases(&sh, &[
            ("grep -l foo '**/test**'", b"", 0, "test\n", ""),
            ("grep -l foo '**/a**b'", b"", 0, "a\ns/a\n", ""),
            ("grep -l foo '**/*.x**/y'", b"", 0, "s/b.x\n", ""),
            ("grep -l foo '**/a***'", b"", 0, "a\ns/a\n", ""),
            ("grep -l foo '***a'", b"", 0, "a\ns/a\n", ""),
            ("grep -l foo 's/**/a**b**c'", b"", 0, "s/a\n", ""),
            ("grep -l foo '**/***'", b"", 1, "", ""),
            ("grep -l foo '****'", b"", 1, "", ""),
            ("grep -l foo '**/a/**'", b"", 1, "", ""),
        ])
    }

    /// Smallest cap at which `cmd` is not stopped by `limit`.
    fn least_cap(files: &[(&[u8], &[u8])], cmd: &str, limit: &str) -> Result<u64, String> {
        for cap in 1..64 {
            let sh = make_tree_lim(&[], files, &[(limit, cap)])?;
            if run(&sh, cmd, b"foo\n", 100_000).0.exit != 126 { return Ok(cap); }
        }
        Err(format!("{cmd}: no cap"))
    }

    #[test]
    fn file_pattern_limit_thresholds() -> Result<(), String> {
        let m: std::vec::Vec<String> = (0..12).map(|i| format!("/w/m/f{i:02}")).collect();
        let m: std::vec::Vec<&str> = m.iter().map(String::as_str).collect();
        let deep = ["/w/d/e/f/a"].as_slice();
        let wide = ["/w/d1/a", "/w/d2/a", "/w/d3/a", "/w/d4/a", "/w/d5/a"].as_slice();
        // Tree, command, then the least `maxArrayElements` and `maxGlobOperations` of the
        // reference (0: not compared, the reference counts its arguments too).
        for (tree, cmd, array, glob) in [
            (m.as_slice(), "grep -rl foo m", 12, 14),
            (&m, "grep -rl foo 'm*'", 13, 15),
            (&m, "grep -rl foo 'm/*'", 24, 13),
            (&m, "grep -rl foo '**/f*'", 24, 29),
            (&m, "grep -l foo 'm/*'", 12, 13),
            (&m, "grep -l foo '**/f*'", 12, 17),
            (&m, "grep -l foo 'm/f0*' m/f10 m/f11", 12, 13),
            (&m, "grep -rl foo 'm/f0*' m/f10 m/f11", 22, 15),
            (&m, "grep -rl foo 'm*' 'm/f1*'", 17, 28),
            (&m, "grep -l foo 'm/**/f*' 'm/*'", 24, 27),
            (&m, "grep -rl foo 'm/**/f*' 'm*'", 37, 41),
            (&m, "grep -rl --include='f1*' foo 'm/*'", 14, 13),
            (&m, "grep -r foo m -", 13, 14),
            (&m, "grep foo 'm/*' -", 13, 13),
            (&m, "grep -r foo 'm/*' -", 24, 13),
            (&m, "grep -l foo 'nope/**/a'", 0, 1),
            (deep, "grep -l foo '**/a'", 0, 12),
            (deep, "grep -rl foo '*'", 0, 8),
            (wide, "grep -l foo '**/a'", 0, 22),
            (wide, "grep -rl foo '*'", 10, 16),
        ] {
            let files: std::vec::Vec<(&[u8], &[u8])> = tree.iter().map(|p| (p.as_bytes(), b"foo\n".as_slice())).collect();
            let got = (if array == 0 { 0 } else { least_cap(&files, cmd, "maxArrayElements")? }, least_cap(&files, cmd, "maxGlobOperations")?);
            if got != (array, glob) { return Err(format!("{cmd}: {got:?}, expected {:?}", (array, glob))); }
        }
        let many: std::vec::Vec<String> = (1..=24).map(|i| format!("/w/many/f{i:02}")).collect();
        let files: std::vec::Vec<(&[u8], &[u8])> = many.iter().map(|p| (p.as_bytes(), b"foo\n".as_slice())).collect();
        let sh = make_tree_lim(&[], &files, &[("maxArrayElements", 24)])?;
        check_lim(&sh, "grep -rl foo 'ma*'", 126, "maxArrayElements", "", "bash: grep: array element limit exceeded (24)\n")
    }

    #[test]
    fn file_pattern_selecting_a_dash_file() -> Result<(), String> {
        let sh = make_tree(&[b"/w/d"], &[(b"/w/-", b"foo file\n"), (b"/w/a", b"foo a\n"), (b"/w/d/-", b"foo d\n")], &[])?;
        let dir = "grep: d: Is a directory\n";
        let stdin = b"foo stdin\n".as_slice();
        check_cases(&sh, &[
            ("grep foo '*'", stdin, 0, "-:foo file\na:foo a\n", dir),
            ("grep foo '*'", b"", 0, "-:foo file\na:foo a\n", dir),
            ("grep foo '[-]'", stdin, 0, "foo file\n", ""),
            ("grep foo '**/-'", stdin, 0, "-:foo file\nd/-:foo d\n", ""),
            ("grep -r foo '?'", stdin, 0, "-:foo file\na:foo a\nd/-:foo d\n", ""),
            ("grep -r foo '[-]'", stdin, 0, "-:foo file\n", ""),
            ("grep foo -", stdin, 0, "foo stdin\n", ""),
            ("grep foo - '?'", stdin, 0, "(standard input):foo stdin\n-:foo file\na:foo a\n", dir),
            ("grep -r foo '?' -", stdin, 0, "-:foo file\na:foo a\nd/-:foo d\n(standard input):foo stdin\n", ""),
            ("grep --include=- foo '*'", stdin, 0, "-:foo file\n", ""),
        ])
    }

    /// A host listing in creation order `z y x ... a`, then `foo` as the content of every file.
    struct ZaReply(bool);
    impl<'a> BatchList<'a, BatchResult<'a>> for ZaReply {
        fn len(&self) -> usize { 1 }
        fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
            (i == 0).then_some(Ok(if self.0 { BatchOk::Entries(self) } else { BatchOk::Data(b"foo\n") }))
        }
    }
    impl<'a> BatchList<'a, (&'a [u8], HostKind)> for ZaReply {
        fn len(&self) -> usize { 26 }
        fn at(&'a self, i: usize) -> Option<(&'a [u8], HostKind)> {
            b"zyxwvutsrqponmlkjihgfedcba".get(i..i + 1).map(|n| (n, HostKind::File))
        }
    }

    #[test]
    fn file_pattern_sort_order_and_yield() -> Result<(), String> {
        let want: String = ('a'..='z').map(|c| format!("/m/{c}\n")).collect();
        for script in ["grep -l foo '/m/*'", "grep -l foo '/m/**/*'"] {
            let sh = make_shell(&[], &[], Some(b"/m"));
            let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).map_err(|_| "spawn")?;
            let (mut step, mut listed, mut reads, mut sorting) = (f.run(1), 0, 0, 0);
            let exit = loop {
                step = match step {
                    Step::Done(r) => break r.exit,
                    Step::OutOfFuel => { if listed == 1 && reads == 0 { sorting += 1; } f.run(1) }
                    Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                        let dir = matches!(ops.as_slice(), [BatchOp::ReadDir(_)]);
                        if dir { listed += 1; } else { reads += 1; }
                        f.resume(epoch, Outcome::Fs(&ZaReply(dir))).map_err(|_| "resume")?
                    }
                    Step::Host { .. } => return Err(format!("{script}: host request")),
                };
            };
            let out = drain(&mut f, false);
            // One unit of fuel is 16 turns of the poll loop. Taking 26 sorted entries needs at most
            // 2 slices; a heap that also spends one turn per sort step needs more than 5.
            if (exit, listed, reads) != (0, 1, 26) || out != want.as_bytes() || sorting < 6 {
                return Err(format!("{script}: {exit} {listed} {reads} {sorting} {:?}", String::from_utf8_lossy(&out)));
            }
        }
        // UTF-16 order differs from the byte order of the in-memory listing here.
        let names = ["z", "\u{e9}", "\u{1f600}", "\u{e000}", "\u{fb01}", "\u{ff21}", "\u{fffd}"];
        let paths: std::vec::Vec<String> = names.iter().map(|n| format!("/w/u/{n}")).collect();
        let files: std::vec::Vec<(&[u8], &[u8])> = paths.iter().map(|p| (p.as_bytes(), b"foo\n".as_slice())).collect();
        let want: String = names.iter().map(|n| format!("u/{n}\n")).collect();
        let sh = make_tree(&[b"/w/u"], &files, &[])?;
        check_cases(&sh, &["grep -rl foo u", "grep -l foo 'u/*'", "grep -l foo '**/*'"].map(|c| (c, b"".as_slice(), 0, want.as_str(), "")))
    }

    fn make_tree_lim(dirs: &[&[u8]], files: &[(&[u8], &[u8])], overrides: &[(&str, u64)]) -> Result<KRc<Shell>, &'static str> {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "b")?;
        let vfs = Vfs::create(8 << 20, LimitId(30)).map_err(|_| "v")?;
        vfs.op(Op::Mkdir { path: b"/w", recursive: true, mode: None }).map_err(|_| "m")?;
        for d in dirs { vfs.op(Op::Mkdir { path: d, recursive: true, mode: None }).map_err(|_| "m")?; }
        for &(p, data) in files { vfs.op(Op::WriteFile { path: p, data, offset: Some(0), truncate: true, mode: None, mtime_ms: None }).map_err(|_| "w")?; }
        let vfs = KRc::try_new_in(vfs, &meta).map_err(|_| "r")?;
        let sh = Shell::create(vfs, &Config { profile: 1, overrides, cwd: Some(b"/w"), ..Config::default() }, CEIL).map_err(|_| "sh")?;
        KRc::try_new_in(sh, &meta).map_err(|_| "rs")
    }

    fn check_lim(sh: &KRc<Shell>, cmd: &str, code: i32, limit: &str, out: &str, err: &str) -> Result<(), String> {
        let (r, o, e, _) = run(sh, cmd, b"", 100_000);
        if r.exit != code || r.limit_name.as_deref() != Some(limit) || o.as_slice() != out.as_bytes() || e.as_slice() != err.as_bytes() {
            return Err(format!("{cmd}: ({}, {:?}, {:?}, {:?})", r.exit, r.limit_name.as_deref(), String::from_utf8_lossy(&o), String::from_utf8_lossy(&e)));
        }
        Ok(())
    }

    #[test]
    fn file_pattern_limits() -> Result<(), String> {
        let mut owned: std::vec::Vec<(String, &[u8])> = (1..=24).map(|i| (format!("/w/many/f{i:02}"), b"foo\n".as_slice())).collect();
        owned.push((String::from("/w/top.txt"), b"foo\n"));
        owned.push((String::from("/w/t/sub/c.txt"), b"foo\n"));
        owned.push((String::from("/w/t/sub/d.TXT"), b"foo\n"));
        owned.push((String::from("/w/t/sub/deep/f.txt"), b"nope\n"));
        let files: std::vec::Vec<(&[u8], &[u8])> = owned.iter().map(|(p, d)| (p.as_bytes(), *d)).collect();
        let dirs: &[&[u8]] = &[b"/w/many", b"/w/t/sub/deep"];
        let g_err = "bash: grep: glob operation limit exceeded (8)\n";
        let sh_g = make_tree_lim(dirs, &files, &[("maxGlobOperations", 8)])?;
        for cmd in ["grep -rl foo many", "grep -l foo 'many/*'", "grep -l foo '**/f0*'", "grep -l foo 'many/zz*'"] {
            check_lim(&sh_g, cmd, 126, "maxGlobOperations", "", g_err)?;
        }
        check_cases(&sh_g, &[("grep -l foo top.txt", b"", 0, "top.txt\n", "")])?;
        let a_err = "bash: grep: array element limit exceeded (8)\n";
        let sh_a = make_tree_lim(dirs, &files, &[("maxArrayElements", 8)])?;
        for cmd in ["grep -rl foo many", "grep -l foo 'many/*'"] {
            check_lim(&sh_a, cmd, 126, "maxArrayElements", "", a_err)?;
        }
        check_cases(&sh_a, &[
            ("grep -rl foo t/sub", b"", 0, "t/sub/c.txt\nt/sub/d.TXT\n", ""),
            ("grep -rl --include='f01' foo many", b"", 0, "many/f01\n", ""),
        ])?;
        let owned8: std::vec::Vec<(String, &[u8])> = (1..=8).map(|i| (format!("/w/many/f{i:02}"), b"foo\n".as_slice())).collect();
        let files8: std::vec::Vec<(&[u8], &[u8])> = owned8.iter().map(|(p, d)| (p.as_bytes(), *d)).collect();
        let all8 = "many/f01\nmany/f02\nmany/f03\nmany/f04\nmany/f05\nmany/f06\nmany/f07\nmany/f08\n";
        let sh_g9 = make_tree_lim(&[b"/w/many"], &files8, &[("maxGlobOperations", 9)])?;
        check_cases(&sh_g9, &[("grep -l foo 'many/*'", b"", 0, all8, "")])?;
        let sh_a8 = make_tree_lim(&[b"/w/many"], &files8, &[("maxArrayElements", 8)])?;
        check_cases(&sh_a8, &[("grep -l foo 'many/*'", b"", 0, all8, "")])
    }
}
