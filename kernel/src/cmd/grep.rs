use super::{
    dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks,
    KVec, Outcome, VfsAccess, VfsPoll, VfsReply,
};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;
use crate::limits::{self, I_ARRAY_ELEMENTS};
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
        ],
        start: start_grep,
    },
    CommandSpec { name: "egrep", kind: CommandKind::Standard, flags: &[], start: start_egrep },
    CommandSpec { name: "fgrep", kind: CommandKind::Standard, flags: &[], start: start_fgrep },
];

const SCAN_STEP: usize = 16_384;
const LONG_LINE: usize = 1024;
const MAX_NEEDLE: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode { Basic, Extended, Fixed, Perl }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OutputMode { Quiet, FilesMatch, FilesNoMatch, Count, Lines }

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
}

struct ParsedArgs {
    opts: GrepOpts,
    patterns: KVec<KBytes>,
    pattern_files: KVec<KBytes>,
    operands: KVec<KBytes>,
}

enum ParseOutcome { Help, Error(KBytes, i32), Ok(ParsedArgs) }

fn start_grep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Basic) }
fn start_egrep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Extended) }
fn start_fgrep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Fixed) }

#[inline(never)]
fn build_help(b: &Budget) -> MemResult<KChunks> {
    #[inline(never)]
    fn w(z: &mut KBytes, a: u64, b: u64, c: u64, d: u64) -> MemResult<()> {
        for v in [a, b, c, d] { z.try_extend_from_slice(&v.to_le_bytes())?; }
        Ok(())
    }
    let mut z = KBytes::with_capacity_in(832, b)?;
    w(&mut z, 0x70202d2070657267u64, 0x6e696c20746e6972u64, 0x2074616874207365u64, 0x617020686374616du64)?;
    w(&mut z, 0xa0a736e72657474u64, 0x88203a6567617355u64, 0x4e4f4954504f5b2eu64, 0x544150202e2e2e5du64)?;
    w(&mut z, 0x49465b204e524554u64, 0x65440a0a1184454cu64, 0x6f69747069726373u64, 0x61655320200a3a6eu64)?;
    w(&mut z, 0x2c98726f664a8072u64, 0x8413806165206e69u64, 0x6874695722802e33u64, 0x80202c0f886f6e20u64)?;
    w(&mut z, 0x200d886e65687728u64, 0x6572202c2d207369u64, 0x646e617473206461u64, 0x7475703e80647261u64)?;
    w(&mut z, 0x64847363884f6880u64, 0x7478652d2d37802du64, 0x65722d6465646e65u64, 0x9800802070786567u64)?;
    w(&mut z, 0x2090758061207372u64, 0x8072616c75675080u64, 0x4680737365727010u64, 0x7265704484504484u64)?;
    w(&mut z, 0x80502044b440a06cu64, 0x69663f84463fd01fu64, 0x6751817473818078u64, 0x6f207465733fc073u64)?;
    w(&mut z, 0x2d6e8577656e2066u64, 0x8074617261706573u64, 0x4884694884329093u64, 0x632d65726f6e6769u64)?;
    w(&mut z, 0x20128c8894657361u64, 0x6e69747369641288u64, 0x3388763384028963u64, 0xbd8d2d747265766eu64)?;
    w(&mut z, 0x7463656c6573008cu64, 0x8d6380168c6e5e81u64, 0x6f773484773484e8u64, 0x6f408c008432a572u64)?;
    w(&mut z, 0x656c6f8b81796c6eu64, 0x3184783188238420u64, 0x8463639831f0b988u64, 0xa86082756f6331u64)?;
    w(&mut z, 0x1f8c20613188738eu64, 0x6c558d6ca3bc1781u64, 0xc58c2882772d7365u64, 0x806d616e3fa0a782u64)?;
    w(&mut z, 0x26842026883d8010u64, 0x6f41ac4c418c488cu64, 0x823dc4428c219575u64, 0x4d554e206d40a08du64)?;
    w(&mut z, 0x3dca8c78616d4484u64, 0x20706f745b811080u64, 0x31a4208423836661u64, 0x80626d756e26996eu64)?;
    w(&mut z, 0x1890201884f4a81fu64, 0xf39cd38292806e88u64, 0x84b4886f6e3e8468u64, 0x708a7075733e949eu64)?;
    w(&mut z, 0x80bc88ae8865a483u64, 0x48900b8176826555u64, 0x9d1d8542846f4284u64, 0x3591776f68428cf6u64)?;
    w(&mut z, 0x837974706d656e6fu64, 0x807f8800897472e6u64, 0x714784cb8c74615bu64, 0x8474656975714784u64)?;
    w(&mut z, 0x8a98c88990847308u64, 0x616d724a806c6c61u64, 0x84522c80727da06cu64, 0x6973727563657230u64)?;
    w(&mut z, 0x8172616573c29076u64, 0x726f741780696478u64, 0x84796c21986e8069u64, 0x398d00bc4a894139u64)?;
    w(&mut z, 0x7274ae80a58c1b84u64, 0x6e3d82670c806961u64, 0x3efc423e84db8374u64, 0x3db06461656c3e94u64)?;
    w(&mut z, 0x6535a03d943dfc43u64, 0x94a6837500ace19bu64, 0x3384db9a726f6619u64, 0x9896454c49462066u64)?;
    w(&mut z, 0x74626f33880c843du64, 0x55827492816e6961u64, 0x906d6f726620736eu64, 0x8431827020ae812au64)?;
    w(&mut z, 0x63f1870084428082u64, 0x4f4c473d6564756cu64, 0x8ee3896389f19b42u64, 0x653a982584019ad2u64)?;
    w(&mut z, 0x33fc70696b3abc78u64, 0x49443dc0812d6564u64, 0x803998d0a5339852u64, 0xb1706c6568389820u64)?;
    w(&mut z, 0x79616c707369641eu64, 0x611f882073696f82u64, 0xa7469786520646eu64, 0)?;
    z.truncate(824);
    let mut dec = KBytes::with_capacity_in(1688, b)?;
    let mut i = 0;
    while let Some(&c) = z.get(i) {
        i += 1;
        if c < 0x80 {
            dec.try_push(c)?;
        } else if let Some(&lo) = z.get(i) {
            i += 1;
            let len = usize::from((c & 0x7f) >> 2) + 3;
            let dist = ((usize::from(c & 3) << 8) | usize::from(lo)) + 1;
            for _ in 0..len {
                let src = dec.len().saturating_sub(dist);
                if let Some(&v) = dec.get(src) { dec.try_push(v)?; }
            }
        }
    }
    let mut out = KChunks::new_in(b);
    out.try_append(&dec)?;
    Ok(out)
}

#[inline(never)]
fn start_mode(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>, forced: Mode) -> Result<CmdPoll, Fail> {
    let b = ctx.live_budget().clone();
    let mut frame = match parse_args(&args, forced, &b)? {
        ParseOutcome::Help => GrepFrame::flush_only(build_help(&b)?, KBytes::new_in(&b), 0, &b),
        ParseOutcome::Error(msg, code) => GrepFrame::flush_only(KChunks::new_in(&b), msg, code, &b),
        ParseOutcome::Ok(p) => GrepFrame::new(p, &b),
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn fmt_u64(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = buf.len();
    loop {
        i = i.saturating_sub(1);
        if let Some(s) = buf.get_mut(i) { *s = b'0' + (n % 10) as u8; }
        n /= 10;
        if n == 0 { break; }
    }
    buf.get(i..).unwrap_or(b"0")
}

#[inline(never)]
fn cmd_limit(b: &Budget, cmd: &[u8], kind: &[u8], val: u64, limit: &'static str) -> Fail {
    let mut num = [0u8; 20];
    let mut text = KBytes::new_in(b);
    if text.try_extend_from_slice(cmd).is_err()
        || text.try_extend_from_slice(kind).is_err()
        || text.try_extend_from_slice(b" limit exceeded (").is_err()
        || text.try_extend_from_slice(fmt_u64(val, &mut num)).is_err()
        || text.try_push(b')').is_err()
    {
        return Fail::Mem(MemError::Ceiling);
    }
    Fail::CmdLimit { text, limit }
}

fn push_diag(out: &mut KBytes, parts: &[&[u8]]) -> MemResult<()> {
    out.try_extend_from_slice(b"grep: ")?;
    for p in parts { out.try_extend_from_slice(p)?; }
    out.try_push(b'\n')
}

fn make_diag(b: &Budget, parts: &[&[u8]]) -> MemResult<KBytes> {
    let mut buf = KBytes::new_in(b);
    push_diag(&mut buf, parts)?;
    Ok(buf)
}

fn parse_max_count(s: &[u8]) -> Option<u64> {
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
    if !any || neg || val == 0 { None } else { Some(val) }
}

#[inline(never)]
fn parse_args(args: &[KBytes], forced: Mode, b: &Budget) -> MemResult<ParseOutcome> {
    let (mut has_e, mut has_f, mut has_p) = (forced == Mode::Extended, forced == Mode::Fixed, forced == Mode::Perl);
    let (mut ignore_case, mut invert_match, mut whole_word, mut line_regexp) = (false, false, false, false);
    let (mut count, mut files_match, mut files_nomatch, mut line_number) = (false, false, false, false);
    let (mut no_filename, mut only_matching, mut quiet) = (false, false, false);
    let mut max_count = None;
    let (mut e_args, mut pattern_files, mut operands) = (KVec::new_in(b), KVec::new_in(b), KVec::new_in(b));
    let (mut ended, mut idx) = (false, 0usize);

    while let Some(arg_buf) = args.get(idx) {
        let arg = arg_buf.as_slice();
        if ended || !arg.starts_with(b"-") || arg == b"-" {
            operands.try_push(bytes_in(arg, b)?)?;
            idx += 1;
            continue;
        }
        if arg == b"--" { ended = true; idx += 1; continue; }
        if arg.starts_with(b"--") {
            match arg {
                b"--help" => return Ok(ParseOutcome::Help),
                b"--extended-regexp" => has_e = true,
                b"--fixed-strings" => has_f = true,
                b"--perl-regexp" => has_p = true,
                b"--ignore-case" => ignore_case = true,
                b"--invert-match" => invert_match = true,
                b"--word-regexp" => whole_word = true,
                b"--line-regexp" => line_regexp = true,
                b"--count" => count = true,
                b"--files-with-matches" => files_match = true,
                b"--files-without-match" => files_nomatch = true,
                b"--line-number" => line_number = true,
                b"--no-filename" => no_filename = true,
                b"--only-matching" => only_matching = true,
                b"--quiet" | b"--silent" => quiet = true,
                b"--file" => {
                    let Some(next) = args.get(idx + 1) else {
                        return Ok(ParseOutcome::Error(make_diag(b, &[b"option '--file' requires an argument"])?, 2));
                    };
                    idx += 1;
                    pattern_files.try_push(bytes_in(next, b)?)?;
                }
                _ => {
                    if let Some(v) = arg.strip_prefix(b"--file=") { pattern_files.try_push(bytes_in(v, b)?)?; }
                    else if let Some(v) = arg.strip_prefix(b"--max-count=") { max_count = parse_max_count(v); }
                    else { return Ok(ParseOutcome::Error(make_diag(b, &[b"unrecognized option '", arg, b"'"])?, 1)); }
                }
            }
            idx += 1;
            continue;
        }
        if arg == b"-e" {
            let Some(next) = args.get(idx + 1) else {
                return Ok(ParseOutcome::Error(make_diag(b, &[b"invalid option -- '", b"e", b"'"])?, 1));
            };
            e_args.try_push(bytes_in(next, b)?)?;
            idx += 2;
            continue;
        }
        if arg == b"-m" {
            let Some(next) = args.get(idx + 1) else {
                return Ok(ParseOutcome::Error(make_diag(b, &[b"invalid option -- '", b"m", b"'"])?, 1));
            };
            max_count = parse_max_count(next);
            idx += 2;
            continue;
        }
        if let Some(num) = arg.strip_prefix(b"-m") {
            if !num.is_empty() && num.iter().all(|c| c.is_ascii_digit()) {
                max_count = parse_max_count(num);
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
                b'f' => {
                    let tail = rest.get(j + 1..).unwrap_or(b"");
                    if !tail.is_empty() { pattern_files.try_push(bytes_in(tail, b)?)?; }
                    else if let Some(next) = args.get(idx + 1) { idx += 1; pattern_files.try_push(bytes_in(next, b)?)?; }
                    else { return Ok(ParseOutcome::Error(make_diag(b, &[b"option requires an argument -- 'f'"])?, 2)); }
                    break;
                }
                _ => {
                    let slice = rest.get(j..).unwrap_or(b"");
                    let len = if slice.is_empty() { 0 } else { decode_scalar(slice, 0).1 };
                    return Ok(ParseOutcome::Error(make_diag(b, &[b"invalid option -- '", slice.get(..len).unwrap_or(slice), b"'"])?, 1));
                }
            }
            j += 1;
        }
        idx += 1;
    }

    let mut patterns = KVec::new_in(b);
    if e_args.is_empty() && pattern_files.is_empty() {
        if operands.is_empty() {
            return Ok(ParseOutcome::Error(make_diag(b, &[b"missing pattern"])?, 2));
        }
        let first = operands.remove(0);
        for p in first.split(|&c| c == b'\n') { patterns.try_push(bytes_in(p, b)?)?; }
    } else {
        for a in e_args.as_slice() {
            for p in a.split(|&c| c == b'\n') { patterns.try_push(bytes_in(p, b)?)?; }
        }
    }
    let mode = if has_f { Mode::Fixed } else if has_e { Mode::Extended } else if has_p { Mode::Perl } else { Mode::Basic };
    let output = if quiet { OutputMode::Quiet }
        else if files_match { OutputMode::FilesMatch }
        else if files_nomatch { OutputMode::FilesNoMatch }
        else if count { OutputMode::Count }
        else { OutputMode::Lines };
    Ok(ParseOutcome::Ok(ParsedArgs {
        opts: GrepOpts { mode, ignore_case, invert_match, whole_word, line_regexp, line_number, no_filename, only_matching, output, max_count },
        patterns, pattern_files, operands,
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
            extract_exact_ascii(patterns.first().map_or(b"".as_slice(), |p| p.as_slice()), mode, b)?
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
    let lit = out.pop();
    Ok(lit.filter(|v| v.is_ascii()))
}

fn extract_prefilter(patterns: &[KBytes], mode: Mode, b: &Budget) -> MemResult<Option<KVec<KBytes>>> {
    if patterns.is_empty() { return Ok(None); }
    let mut needles = KVec::new_in(b);
    match mode {
        Mode::Fixed => {
            if patterns.len() != 1 { return Ok(None); }
            let pat = patterns.first().map_or(b"".as_slice(), |p| p.as_slice());
            if pat.is_empty() || pat.len() > MAX_NEEDLE { return Ok(None); }
            needles.try_push(bytes_in(pat, b)?)?;
        }
        Mode::Basic => {
            for pat in patterns {
                if !parse_literal_branches(pat, true, true, &mut needles, b)? { return Ok(None); }
            }
        }
        Mode::Extended | Mode::Perl => {
            if patterns.len() != 1 { return Ok(None); }
            let pat = patterns.first().map_or(b"".as_slice(), |p| p.as_slice());
            if !parse_literal_branches(pat, false, true, &mut needles, b)? { return Ok(None); }
        }
    }
    Ok((!needles.is_empty()).then_some(needles))
}

fn find_bytes(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    let Some(&first) = needle.first() else { return Some(start) };
    if needle.len() > haystack.len().saturating_sub(start) { return None; }
    let last = haystack.len() - needle.len();
    let mut i = start;
    while i <= last {
        if haystack.get(i) == Some(&first) && haystack.get(i..i + needle.len()) == Some(needle) { return Some(i); }
        i += 1;
    }
    None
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

fn map_match_err(e: MatchError) -> Fail {
    match e { MatchError::Mem(m) => Fail::Mem(m), _ => Fail::Work }
}

// ---------------------------------------------------------------------------
// Resumable frame state machine

enum Phase {
    LoadPatternFile { pf_idx: usize, vfs: Option<VfsAccess> },
    Compile,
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

struct WindowState { pat_idx: usize, search: PikeSearch, line_num: u64 }
struct OnlyMatchState { pos: usize, matched_any: bool, line_num: u64 }

struct InputScan {
    idx: usize, name: KBytes, data: KChunks, stage: ScanStage,
    chunk_idx: usize, chunk_off: usize, line_buf: KBytes, reading_line: bool,
    line_num: u64, selected_count: u64, match_count: u64, records: u64, match_work: u64,
    window: Option<WindowState>, only_match: Option<OnlyMatchState>,
}

struct GrepFrame {
    opts: GrepOpts,
    patterns: KVec<KBytes>,
    pattern_files: KVec<KBytes>,
    operands: KVec<KBytes>,
    matcher: Matcher,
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
            matcher: Matcher::empty(b), stdin_cache: None, stdin_loaded: false,
            stdin_used_by_pfile: false, stdin_used_by_operand: false,
            any_selected: false, had_error: false, out_buf: KChunks::new_in(b), err_buf: KBytes::new_in(b), phase,
        }
    }

    fn flush_only(out_buf: KChunks, err_buf: KBytes, exit_code: i32, b: &Budget) -> Self {
        Self {
            opts: GrepOpts {
                mode: Mode::Basic, ignore_case: false, invert_match: false, whole_word: false,
                line_regexp: false, line_number: false, no_filename: false, only_matching: false,
                output: OutputMode::Lines, max_count: None,
            },
            patterns: KVec::new_in(b), pattern_files: KVec::new_in(b), operands: KVec::new_in(b),
            matcher: Matcher::empty(b), stdin_cache: None, stdin_loaded: false,
            stdin_used_by_pfile: false, stdin_used_by_operand: false,
            any_selected: false, had_error: false, out_buf, err_buf,
            phase: Phase::Flush { out_charged: false, err_pos: 0, exit_code },
        }
    }

    fn show_filename(&self) -> bool { !self.opts.no_filename && self.operands.len() > 1 }
    fn max_array(&self, ctx: &CmdCtx<'_>) -> u64 { ctx.limits().vals[I_ARRAY_ELEMENTS] }
    fn work_cap(&self, ctx: &CmdCtx<'_>) -> u64 {
        let max_arr = self.max_array(ctx);
        let max_loop = limits::index_of("maxLoopIterations").and_then(|i| ctx.limits().vals.get(i).copied()).unwrap_or(u64::MAX);
        max_loop.max(max_arr.min(max_loop.saturating_mul(10)))
    }

    fn enter_error(&mut self, parts: &[&[u8]], status: i32) -> Result<(), Fail> {
        self.out_buf.clear();
        self.err_buf.clear();
        push_diag(&mut self.err_buf, parts)?;
        self.phase = Phase::Flush { out_charged: false, err_pos: 0, exit_code: status };
        Ok(())
    }

    fn append_out(&mut self, ctx: &CmdCtx<'_>, data: &[u8]) -> Result<(), Fail> {
        self.out_buf.try_append(data)?;
        if !ctx.fiber.out_len_ok(self.out_buf.len()) { return Err(Fail::Output); }
        Ok(())
    }

    fn append_line(&mut self, ctx: &CmdCtx<'_>, name: &[u8], line_num: u64, content: &[u8]) -> Result<(), Fail> {
        if self.show_filename() { self.out_buf.try_append(name)?; self.out_buf.try_append(b":")?; }
        if self.opts.line_number {
            let mut num = [0u8; 20];
            self.out_buf.try_append(fmt_u64(line_num, &mut num))?;
            self.out_buf.try_append(b":")?;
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

    fn add_patterns_from_chunks(&mut self, ctx: &CmdCtx<'_>, chunks: &KChunks) -> Result<(), Fail> {
        if chunks.is_empty() { return Ok(()); }
        let b = ctx.live_budget().clone();
        let max_arr = self.max_array(ctx);
        let mut cur = KBytes::new_in(&b);
        for slice in chunks.chunks() {
            for &c in slice {
                if c == b'\n' {
                    self.patterns.try_push(core::mem::replace(&mut cur, KBytes::new_in(&b)))?;
                    if self.patterns.len() as u64 > max_arr {
                        return Err(cmd_limit(&b, b"grep: ", b"array element", max_arr, "maxArrayElements"));
                    }
                } else { cur.try_push(c)?; }
            }
        }
        if chunks.chunks().last().and_then(|s| s.last().copied()) != Some(b'\n') {
            self.patterns.try_push(cur)?;
            if self.patterns.len() as u64 > max_arr {
                return Err(cmd_limit(&b, b"grep: ", b"array element", max_arr, "maxArrayElements"));
            }
        }
        Ok(())
    }

    fn start_scan(&self, ctx: &CmdCtx<'_>, idx: usize, name: KBytes, data: KChunks) -> InputScan {
        let b = ctx.live_budget();
        let stage = if !self.operands.is_empty() && self.matcher.prefilter.is_some() {
            ScanStage::Prefilter { chunk_idx: 0, offset: 0, tail: KBytes::new_in(b) }
        } else {
            ScanStage::CountNewlines { chunk_idx: 0, offset: 0, newlines: 0 }
        };
        InputScan {
            idx, name, data, stage, chunk_idx: 0, chunk_off: 0, line_buf: KBytes::new_in(b),
            reading_line: false, line_num: 1, selected_count: 0, match_count: 0, records: 0,
            match_work: 0, window: None, only_match: None,
        }
    }

    fn finish_input(&mut self, ctx: &CmdCtx<'_>, name: &[u8], selected: u64, count: u64, idx: usize) -> Result<(), Fail> {
        match self.opts.output {
            OutputMode::FilesNoMatch if selected == 0 => { self.out_buf.try_append(name)?; self.append_out(ctx, b"\n")?; }
            OutputMode::Count => {
                if self.show_filename() { self.out_buf.try_append(name)?; self.out_buf.try_append(b":")?; }
                let mut num = [0u8; 20];
                self.out_buf.try_append(fmt_u64(count, &mut num))?;
                self.append_out(ctx, b"\n")?;
            }
            _ => {}
        }
        self.phase = Phase::NextInput { idx: idx + 1 };
        Ok(())
    }

    fn done_phase(&self) -> Phase {
        let code = if self.had_error { 2 } else if self.any_selected { 0 } else { 1 };
        Phase::Flush { out_charged: false, err_pos: 0, exit_code: code }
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
                                let name = bytes_in(path, &b)?;
                                self.enter_error(&[&name, b": No such file or directory"], 2)?;
                                continue;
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
                        VfsPoll::Ready(Err(c)) => {
                            let name = bytes_in(self.pattern_files.get(pf_idx).map_or(b"".as_slice(), |p| p.as_slice()), &b)?;
                            let msg = if c == Code::IsDirectory { b": Is a directory".as_slice() } else { b": No such file or directory".as_slice() };
                            self.enter_error(&[&name, msg], 2)?;
                        }
                        VfsPoll::Ready(_) => {
                            let name = bytes_in(self.pattern_files.get(pf_idx).map_or(b"".as_slice(), |p| p.as_slice()), &b)?;
                            self.enter_error(&[&name, b": No such file or directory"], 2)?;
                        }
                    }
                }
                Phase::Compile => {
                    if self.patterns.is_empty() && !self.opts.invert_match && !matches!(self.opts.output, OutputMode::FilesNoMatch) {
                        return Ok(CmdPoll::Done(1));
                    }
                    if self.opts.mode == Mode::Perl && self.patterns.len() > 1 {
                        let first = self.patterns.first().map_or(b"".as_slice(), |p| p.as_slice());
                        if self.patterns.as_slice().iter().any(|p| p.as_slice() != first) {
                            self.enter_error(&[b"the -P option only supports a single pattern"], 2)?;
                            continue;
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
                        Err(bad) => { self.enter_error(&[b"invalid regular expression: ", &bad], 2)?; continue; }
                    }
                    let max_arr = self.max_array(ctx);
                    if self.operands.len() as u64 > max_arr {
                        return Err(cmd_limit(&b, b"grep: ", b"array element", max_arr, "maxArrayElements"));
                    }
                    self.phase = Phase::NextInput { idx: 0 };
                }
                Phase::NextInput { idx } => {
                    if self.operands.is_empty() {
                        if idx > 0 { self.phase = self.done_phase(); continue; }
                        let data = if self.stdin_used_by_pfile { KChunks::new_in(&b) } else {
                            if !self.ensure_stdin(ctx)? { self.phase = Phase::NextInput { idx }; return Ok(CmdPoll::Yield); }
                            self.stdin_cache.take().unwrap_or_else(|| KChunks::new_in(&b))
                        };
                        let scan = self.start_scan(ctx, idx, bytes_in(b"(standard input)", &b)?, data);
                        self.phase = Phase::Scan(scan);
                        continue;
                    }
                    let Some(op) = self.operands.get(idx) else { self.phase = self.done_phase(); continue; };
                    let op_bytes = op.as_slice();
                    if op_bytes == b"-" {
                        let data = if self.stdin_used_by_operand { KChunks::new_in(&b) } else {
                            if !self.ensure_stdin(ctx)? { self.phase = Phase::NextInput { idx }; return Ok(CmdPoll::Yield); }
                            self.stdin_used_by_operand = true;
                            self.stdin_cache.take().unwrap_or_else(|| KChunks::new_in(&b))
                        };
                        let scan = self.start_scan(ctx, idx, bytes_in(b"(standard input)", &b)?, data);
                        self.phase = Phase::Scan(scan);
                        continue;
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
                            let scan = self.start_scan(ctx, idx, name, chunks);
                            self.phase = Phase::Scan(scan);
                        }
                        VfsPoll::Ready(Err(Code::NoSpace)) => return Err(Fail::Mem(MemError::Ceiling)),
                        VfsPoll::Ready(Err(Code::IsDirectory)) => {
                            if !matches!(self.opts.output, OutputMode::Quiet) { push_diag(&mut self.err_buf, &[&name, b": Is a directory"])?; }
                            self.phase = Phase::NextInput { idx: idx + 1 };
                        }
                        VfsPoll::Ready(_) => {
                            self.had_error = true;
                            if !matches!(self.opts.output, OutputMode::Quiet) { push_diag(&mut self.err_buf, &[&name, b": No such file or directory"])?; }
                            self.phase = Phase::NextInput { idx: idx + 1 };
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
                                    return Err(cmd_limit(b, b"search: ", b"line", max_arr, "maxArrayElements"));
                                }
                            }
                        }
                    }
                    if end >= chunk.len() { *chunk_idx += 1; *offset = 0; } else { *offset = end; }
                    return Ok(None);
                }
                scan.match_work = scan.match_work.saturating_add(scan.data.len().div_ceil(1024));
                if scan.match_work > work_cap {
                    return Err(cmd_limit(b, b"search: ", b"matching work", work_cap, "maxLoopIterations"));
                }
                scan.stage = ScanStage::Lines;
                return Ok(None);
            }
            ScanStage::Lines => {}
        }

        if let Some(mut win) = scan.window.take() {
            let mut charge = |u| ctx.fiber.charge_work(u).map_err(|_| ());
            let res = self.matcher.regexes.as_mut_slice().get_mut(win.pat_idx)
                .map_or(Ok(Some(false)), |re| re.is_match_window(&scan.line_buf, &mut win.search, BYTE_CHUNK, b, &mut charge))
                .map_err(map_match_err)?;
            return match res {
                None => { scan.window = Some(win); Ok(None) }
                Some(true) => self.on_line_matched(ctx, scan, win.line_num, true, max_arr, b),
                Some(false) => {
                    if let Some(re) = self.matcher.regexes.as_slice().get(win.pat_idx + 1) {
                        win.pat_idx += 1;
                        win.search = re.start_match(b)?;
                        scan.window = Some(win);
                        Ok(None)
                    } else { self.on_line_matched(ctx, scan, win.line_num, false, max_arr, b) }
                }
            };
        }

        if let Some(om) = scan.only_match.take() {
            return self.step_only_matching(ctx, scan, om, max_arr, work_cap, b);
        }

        if !scan.reading_line { scan.line_buf.clear(); }
        let line_num = scan.line_num;
        let (mut borrowed, mut has_line) = (None, scan.reading_line);
        while let Some(chunk) = scan.data.chunks().nth(scan.chunk_idx) {
            if scan.chunk_off >= chunk.len() { scan.chunk_idx += 1; scan.chunk_off = 0; continue; }
            let rem = chunk.get(scan.chunk_off..).unwrap_or(b"");
            if let Some(rel) = rem.iter().position(|&c| c == b'\n') {
                if !scan.reading_line && scan.line_buf.is_empty() {
                    borrowed = Some((scan.chunk_idx, scan.chunk_off, scan.chunk_off + rel));
                } else if let Some(p) = rem.get(..rel) { scan.line_buf.try_extend_from_slice(p)?; }
                scan.chunk_off += rel + 1;
                if scan.chunk_off >= chunk.len() { scan.chunk_idx += 1; scan.chunk_off = 0; }
                scan.reading_line = false;
                has_line = true;
                break;
            }
            scan.line_buf.try_extend_from_slice(rem)?;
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
        scan.match_work = scan.match_work.saturating_add(1);
        if scan.match_work > work_cap {
            return Err(cmd_limit(b, b"search: ", b"matching work", work_cap, "maxLoopIterations"));
        }

        let only_mode = self.opts.only_matching && !self.opts.invert_match && matches!(self.opts.output, OutputMode::Lines | OutputMode::Count);
        let line_len = borrowed.map_or(scan.line_buf.len(), |(_, s, e)| e.saturating_sub(s));
        if only_mode || (line_len > LONG_LINE && !self.matcher.regexes.is_empty()) {
            if let Some((ci, s, e)) = borrowed {
                if let Some(sl) = scan.data.chunks().nth(ci).and_then(|c| c.get(s..e)) { scan.line_buf.try_extend_from_slice(sl)?; }
            }
            if only_mode {
                return self.step_only_matching(ctx, scan, OnlyMatchState { pos: 0, matched_any: false, line_num }, max_arr, work_cap, b);
            }
            if let Some(re) = self.matcher.regexes.first() {
                scan.window = Some(WindowState { pat_idx: 0, search: re.start_match(b)?, line_num });
                return Ok(None);
            }
        }

        let matched = if self.matcher.regexes.is_empty() { false } else {
            let line = borrowed.map_or(scan.line_buf.as_slice(), |(ci, s, e)| {
                scan.data.chunks().nth(ci).and_then(|c| c.get(s..e)).unwrap_or(b"")
            });
            let mut charge = |u| ctx.fiber.charge_work(u).map_err(|_| ());
            self.matcher.is_match_short(line, b, &mut charge).map_err(map_match_err)?
        };
        if matched ^ self.opts.invert_match {
            if matches!(self.opts.output, OutputMode::Lines) && !self.opts.only_matching {
                if let Some((ci, s, e)) = borrowed {
                    if let Some(sl) = scan.data.chunks().nth(ci).and_then(|c| c.get(s..e)) { scan.line_buf.try_extend_from_slice(sl)?; }
                }
            }
            return self.on_line_matched(ctx, scan, line_num, matched, max_arr, b);
        }
        Ok(None)
    }

    fn on_line_matched(&mut self, ctx: &CmdCtx<'_>, scan: &mut InputScan, line_num: u64, matched: bool, max_arr: u64, b: &Budget) -> Result<Option<CmdPoll>, Fail> {
        if !(matched ^ self.opts.invert_match) { return Ok(None); }
        self.any_selected = true;
        scan.selected_count += 1;
        match self.opts.output {
            OutputMode::Quiet => return Ok(Some(CmdPoll::Done(0))),
            OutputMode::FilesMatch => {
                self.out_buf.try_append(&scan.name)?;
                self.append_out(ctx, b"\n")?;
                self.phase = Phase::NextInput { idx: scan.idx + 1 };
            }
            OutputMode::FilesNoMatch => self.phase = Phase::NextInput { idx: scan.idx + 1 },
            OutputMode::Count => scan.match_count += 1,
            OutputMode::Lines => {
                if !self.opts.only_matching {
                    scan.records += 1;
                    if scan.records > max_arr {
                        return Err(cmd_limit(b, b"search: ", b"result", max_arr, "maxArrayElements"));
                    }
                    self.append_line(ctx, &scan.name, line_num, &scan.line_buf)?;
                }
                if self.opts.max_count.is_some_and(|m| scan.selected_count >= m) {
                    self.phase = Phase::NextInput { idx: scan.idx + 1 };
                }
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
            scan.match_work = scan.match_work.saturating_add(1);
            if scan.match_work > work_cap {
                return Err(cmd_limit(b, b"search: ", b"matching work", work_cap, "maxLoopIterations"));
            }
            if span.end > span.start {
                match self.opts.output {
                    OutputMode::Count => scan.match_count += 1,
                    OutputMode::Lines => {
                        scan.records += 1;
                        if scan.records > max_arr {
                            return Err(cmd_limit(b, b"search: ", b"result", max_arr, "maxArrayElements"));
                        }
                        self.append_line(ctx, &scan.name, om.line_num, scan.line_buf.get(span.start..span.end).unwrap_or(b""))?;
                    }
                    _ => {}
                }
            }
            if span.end > om.pos { om.pos = span.end; }
            else if om.pos >= scan.line_buf.len() { break; }
            else { om.pos += decode_scalar(&scan.line_buf, om.pos).1; }
        }
        if om.matched_any {
            self.any_selected = true;
            scan.selected_count += 1;
            if matches!(self.opts.output, OutputMode::Lines) && self.opts.max_count.is_some_and(|m| scan.selected_count >= m) {
                self.phase = Phase::NextInput { idx: scan.idx + 1 };
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fiber::{ExecResult, Fiber, HostReq, Opts, Status, Step};
    use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Op, Vfs};
    use crate::mem::{KRc, LimitId};
    use crate::shell::{Config, Shell, G_HOST_FS};

    const CEIL: u64 = 1 << 30;
    fn budget() -> Budget { crate::mem::testing::reset(CEIL); Budget::root(LimitId::HEADROOM, u64::MAX).unwrap() }
    fn mk_args(b: &Budget, list: &[&[u8]]) -> KVec<KBytes> {
        let mut out = KVec::new_in(b);
        for s in list { out.try_push(bytes_in(s, b).unwrap()).unwrap(); }
        out
    }
    fn parse_ok(list: &[&[u8]], forced: Mode) -> ParsedArgs {
        let b = budget();
        match parse_args(&mk_args(&b, list), forced, &b).unwrap() { ParseOutcome::Ok(p) => p, _ => panic!("expected Ok") }
    }
    fn parse_err(list: &[&[u8]], forced: Mode) -> (std::string::String, i32) {
        let b = budget();
        match parse_args(&mk_args(&b, list), forced, &b).unwrap() {
            ParseOutcome::Error(e, c) => (std::string::String::from_utf8(e.to_vec()).unwrap(), c),
            _ => panic!("expected Error"),
        }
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
        let p = parse_ok(&[b"-in", b"-ifpats.txt", b"-m2", b"--max-count=5", b"a.txt"], Mode::Basic);
        assert!(p.opts.ignore_case && p.opts.line_number && p.opts.max_count == Some(5));
        assert_eq!(p.pattern_files[0].as_slice(), b"pats.txt");
        assert_eq!(parse_ok(&[b"-E", b"-F", b"x"], Mode::Basic).opts.mode, Mode::Fixed);
        assert_eq!(parse_ok(&[b"-P", b"-E", b"x"], Mode::Basic).opts.mode, Mode::Extended);
        assert_eq!(parse_ok(&[b"-E", b"x"], Mode::Fixed).opts.mode, Mode::Fixed);
        assert_eq!(parse_ok(&[b"-qlLc", b"x"], Mode::Basic).opts.output, OutputMode::Quiet);
        assert_eq!(parse_ok(&[b"-lLc", b"x"], Mode::Basic).opts.output, OutputMode::FilesMatch);
        assert_eq!(parse_ok(&[b"-Lc", b"x"], Mode::Basic).opts.output, OutputMode::FilesNoMatch);
        assert_eq!(parse_ok(&[b"--", b"-v", b"-"], Mode::Basic).operands[0].as_slice(), b"-");
        assert_eq!(parse_err(&[], Mode::Basic), ("grep: missing pattern\n".into(), 2));
        for (argv, msg, code) in [
            (vec![b"-e".as_slice()], "grep: invalid option -- 'e'\n", 1),
            (vec![b"-m".as_slice()], "grep: invalid option -- 'm'\n", 1),
            (vec![b"-m1x".as_slice(), b"a"], "grep: invalid option -- 'm'\n", 1),
            (vec![b"-ie".as_slice(), b"a"], "grep: invalid option -- 'e'\n", 1),
            (vec![b"-f".as_slice()], "grep: option requires an argument -- 'f'\n", 2),
            (vec![b"--file".as_slice()], "grep: option '--file' requires an argument\n", 2),
            (vec![b"--bogus".as_slice(), b"a"], "grep: unrecognized option '--bogus'\n", 1),
            (vec![b"-r".as_slice(), b"a"], "grep: invalid option -- 'r'\n", 1),
            (vec![b"-A".as_slice(), b"1", b"a"], "grep: invalid option -- 'A'\n", 1),
            (vec![b"--include=*.txt".as_slice(), b"a"], "grep: unrecognized option '--include=*.txt'\n", 1),
        ] { assert_eq!(parse_err(&argv, Mode::Basic), (msg.into(), code)); }
        let b = budget();
        assert!(matches!(parse_args(&mk_args(&b, &[b"-i", b"--help", b"x"]), Mode::Basic, &b).unwrap(), ParseOutcome::Help));
        assert_eq!(parse_ok(&[b"--", b"--help"], Mode::Basic).patterns[0].as_slice(), b"--help");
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
        assert!(out.starts_with(b"grep - print lines that match patterns\n\nUsage: grep [OPTION]... PATTERN [FILE]...\n\nDescription:\n  Search for PATTERN in each FILE.\n"));
        assert!(out.ends_with(b"      --help               display this help and exit\n"));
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
        let (r1, o1, e1, _) = run(&sh, "grep -n needle a b", b"", 1_000_000);
        let (r2, o2, e2, yields) = run(&sh, "grep -n needle a b", b"", 1);
        assert!(yields > 10 && (r1.exit, o1, e1) == (r2.exit, o2, e2));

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
        let (r, _, e, _) = run(&sh_w, "grep ab big.txt", b"", 100_000);
        assert_eq!((r.exit, r.limit_name.as_deref(), e.as_slice()), (126, Some("maxLoopIterations"), b"bash: search: matching work limit exceeded (20)\n".as_slice()));
    }
}
