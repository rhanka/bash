use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes,
    KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply,
};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;
use crate::mem::{Budget, MemError};
use crate::util::bytes_in;
use core::cmp::Ordering;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "sort",
    kind: CommandKind::Standard,
    flags: &[
        "-r", "-n", "-u", "-f", "-h", "-V", "-d", "-M", "-b", "-s", "-c", "-k", "-t", "-o",
    ],
    start,
}];

const HELP: &str = "sort - sort lines of text files\n\nUsage: sort [OPTION]... [FILE]...\n\nDescription:\n  KEYDEF is F[.C][OPTS][,F[.C][OPTS]]\n    F is a field number (1-indexed)\n    C is a character position within the field (1-indexed)\n    OPTS can be: b d f h M n r V (per-key modifiers)\n\n  Examples:\n    -k1        sort by first field\n    -k2,2      sort by second field only\n    -k1.3      sort by first field starting at 3rd character\n    -k1,2n     sort by fields 1-2 numerically\n    -k2 -k1    sort by field 2, then by field 1\n\nOptions:\n  -b, --ignore-leading-blanks  ignore leading blanks\n  -d, --dictionary-order  consider only blanks and alphanumeric characters\n  -f, --ignore-case    fold lower case to upper case characters\n  -h, --human-numeric-sort  compare human readable numbers (e.g., 2K 1G)\n  -M, --month-sort     compare (unknown) < 'JAN' < ... < 'DEC'\n  -n, --numeric-sort   compare according to string numerical value\n  -r, --reverse        reverse the result of comparisons\n  -V, --version-sort   natural sort of (version) numbers within text\n  -c, --check          check for sorted input; do not sort\n  -o, --output=FILE    write result to FILE instead of stdout\n  -s, --stable         stabilize sort by disabling last-resort comparison\n  -u, --unique         output only unique lines\n  -k, --key=KEYDEF     sort via a key; KEYDEF gives location and type\n  -t, --field-separator=SEP  use SEP as field separator\n      --help           display this help and exit\n";

// Option bits. B is also a per-part key letter; the other bits are ordering options.
const B: u16 = 1;
const D: u16 = 2;
const F: u16 = 4;
const N: u16 = 8;
const H: u16 = 16;
const M: u16 = 32;
const V: u16 = 64;
const R: u16 = 128;
const S: u16 = 256;
const U: u16 = 512;
const C: u16 = 1024;
const ORDERING_FROM_GLOBAL: u16 = D | F | N | H | M | V | R;

#[derive(Clone, Copy)]
struct RawKey {
    f1: u32,
    c1: u32,
    start_b: bool,
    f2: Option<u32>,
    c2: u32,
    end_b: bool,
    has_letter: bool,
    opts: u16,
}

#[derive(Clone, Copy)]
struct EffKey {
    f1: u32,
    c1: u32,
    start_b: bool,
    f2: Option<u32>,
    c2: u32,
    end_b: bool,
    opts: u16,
}

struct Parsed {
    global: u16,
    keys: KVec<RawKey>,
    sep: Option<KBytes>,
    output: Option<KBytes>,
    operands: KVec<KBytes>,
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let parsed = match parse_args(ctx, &args)? {
        Ok(p) => p,
        Err(poll) => return Ok(poll),
    };
    let mut frame = SortFrame::new(parsed, ctx)?;
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn parse_num_field(s: &[u8], pos: &mut usize) -> Option<u32> {
    let mut val: u32 = 0;
    let mut any = false;
    while let Some(&b) = s.get(*pos) {
        if !b.is_ascii_digit() {
            break;
        }
        any = true;
        val = val.saturating_mul(10).saturating_add(u32::from(b - b'0'));
        *pos += 1;
    }
    any.then_some(val)
}

fn opt_bit(b: u8) -> Option<u16> {
    Some(match b {
        b'd' => D,
        b'f' => F,
        b'n' => N,
        b'h' => H,
        b'M' => M,
        b'V' => V,
        b'r' => R,
        _ => return None,
    })
}

/// Parses one `F[.C][OPTS]` part starting at `pos`; stops at a comma or at the end.
fn parse_key_part(s: &[u8], pos: &mut usize) -> Option<(u32, u32, bool, u16, bool)> {
    let f = parse_num_field(s, pos)?;
    let mut c: u32 = 0;
    if s.get(*pos) == Some(&b'.') {
        *pos += 1;
        c = parse_num_field(s, pos)?;
    }
    let (mut bflag, mut opts, mut letters) = (false, 0u16, false);
    while let Some(&ch) = s.get(*pos) {
        if ch == b'b' {
            bflag = true;
            letters = true;
            *pos += 1;
        } else if let Some(bit) = opt_bit(ch) {
            opts |= bit;
            letters = true;
            *pos += 1;
        } else {
            break;
        }
    }
    Some((f, c, bflag, opts, letters))
}

/// `KEYDEF` is `F[.C][OPTS][,F[.C][OPTS]]`; anything else (or an `F` of 0) is ignored.
fn parse_keydef(s: &[u8]) -> Option<RawKey> {
    let mut pos = 0usize;
    let (f1, c1, start_b, opts1, letters1) = parse_key_part(s, &mut pos)?;
    if f1 == 0 {
        return None;
    }
    let (f2, c2, end_b, opts2, letters2) = match s.get(pos) {
        None => (None, 0, false, 0, false),
        Some(&b',') => {
            pos += 1;
            let (f, c, bflag, opts, letters) = parse_key_part(s, &mut pos)?;
            if f == 0 {
                return None;
            }
            (Some(f), c, bflag, opts, letters)
        }
        Some(_) => return None,
    };
    if pos != s.len() {
        return None;
    }
    Some(RawKey {
        f1,
        c1,
        start_b,
        f2,
        c2,
        end_b,
        has_letter: letters1 || letters2,
        opts: opts1 | opts2,
    })
}

fn short_bit(b: u8) -> Option<u16> {
    Some(match b {
        b'b' => B,
        b'd' => D,
        b'f' => F,
        b'n' => N,
        b'h' => H,
        b'M' => M,
        b'V' => V,
        b'r' => R,
        b's' => S,
        b'u' => U,
        b'c' => C,
        _ => return None,
    })
}

fn long_bit(name: &[u8]) -> Option<u16> {
    let bit = if name == b"--ignore-leading-blanks" {
        B
    } else if name == b"--dictionary-order" {
        D
    } else if name == b"--ignore-case" {
        F
    } else if name == b"--numeric-sort" {
        N
    } else if name == b"--human-numeric-sort" {
        H
    } else if name == b"--month-sort" {
        M
    } else if name == b"--version-sort" {
        V
    } else if name == b"--reverse" {
        R
    } else if name == b"--stable" {
        S
    } else if name == b"--unique" {
        U
    } else if name == b"--check" {
        C
    } else {
        return None;
    };
    Some(bit)
}

#[inline(never)]
fn parse_args(
    ctx: &mut CmdCtx<'_>,
    args: &[KBytes],
) -> Result<Result<Parsed, CmdPoll>, Fail> {
    if support::wants_help(args) {
        return Ok(Err(support::help(ctx, HELP)?));
    }
    let budget = ctx.live_budget().clone();
    let (mut global, mut keys, mut sep, mut output) =
        (0u16, KVec::new_in(&budget), None, None);
    let mut operands = KVec::new_in(&budget);
    let mut i = 0usize;
    while i < args.len() {
        let Some(arg) = args.get(i).map(|a| a.as_slice()) else { break };
        if arg.starts_with(b"--") {
            let eq = arg.iter().position(|&c| c == b'=');
            let name = eq.map_or(arg, |p| arg.get(..p).unwrap_or(arg));
            if let Some(bit) = long_bit(name) {
                if eq.is_some() {
                    return Ok(Err(support::unknown_option(ctx, "sort", arg)?));
                }
                global |= bit;
            } else if name == b"--key" || name == b"--field-separator" || name == b"--output" {
                let value: Option<&[u8]> = match eq {
                    Some(p) => arg.get(p + 1..),
                    None => match args.get(i + 1) {
                        Some(next) => {
                            i += 1;
                            Some(next.as_slice())
                        }
                        None => None,
                    },
                };
                if let Some(v) = value {
                    if name == b"--key" {
                        if let Some(k) = parse_keydef(v) {
                            keys.try_push(k)?;
                        }
                    } else if name == b"--field-separator" {
                        if !v.is_empty() {
                            sep = Some(bytes_in(v, &budget)?);
                        }
                    } else if !v.is_empty() {
                        output = Some(bytes_in(v, &budget)?);
                    }
                }
            } else {
                return Ok(Err(support::unknown_option(ctx, "sort", arg)?));
            }
        } else if arg.len() >= 2
            && arg.first() == Some(&b'-')
            && arg.get(1).is_some_and(|&c| matches!(c, b'k' | b't' | b'o'))
        {
            let first = arg.get(1).copied().unwrap_or(0);
            let value: Option<&[u8]> = if arg.len() > 2 {
                arg.get(2..)
            } else {
                match args.get(i + 1) {
                    Some(next) => {
                        i += 1;
                        Some(next.as_slice())
                    }
                    None => None,
                }
            };
            if let Some(v) = value {
                if first == b'k' {
                    if let Some(k) = parse_keydef(v) {
                        keys.try_push(k)?;
                    }
                } else if first == b't' {
                    if !v.is_empty() {
                        sep = Some(bytes_in(v, &budget)?);
                    }
                } else if !v.is_empty() {
                    output = Some(bytes_in(v, &budget)?);
                }
            }
        } else if arg.len() >= 2 && arg.first() == Some(&b'-') {
            let cluster = arg.get(1..).unwrap_or(b"");
            let mut bad = false;
            for &c in cluster {
                match short_bit(c) {
                    Some(bit) => global |= bit,
                    None => {
                        bad = true;
                        break;
                    }
                }
            }
            if bad {
                return Ok(Err(support::unknown_option(ctx, "sort", arg)?));
            }
        } else {
            operands.try_push(bytes_in(arg, &budget)?)?;
        }
        i += 1;
    }
    Ok(Ok(Parsed { global, keys, sep, output, operands }))
}

fn is_blank(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// Length in bytes of the character at `pos`: one UTF-8 scalar, or one byte when invalid.
fn char_len(line: &[u8], pos: usize) -> usize {
    let Some(&b) = line.get(pos) else { return 0 };
    if b < 0x80 {
        return 1;
    }
    let want = match b {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return 1,
    };
    match line.get(pos..pos + want) {
        Some(slice) => match core::str::from_utf8(slice) {
            Ok(s) if s.chars().count() == 1 => want,
            _ => 1,
        },
        None => 1,
    }
}

fn advance_chars(line: &[u8], mut pos: usize, mut count: u32) -> usize {
    while count > 0 && pos < line.len() {
        pos += char_len(line, pos);
        count -= 1;
    }
    pos
}

fn skip_blanks(line: &[u8], mut pos: usize) -> usize {
    while line.get(pos).is_some_and(|&b| is_blank(b)) {
        pos += 1;
    }
    pos
}

/// First blank at or after `from` that follows a non-blank at or after `from`.
fn blank_boundary(line: &[u8], from: usize) -> Option<usize> {
    let mut seen_nonblank = false;
    let mut j = from;
    while let Some(&b) = line.get(j) {
        if is_blank(b) {
            if seen_nonblank {
                return Some(j);
            }
        } else {
            seen_nonblank = true;
        }
        j += 1;
    }
    None
}

fn find_sep(line: &[u8], from: usize, sep: &[u8]) -> Option<usize> {
    if sep.is_empty() || from > line.len() {
        return None;
    }
    let mut i = from;
    while i + sep.len() <= line.len() {
        if line.get(i..i + sep.len()) == Some(sep) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Start byte of 1-indexed field `field`, or the line length when the field is absent.
fn field_start(line: &[u8], field: u32, sep: Option<&[u8]>) -> usize {
    if field <= 1 {
        return 0;
    }
    match sep {
        Some(s) => {
            let mut pos = 0usize;
            let mut done = 1u32;
            while done < field {
                match find_sep(line, pos, s) {
                    Some(at) => {
                        pos = at + s.len();
                        done += 1;
                    }
                    None => return line.len(),
                }
            }
            pos
        }
        None => {
            let mut pos = 0usize;
            let mut done = 1u32;
            while done < field {
                match blank_boundary(line, pos) {
                    Some(at) => {
                        pos = at;
                        done += 1;
                    }
                    None => return line.len(),
                }
            }
            pos
        }
    }
}

/// End byte (exclusive) of 1-indexed field `field`.
fn field_end(line: &[u8], field: u32, sep: Option<&[u8]>) -> usize {
    match sep {
        Some(s) => {
            let start = field_start(line, field, sep);
            find_sep(line, start, s).unwrap_or(line.len())
        }
        None => {
            let start = field_start(line, field, sep);
            blank_boundary(line, start).unwrap_or(line.len())
        }
    }
}

fn key_bounds(line: &[u8], key: &EffKey, sep: Option<&[u8]>) -> (usize, usize) {
    let len = line.len();
    let mut start = field_start(line, key.f1, sep);
    if key.start_b {
        start = skip_blanks(line, start);
    }
    start = advance_chars(line, start, key.c1.saturating_sub(1));
    let end = match key.f2 {
        None => len,
        Some(f2) if key.c2 == 0 => field_end(line, f2, sep),
        Some(f2) => {
            let mut p = field_start(line, f2, sep);
            if key.end_b {
                p = skip_blanks(line, p);
            }
            advance_chars(line, p, key.c2).min(len)
        }
    };
    if end <= start { (start, start) } else { (start, end) }
}

fn key_slice<'a>(line: &'a [u8], key: &EffKey, sep: Option<&[u8]>) -> &'a [u8] {
    let (s, e) = key_bounds(line, key, sep);
    line.get(s..e).unwrap_or(b"")
}

struct Num<'a> {
    neg: bool,
    int: &'a [u8],
    frac: &'a [u8],
    any: bool,
    end: usize,
}

fn parse_num(s: &[u8]) -> Num<'_> {
    let mut i = skip_blanks(s, 0);
    let neg = s.get(i) == Some(&b'-');
    if neg {
        i += 1;
    }
    let istart = i;
    while s.get(i).is_some_and(|b| b.is_ascii_digit()) {
        i += 1;
    }
    let int = s.get(istart..i).unwrap_or(b"");
    let mut frac: &[u8] = b"";
    if s.get(i) == Some(&b'.') {
        i += 1;
        let fstart = i;
        while s.get(i).is_some_and(|b| b.is_ascii_digit()) {
            i += 1;
        }
        frac = s.get(fstart..i).unwrap_or(b"");
    }
    Num { neg, int, frac, any: !int.is_empty() || !frac.is_empty(), end: i }
}

fn trim_zeroes(digits: &[u8]) -> &[u8] {
    let mut i = 0;
    while digits.get(i) == Some(&b'0') {
        i += 1;
    }
    digits.get(i..).unwrap_or(b"")
}

fn cmp_num(a: &Num<'_>, b: &Num<'_>) -> Ordering {
    let (az, bz) = (!a.any || trim_zeroes(a.int).is_empty() && a.frac.iter().all(|&d| d == b'0'),
        !b.any || trim_zeroes(b.int).is_empty() && b.frac.iter().all(|&d| d == b'0'));
    if az && bz {
        return Ordering::Equal;
    }
    if az {
        return if b.neg { Ordering::Greater } else { Ordering::Less };
    }
    if bz {
        return if a.neg { Ordering::Less } else { Ordering::Greater };
    }
    if a.neg != b.neg {
        return if a.neg { Ordering::Less } else { Ordering::Greater };
    }
    let (ai, bi) = (trim_zeroes(a.int), trim_zeroes(b.int));
    let mag = ai.len().cmp(&bi.len()).then_with(|| ai.cmp(bi)).then_with(|| {
        let n = a.frac.len().max(b.frac.len());
        let mut k = 0;
        while k < n {
            let da = a.frac.get(k).copied().unwrap_or(b'0');
            let db = b.frac.get(k).copied().unwrap_or(b'0');
            if da != db {
                return da.cmp(&db);
            }
            k += 1;
        }
        Ordering::Equal
    });
    if a.neg { mag.reverse() } else { mag }
}

fn is_zero_num(n: &Num<'_>) -> bool {
    !n.any || trim_zeroes(n.int).is_empty() && n.frac.iter().all(|&d| d == b'0')
}

fn cmp_human(a: &[u8], b: &[u8]) -> Ordering {
    let (na, nb) = (parse_num(a), parse_num(b));
    let rank = |n: &Num<'_>, s: &[u8]| -> i32 {
        if is_zero_num(n) {
            return 0;
        }
        let r = match s.get(n.end).copied().unwrap_or(0) {
            b'K' | b'k' => 1,
            b'M' => 2,
            b'G' => 3,
            b'T' => 4,
            b'P' => 5,
            b'E' => 6,
            b'Z' => 7,
            b'Y' => 8,
            b'R' => 9,
            b'Q' => 10,
            _ => 0,
        };
        if n.neg { -r } else { r }
    };
    rank(&na, a).cmp(&rank(&nb, b)).then_with(|| cmp_num(&na, &nb))
}

fn month_rank(s: &[u8]) -> u8 {
    let start = skip_blanks(s, 0);
    let months: [&[u8]; 12] = [
        b"JAN", b"FEB", b"MAR", b"APR", b"MAY", b"JUN", b"JUL", b"AUG", b"SEP", b"OCT", b"NOV",
        b"DEC",
    ];
    for (idx, m) in months.iter().enumerate() {
        let mut ok = true;
        for (k, &want) in m.iter().enumerate() {
            match s.get(start + k) {
                Some(&c) if c.to_ascii_uppercase() == want => {}
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            return (idx + 1) as u8;
        }
    }
    0
}

fn ver_weight(s: &[u8], i: usize) -> u32 {
    match s.get(i) {
        None => 1,
        Some(&c) if c.is_ascii_digit() => 2,
        Some(&b'~') => 0,
        Some(&c) if c.is_ascii_alphabetic() => 1000 + u32::from(c),
        Some(&c) => 2000 + u32::from(c),
    }
}

fn cmp_version_scan(a: &[u8], b: &[u8]) -> Ordering {
    let (mut i, mut j) = (0usize, 0usize);
    loop {
        loop {
            let (wa, wb) = (ver_weight(a, i), ver_weight(b, j));
            if wa != wb {
                return wa.cmp(&wb);
            }
            if i >= a.len() && j >= b.len() {
                return Ordering::Equal;
            }
            let da = a.get(i).is_some_and(|c| c.is_ascii_digit());
            let db = b.get(j).is_some_and(|c| c.is_ascii_digit());
            if da && db {
                break;
            }
            i += 1;
            j += 1;
        }
        while a.get(i) == Some(&b'0') {
            i += 1;
        }
        while b.get(j) == Some(&b'0') {
            j += 1;
        }
        let (sa, sb) = (i, j);
        while a.get(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        while b.get(j).is_some_and(|c| c.is_ascii_digit()) {
            j += 1;
        }
        let (ra, rb) = (a.get(sa..i).unwrap_or(b""), b.get(sb..j).unwrap_or(b""));
        let c = ra.len().cmp(&rb.len()).then_with(|| ra.cmp(rb));
        if c != Ordering::Equal {
            return c;
        }
    }
}

fn version_prefix_end(s: &[u8]) -> usize {
    let mut end = s.len();
    loop {
        let mut dot: Option<usize> = None;
        let mut i = 0;
        while i < end {
            if s.get(i) == Some(&b'.') {
                let rest = s.get(i + 1..end).unwrap_or(b"");
                let first_ok = rest
                    .first()
                    .is_some_and(|&c| c.is_ascii_alphabetic() || c == b'~');
                let rest_ok = rest.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'~');
                if first_ok && rest_ok {
                    dot = Some(i);
                }
            }
            i += 1;
        }
        match dot {
            Some(d) => end = d,
            None => return end,
        }
    }
}

fn version_category(s: &[u8]) -> u8 {
    if s.is_empty() {
        0
    } else if s == b"." {
        1
    } else if s == b".." {
        2
    } else if s.first() == Some(&b'.') {
        3
    } else {
        4
    }
}

fn cmp_version(a: &[u8], b: &[u8]) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (ca, cb) = (version_category(a), version_category(b));
    if ca != cb {
        return ca.cmp(&cb);
    }
    if ca < 3 {
        return Ordering::Equal;
    }
    let pa = a.get(..version_prefix_end(a)).unwrap_or(b"");
    let pb = b.get(..version_prefix_end(b)).unwrap_or(b"");
    let c = cmp_version_scan(pa, pb);
    if c != Ordering::Equal {
        return c;
    }
    cmp_version_scan(a, b)
}

fn transformed(key: &[u8], opts: u16, budget: &Budget) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(budget);
    for &c in key {
        if opts & D != 0 && !(is_blank(c) || c.is_ascii_alphanumeric()) {
            continue;
        }
        out.try_push(if opts & F != 0 { c.to_ascii_uppercase() } else { c })?;
    }
    Ok(out)
}

fn cmp_typed(sa: &[u8], sb: &[u8], opts: u16) -> Ordering {
    if opts & M != 0 {
        month_rank(sa).cmp(&month_rank(sb))
    } else if opts & H != 0 {
        cmp_human(sa, sb)
    } else if opts & V != 0 {
        cmp_version(sa, sb)
    } else if opts & N != 0 {
        cmp_num(&parse_num(sa), &parse_num(sb))
    } else {
        sa.cmp(sb)
    }
}

fn cmp_key(a: &[u8], b: &[u8], opts: u16, budget: &Budget) -> Result<Ordering, Fail> {
    if opts & (D | F) != 0 {
        let owned_a = transformed(a, opts, budget)?;
        let owned_b = transformed(b, opts, budget)?;
        Ok(cmp_typed(owned_a.as_slice(), owned_b.as_slice(), opts))
    } else {
        Ok(cmp_typed(a, b, opts))
    }
}

fn cmp_lines(
    a: &[u8],
    b: &[u8],
    keys: &[EffKey],
    sep: Option<&[u8]>,
    global_reverse: bool,
    last_resort: bool,
    budget: &Budget,
) -> Result<Ordering, Fail> {
    for key in keys {
        let c = cmp_key(&key_slice(a, key, sep), &key_slice(b, key, sep), key.opts, budget)?;
        let c = if key.opts & R != 0 { c.reverse() } else { c };
        if c != Ordering::Equal {
            return Ok(c);
        }
    }
    if last_resort {
        let c = a.cmp(b);
        return Ok(if global_reverse { c.reverse() } else { c });
    }
    Ok(Ordering::Equal)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Read,
    Check,
    Sort,
    Unique,
    BuildOut,
    WriteFile,
    WriteStdout,
    Done,
}

struct SortFrame {
    budget: Budget,
    global: u16,
    keys: KVec<EffKey>,
    sep: Option<KBytes>,
    output: Option<KBytes>,
    operands: KVec<KBytes>,
    lines: KVec<KBytes>,
    phase: Phase,
    status: i32,
    read_cursor: usize,
    read_in_flight: Option<VfsAccess>,
    stdin_taken: bool,
    check_idx: usize,
    sorted: KVec<u32>,
    aux: KVec<u32>,
    ranges: KVec<(u32, u32)>,
    kept: KVec<u32>,
    use_kept: bool,
    width: usize,
    lo: usize,
    mid: usize,
    hi: usize,
    merge_i: usize,
    merge_j: usize,
    merge_k: usize,
    copying: bool,
    copy_pos: usize,
    unique_pos: usize,
    unique_prev: u32,
    unique_has_prev: bool,
    out_buf: KBytes,
    build_pos: usize,
    build_since_yield: usize,
    write_in_flight: Option<VfsAccess>,
    write_pos: usize,
    write_off: usize,
    since_yield: u32,
    since_charge: u32,
}

impl SortFrame {
    fn new(parsed: Parsed, ctx: &CmdCtx<'_>) -> Result<Self, Fail> {
        let budget = ctx.live_budget().clone();
        let mut keys = KVec::with_capacity_in(parsed.keys.len().max(1), &budget)?;
        if parsed.keys.is_empty() {
            keys.try_push(EffKey {
                f1: 1,
                c1: 1,
                start_b: parsed.global & B != 0,
                f2: None,
                c2: 0,
                end_b: false,
                opts: parsed.global & ORDERING_FROM_GLOBAL,
            })?;
        }
        for raw in parsed.keys.as_slice() {
            let inherits = !raw.has_letter;
            keys.try_push(EffKey {
                f1: raw.f1,
                c1: if raw.c1 == 0 { 1 } else { raw.c1 },
                start_b: raw.start_b || (inherits && parsed.global & B != 0),
                f2: raw.f2,
                c2: raw.c2,
                end_b: raw.end_b || (inherits && parsed.global & B != 0),
                opts: if inherits {
                    parsed.global & ORDERING_FROM_GLOBAL
                } else {
                    raw.opts
                },
            })?;
        }
        Ok(Self {
            budget: budget.clone(),
            global: parsed.global,
            keys,
            sep: parsed.sep,
            output: parsed.output,
            operands: parsed.operands,
            lines: KVec::new_in(&budget),
            phase: Phase::Read,
            status: 0,
            read_cursor: 0,
            read_in_flight: None,
            stdin_taken: false,
            check_idx: 1,
            sorted: KVec::new_in(&budget),
            aux: KVec::new_in(&budget),
            ranges: KVec::new_in(&budget),
            kept: KVec::new_in(&budget),
            use_kept: false,
            width: 1,
            lo: 0,
            mid: 0,
            hi: 0,
            merge_i: 0,
            merge_j: 0,
            merge_k: 0,
            copying: false,
            copy_pos: 0,
            unique_pos: 0,
            unique_prev: 0,
            unique_has_prev: false,
            out_buf: KBytes::new_in(&budget),
            build_pos: 0,
            build_since_yield: 0,
            write_in_flight: None,
            write_pos: 0,
            write_off: 0,
            since_yield: 0,
            since_charge: 0,
        })
    }

    fn sep(&self) -> Option<&[u8]> {
        self.sep.as_ref().map(|s| s.as_slice())
    }

    fn last_resort(&self) -> bool {
        self.global & (S | U) == 0
    }

    /// True when 1 024 comparisons have passed and the caller must yield now.
    fn yield_due(&mut self, ctx: &mut CmdCtx<'_>) -> bool {
        if self.since_yield >= 1024 {
            self.since_yield = 0;
            ctx.should_yield()
        } else {
            false
        }
    }

    fn after_cmp(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        self.since_yield += 1;
        self.since_charge += 1;
        if self.since_charge >= 64 {
            self.since_charge = 0;
            ctx.charge_work(1)?;
        }
        Ok(())
    }

    fn cmp_at(&self, ia: u32, ib: u32, last_resort: bool) -> Result<Ordering, Fail> {
        let a = self.lines.get(ia as usize).map(|l| l.as_slice()).unwrap_or(b"");
        let b = self.lines.get(ib as usize).map(|l| l.as_slice()).unwrap_or(b"");
        cmp_lines(a, b, self.keys.as_slice(), self.sep(), self.global & R != 0, last_resort, &self.budget)
    }

    fn range_at(&self, line_idx: u32, key_idx: usize) -> (usize, usize) {
        let stride = self.keys.len().max(1);
        let at = (line_idx as usize).saturating_mul(stride).saturating_add(key_idx);
        let (s, e) = self.ranges.get(at).copied().unwrap_or((0, 0));
        (s as usize, e as usize)
    }

    fn cmp_at_ranges(&self, ia: u32, ib: u32, last_resort: bool) -> Result<Ordering, Fail> {
        let a = self.lines.get(ia as usize).map(|l| l.as_slice()).unwrap_or(b"");
        let b = self.lines.get(ib as usize).map(|l| l.as_slice()).unwrap_or(b"");
        for (ki, key) in self.keys.as_slice().iter().enumerate() {
            let (sa, ea) = self.range_at(ia, ki);
            let (sb, eb) = self.range_at(ib, ki);
            let ka = a.get(sa..ea).unwrap_or(b"");
            let kb = b.get(sb..eb).unwrap_or(b"");
            let c = cmp_key(ka, kb, key.opts, &self.budget)?;
            let c = if key.opts & R != 0 { c.reverse() } else { c };
            if c != Ordering::Equal {
                return Ok(c);
            }
        }
        if last_resort {
            let c = a.cmp(b);
            return Ok(if self.global & R != 0 { c.reverse() } else { c });
        }
        Ok(Ordering::Equal)
    }

    fn order_len(&self) -> usize {
        if self.use_kept { self.kept.len() } else { self.sorted.len() }
    }

    fn order_at(&self, pos: usize) -> u32 {
        let v = if self.use_kept { &self.kept } else { &self.sorted };
        v.get(pos).copied().unwrap_or(0)
    }

    fn push_body_lines(&mut self, body: &[u8]) -> Result<(), Fail> {
        let mut start = 0usize;
        for i in 0..body.len() {
            if body.get(i) == Some(&b'\n') {
                let line = body.get(start..i).unwrap_or(b"");
                self.lines.try_push(bytes_in(line, &self.budget)?)?;
                start = i + 1;
            }
        }
        if start < body.len() {
            let line = body.get(start..).unwrap_or(b"");
            self.lines.try_push(bytes_in(line, &self.budget)?)?;
        }
        Ok(())
    }

    fn take_stdin(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let budget = self.budget.clone();
        let data = core::mem::replace(ctx.stdin(), KChunks::new_in(&budget));
        ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64))?;
        let mut body = KBytes::new_in(&budget);
        for chunk in data.chunks() {
            body.try_extend_from_slice(chunk)?;
        }
        self.push_body_lines(body.as_slice())
    }

    fn file_error(&self, ctx: &mut CmdCtx<'_>, operand: &[u8]) -> Result<CmdPoll, Fail> {
        let mut text = KBytes::new_in(&self.budget);
        text.try_extend_from_slice(operand)?;
        text.try_extend_from_slice(b": No such file or directory")?;
        support::usage_error(ctx, "sort", text.as_slice(), 1)
    }

    fn setup_run(&mut self) {
        let n = self.sorted.len();
        self.mid = self.lo.saturating_add(self.width).min(n);
        self.hi = self.lo.saturating_add(self.width.saturating_mul(2)).min(n);
        self.merge_i = self.lo;
        self.merge_j = self.mid;
        self.merge_k = self.lo;
        self.copying = false;
        self.copy_pos = self.lo;
    }

    fn begin_sort(&mut self) -> Result<(), Fail> {
        let n = self.lines.len();
        self.ranges.clear();
        for li in 0..n {
            let line = self.lines.get(li).map(|l| l.as_slice()).unwrap_or(b"");
            for key in self.keys.as_slice() {
                let (s, e) = key_bounds(line, key, self.sep());
                self.ranges.try_push((
                    u32::try_from(s).unwrap_or(u32::MAX),
                    u32::try_from(e).unwrap_or(u32::MAX),
                ))?;
            }
        }
        self.sorted.clear();
        for v in 0..n {
            self.sorted.try_push(v as u32)?;
        }
        self.aux.clear();
        self.aux.try_resize(n, 0)?;
        self.width = 1;
        self.lo = 0;
        if n > 1 {
            self.setup_run();
            self.phase = Phase::Sort;
        } else {
            self.phase = Phase::Unique;
        }
        Ok(())
    }

    fn step_read(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: &mut Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if self.operands.is_empty() {
                if self.stdin_taken {
                    return self.finish_read(ctx).map(|_| None);
                }
                if ctx.should_yield() {
                    return Ok(Some(CmdPoll::Yield));
                }
                self.take_stdin(ctx)?;
                self.stdin_taken = true;
                return self.finish_read(ctx).map(|_| None);
            }
            if self.read_cursor >= self.operands.len() {
                return self.finish_read(ctx).map(|_| None);
            }
            if let Some(vfs) = self.read_in_flight.as_mut() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(Some(p)),
                    VfsPoll::Ready(reply) => {
                        self.read_in_flight = None;
                        match reply {
                            Ok(VfsReply::Bytes(data)) => {
                                ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64))?;
                                let mut body = KBytes::new_in(&self.budget);
                                for chunk in data.chunks() {
                                    body.try_extend_from_slice(chunk)?;
                                }
                                self.push_body_lines(body.as_slice())?;
                                self.read_cursor += 1;
                            }
                            Ok(_) => {
                                let op = self.operand_at(self.read_cursor);
                                return Ok(Some(self.file_error(ctx, op.as_slice())?));
                            }
                            Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                            Err(_) => {
                                let op = self.operand_at(self.read_cursor);
                                return Ok(Some(self.file_error(ctx, op.as_slice())?));
                            }
                        }
                    }
                }
                continue;
            }
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            let op = self.operand_at(self.read_cursor);
            if op.as_slice() == b"-" {
                self.take_stdin(ctx)?;
                self.read_cursor += 1;
                continue;
            }
            if op.is_empty() || op.as_slice().contains(&0) {
                return Ok(Some(self.file_error(ctx, op.as_slice())?));
            }
            self.read_in_flight = Some(VfsAccess::read_all(ctx, op.as_slice(), u64::MAX)?);
        }
    }

    fn operand_at(&self, idx: usize) -> KBytes {
        let slice = self.operands.get(idx).map(|o| o.as_slice()).unwrap_or(b"");
        bytes_in(slice, &self.budget).unwrap_or_else(|_| KBytes::new_in(&self.budget))
    }

    fn finish_read(&mut self, _ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        if self.global & C != 0 {
            self.phase = Phase::Check;
            Ok(())
        } else {
            self.begin_sort()
        }
    }
}

impl SortFrame {
    fn step_check(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        let last_resort = self.last_resort();
        while self.check_idx < self.lines.len() {
            if self.yield_due(ctx) {
                return Ok(Some(CmdPoll::Yield));
            }
            let c = self.cmp_at(
                (self.check_idx - 1) as u32,
                self.check_idx as u32,
                last_resort,
            )?;
            self.after_cmp(ctx)?;
            let disorder = c == Ordering::Greater
                || (self.global & U != 0 && c == Ordering::Equal);
            if disorder {
                let name = self.operands.first().map(|o| o.as_slice()).unwrap_or(b"-");
                let line = self
                    .lines
                    .get(self.check_idx)
                    .map(|l| l.as_slice())
                    .unwrap_or(b"");
                let mut text = KBytes::new_in(&self.budget);
                text.try_extend_from_slice(name)?;
                text.try_push(b':')?;
                let mut buf = [0u8; 20];
                text.try_extend_from_slice(support::fmt_u64(self.check_idx as u64 + 1, &mut buf))?;
                text.try_extend_from_slice(b": disorder: ")?;
                text.try_extend_from_slice(line)?;
                return Ok(Some(support::usage_error(ctx, "sort", text.as_slice(), 1)?));
            }
            self.check_idx += 1;
        }
        self.status = 0;
        self.phase = Phase::Done;
        Ok(Some(CmdPoll::Done(0)))
    }

    fn aux_set(&mut self, pos: usize, v: u32) {
        if let Some(slot) = self.aux.as_mut_slice().get_mut(pos) {
            *slot = v;
        }
    }

    fn step_sort(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        let n = self.sorted.len();
        let last_resort = self.last_resort();
        while self.width < n {
            while self.lo < n {
                while !self.copying {
                    if self.merge_i < self.mid && self.merge_j < self.hi {
                        if self.yield_due(ctx) {
                            return Ok(Some(CmdPoll::Yield));
                        }
                        let (ia, ib) = (
                            self.sorted.get(self.merge_i).copied().unwrap_or(0),
                            self.sorted.get(self.merge_j).copied().unwrap_or(0),
                        );
                        let c = self.cmp_at_ranges(ia, ib, last_resort)?;
                        self.after_cmp(ctx)?;
                        if self.yield_due(ctx) {
                            return Ok(Some(CmdPoll::Yield));
                        }
                        if c != Ordering::Greater {
                            self.aux_set(self.merge_k, ia);
                            self.merge_i += 1;
                        } else {
                            self.aux_set(self.merge_k, ib);
                            self.merge_j += 1;
                        }
                        self.merge_k += 1;
                    } else if self.merge_i < self.mid {
                        let v = self.sorted.get(self.merge_i).copied().unwrap_or(0);
                        self.aux_set(self.merge_k, v);
                        self.merge_i += 1;
                        self.merge_k += 1;
                    } else if self.merge_j < self.hi {
                        let v = self.sorted.get(self.merge_j).copied().unwrap_or(0);
                        self.aux_set(self.merge_k, v);
                        self.merge_j += 1;
                        self.merge_k += 1;
                    } else {
                        self.copying = true;
                        self.copy_pos = self.lo;
                    }
                }
                while self.copy_pos < self.hi {
                    let v = self.aux.get(self.copy_pos).copied().unwrap_or(0);
                    if let Some(slot) = self.sorted.as_mut_slice().get_mut(self.copy_pos) {
                        *slot = v;
                    }
                    self.copy_pos += 1;
                    if self.copy_pos % 4096 == 0 && ctx.should_yield() {
                        return Ok(Some(CmdPoll::Yield));
                    }
                }
                self.lo = self.hi;
                if self.lo < n {
                    self.setup_run();
                }
            }
            self.width = self.width.saturating_mul(2);
            self.lo = 0;
            if self.width < n {
                self.setup_run();
            }
        }
        self.phase = Phase::Unique;
        Ok(None)
    }

    fn step_unique(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        if self.global & U != 0 {
            if self.unique_pos == 0 && !self.unique_has_prev && self.kept.is_empty() {
                self.use_kept = true;
            }
            while self.unique_pos < self.sorted.len() {
                if self.yield_due(ctx) {
                    return Ok(Some(CmdPoll::Yield));
                }
                let cur = self.sorted.get(self.unique_pos).copied().unwrap_or(0);
                let keep = if !self.unique_has_prev {
                    true
                } else {
                    let c = self.cmp_at_ranges(self.unique_prev, cur, false)?;
                    self.after_cmp(ctx)?;
                    c != Ordering::Equal
                };
                if keep {
                    self.kept.try_push(cur)?;
                    self.unique_prev = cur;
                    self.unique_has_prev = true;
                }
                self.unique_pos += 1;
            }
        }
        self.begin_output(ctx)
    }

    fn begin_output(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        if self.output.is_some() {
            self.out_buf.clear();
            self.build_pos = 0;
            self.build_since_yield = 0;
            self.phase = Phase::BuildOut;
            return Ok(None);
        }
        let mut total: u64 = 0;
        for pos in 0..self.order_len() {
            let idx = self.order_at(pos) as usize;
            let len = self.lines.get(idx).map(|l| l.len()).unwrap_or(0) as u64;
            total = total.saturating_add(len).saturating_add(1);
        }
        if !ctx.fiber.out_len_ok(total) {
            return Err(Fail::Output);
        }
        if total > 0 {
            ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64))?;
        }
        self.write_pos = 0;
        self.write_off = 0;
        self.phase = Phase::WriteStdout;
        Ok(None)
    }

    fn step_build_out(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        while self.build_pos < self.order_len() {
            let idx = self.order_at(self.build_pos) as usize;
            let line = self.lines.get(idx).map(|l| l.as_slice()).unwrap_or(b"");
            self.out_buf.try_extend_from_slice(line)?;
            self.out_buf.try_push(b'\n')?;
            self.build_pos += 1;
            self.build_since_yield += line.len() + 1;
            if self.build_since_yield >= 16_384 {
                self.build_since_yield = 0;
                if ctx.should_yield() {
                    return Ok(Some(CmdPoll::Yield));
                }
            }
        }
        let total = self.out_buf.len() as u64;
        if total > 0 {
            ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64))?;
        }
        self.phase = Phase::WriteFile;
        Ok(None)
    }

    fn write_error(
        &self,
        ctx: &mut CmdCtx<'_>,
        file: &[u8],
        code: Code,
    ) -> Result<CmdPoll, Fail> {
        let what: &[u8] = match code {
            Code::IsDirectory => b"Is a directory",
            Code::NotDirectory => b"Not a directory",
            Code::Permission | Code::ReadOnly => b"Permission denied",
            _ => b"No such file or directory",
        };
        let mut text = KBytes::new_in(&self.budget);
        text.try_extend_from_slice(file)?;
        text.try_extend_from_slice(b": ")?;
        text.try_extend_from_slice(what)?;
        support::usage_error(ctx, "sort", text.as_slice(), 1)
    }

    fn step_write_file(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: &mut Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        let file_owned = match self.output.as_ref() {
            Some(f) => bytes_in(f.as_slice(), &self.budget)?,
            None => {
                self.phase = Phase::Done;
                self.status = 0;
                return Ok(Some(CmdPoll::Done(0)));
            }
        };
        let file = file_owned.as_slice();
        if file.contains(&0) {
            return Ok(Some(self.write_error(ctx, file, Code::Invalid)?));
        }
        if self.write_in_flight.is_none() {
            self.write_in_flight = Some(VfsAccess::write_all(
                ctx,
                file,
                self.out_buf.as_slice(),
                false,
                true,
                None,
                None,
            )?);
        }
        if let Some(vfs) = self.write_in_flight.as_mut() {
            match vfs.poll(ctx, outcome.take())? {
                VfsPoll::Pending(p) => return Ok(Some(p)),
                VfsPoll::Ready(reply) => {
                    self.write_in_flight = None;
                    return match reply {
                        Ok(_) => {
                            self.phase = Phase::Done;
                            self.status = 0;
                            Ok(Some(CmdPoll::Done(0)))
                        }
                        Err(Code::NoSpace) => Err(Fail::Mem(MemError::Ceiling)),
                        Err(code) => Ok(Some(self.write_error(ctx, file, code)?)),
                    };
                }
            }
        }
        Ok(None)
    }

    fn step_write_stdout(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        while self.write_pos < self.order_len() {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            let idx = self.order_at(self.write_pos) as usize;
            let line = self.lines.get(idx).map(|l| l.as_slice()).unwrap_or(b"");
            if self.write_off < line.len() {
                let end = (self.write_off + BYTE_CHUNK).min(line.len());
                let piece = line.get(self.write_off..end).unwrap_or(b"");
                ctx.stdout(piece)?;
                self.write_off = end;
            } else {
                ctx.stdout(b"\n")?;
                self.write_off = 0;
                self.write_pos += 1;
            }
        }
        self.phase = Phase::Done;
        self.status = 0;
        Ok(Some(CmdPoll::Done(0)))
    }
}

impl CmdFrame for SortFrame {
    fn resume(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        loop {
            let poll = match self.phase {
                Phase::Read => self.step_read(ctx, &mut outcome)?,
                Phase::Check => self.step_check(ctx)?,
                Phase::Sort => self.step_sort(ctx)?,
                Phase::Unique => self.step_unique(ctx)?,
                Phase::BuildOut => self.step_build_out(ctx)?,
                Phase::WriteFile => self.step_write_file(ctx, &mut outcome)?,
                Phase::WriteStdout => self.step_write_stdout(ctx)?,
                Phase::Done => Some(CmdPoll::Done(self.status)),
            };
            if let Some(p) = poll {
                return Ok(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::LimitId;
    use std::vec::Vec;

    fn ceil_budget() -> Result<Budget, &'static str> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "budget")
    }

    fn ord(got: Ordering, want: Ordering) -> Result<(), &'static str> {
        if got == want { Ok(()) } else { Err("ordering mismatch") }
    }

    fn num(a: &[u8], b: &[u8]) -> Result<Ordering, &'static str> {
        Ok(cmp_num(&parse_num(a), &parse_num(b)))
    }

    fn key_ord(a: &[u8], b: &[u8], opts: u16) -> Result<Ordering, &'static str> {
        let budget = ceil_budget()?;
        cmp_key(a, b, opts, &budget).map_err(|_| "cmp")
    }

    fn eff(f1: u32, c1: u32, start_b: bool, f2: Option<u32>, c2: u32, end_b: bool, opts: u16) -> EffKey {
        EffKey { f1, c1, start_b, f2, c2, end_b, opts }
    }

    #[test]
    fn keydef_valid_forms() -> Result<(), &'static str> {
        let k = parse_keydef(b"2,2n").ok_or("2,2n")?;
        if k.f1 != 2 || k.f2 != Some(2) || k.opts & N == 0 || !k.has_letter {
            return Err("2,2n fields");
        }
        let k = parse_keydef(b"1.2,1.3").ok_or("1.2,1.3")?;
        if k.c1 != 2 || k.c2 != 3 || k.has_letter {
            return Err("1.2,1.3 fields");
        }
        let k = parse_keydef(b"3").ok_or("3")?;
        if k.f2.is_some() {
            return Err("3 has end part");
        }
        let k = parse_keydef(b"2b").ok_or("2b")?;
        if !k.start_b || !k.has_letter || k.opts != 0 {
            return Err("2b fields");
        }
        let k = parse_keydef(b"2.0,2.0").ok_or("2.0,2.0")?;
        if k.c1 != 0 || k.c2 != 0 {
            return Err("2.0,2.0 fields");
        }
        Ok(())
    }

    #[test]
    fn keydef_invalid_forms() -> Result<(), &'static str> {
        for bad in [&b""[..], b"0", b"x", b"1.", b".2", b"1,,2", b"1a", b"1,0", b"2,2x", b"1,2,3"] {
            if parse_keydef(bad).is_some() {
                return Err("invalid keydef accepted");
            }
        }
        Ok(())
    }

    #[test]
    fn fields_without_separator() -> Result<(), &'static str> {
        let line = b"x  b 10";
        if field_start(line, 1, None) != 0
            || field_start(line, 2, None) != 1
            || field_start(line, 3, None) != 4
            || field_start(line, 4, None) != line.len()
            || field_end(line, 1, None) != 1
            || field_end(line, 2, None) != 4
        {
            return Err("blank field layout");
        }
        let line = b"  b x";
        if field_start(line, 2, None) != 3 || field_end(line, 1, None) != 3 {
            return Err("leading blank field layout");
        }
        Ok(())
    }

    #[test]
    fn fields_with_separator() -> Result<(), &'static str> {
        if field_start(b"b, 2", 2, Some(b", ")) != 3 || field_end(b"b, 2", 1, Some(b", ")) != 1 {
            return Err("multi-char separator layout");
        }
        if field_start(b"a  2", 2, Some(b" ")) != 2 || field_start(b"a  2", 3, Some(b" ")) != 3 {
            return Err("empty field layout");
        }
        if field_start(b"abc", 2, Some(b",")) != 3 {
            return Err("absent field layout");
        }
        Ok(())
    }

    #[test]
    fn key_spans() -> Result<(), &'static str> {
        let line = b"x  b 10";
        let k = eff(2, 1, false, Some(2), 0, false, 0);
        if key_slice(line, &k, None) != b"  b" {
            return Err("field keeps blanks");
        }
        let k = eff(2, 1, true, Some(2), 0, true, 0);
        if key_slice(line, &k, None) != b"b" {
            return Err("b skips blanks");
        }
        let k = eff(2, 2, false, Some(2), 2, false, 0);
        if key_slice(line, &k, None) != b" " {
            return Err("char span");
        }
        let k = eff(9, 1, false, None, 0, false, 0);
        if !key_slice(line, &k, None).is_empty() {
            return Err("absent field empty key");
        }
        let k = eff(3, 1, false, Some(2), 0, false, 0);
        if !key_slice(line, &k, None).is_empty() {
            return Err("end before start empty key");
        }
        Ok(())
    }

    #[test]
    fn numeric_exact_compare() -> Result<(), &'static str> {
        ord(num(b"10", b"9")?, Ordering::Greater)?;
        ord(num(b"-0", b"0")?, Ordering::Equal)?;
        ord(num(b"0.10", b"0.9")?, Ordering::Less)?;
        ord(num(b"99999999999999999999", b"100000000000000000000")?, Ordering::Less)?;
        ord(num(b"+5", b"0")?, Ordering::Equal)?;
        ord(num(b"1e3", b"1")?, Ordering::Equal)?;
        ord(num(b"-5", b"-10")?, Ordering::Greater)?;
        ord(num(b" 7", b"3")?, Ordering::Greater)?;
        ord(num(b".5", b"0.25")?, Ordering::Greater)?;
        Ok(())
    }

    #[test]
    fn human_compare_ranks() -> Result<(), &'static str> {
        ord(cmp_human(b"1023", b"1K"), Ordering::Less)?;
        ord(cmp_human(b"2k", b"1M"), Ordering::Less)?;
        ord(cmp_human(b"-1K", b"-1"), Ordering::Less)?;
        ord(cmp_human(b"0K", b"0"), Ordering::Equal)?;
        ord(cmp_human(b"3m", b"1023"), Ordering::Less)?;
        ord(cmp_human(b"1K", b"1Ki"), Ordering::Equal)?;
        ord(cmp_human(b"1", b"1K"), Ordering::Less)?;
        Ok(())
    }

    #[test]
    fn month_compare_ranks() -> Result<(), &'static str> {
        ord(month_rank(b"JAN").cmp(&month_rank(b"feb")), Ordering::Less)?;
        ord(month_rank(b"xyz").cmp(&month_rank(b"")), Ordering::Equal)?;
        ord(month_rank(b"  mar").cmp(&month_rank(b"feb")), Ordering::Greater)?;
        ord(month_rank(b"March").cmp(&month_rank(b"mar")), Ordering::Equal)?;
        ord(month_rank(b"ma").cmp(&month_rank(b"dec")), Ordering::Less)?;
        Ok(())
    }

    #[test]
    fn version_compare_rules() -> Result<(), &'static str> {
        ord(cmp_version(b"", b"."), Ordering::Less)?;
        ord(cmp_version(b".", b".."), Ordering::Less)?;
        ord(cmp_version(b"..", b".hid"), Ordering::Less)?;
        ord(cmp_version(b".hid", b"a"), Ordering::Less)?;
        ord(cmp_version(b"a~", b"a.b"), Ordering::Less)?;
        ord(cmp_version(b"a01", b"a1"), Ordering::Equal)?;
        ord(cmp_version(b"v1.tar.gz", b"v1.2.tar.gz"), Ordering::Less)?;
        ord(cmp_version(b"1.9", b"1.10"), Ordering::Less)?;
        ord(cmp_version(b"file9", b"file10"), Ordering::Less)?;
        ord(cmp_version(b"1.9a", b"1.9"), Ordering::Greater)?;
        ord(cmp_version(b"a1", b"a"), Ordering::Greater)?;
        Ok(())
    }

    #[test]
    fn string_transforms_and_types() -> Result<(), &'static str> {
        ord(key_ord(b"a-c", b"ab", D)?, Ordering::Greater)?;
        ord(key_ord(b"B", b"a", F)?, Ordering::Greater)?;
        ord(key_ord(b"1.5", b"10", D | N)?, Ordering::Greater)?;
        ord(key_ord(b"ab", b"a", 0)?, Ordering::Greater)?;
        ord(key_ord(b"", b"a", 0)?, Ordering::Less)?;
        Ok(())
    }

    #[test]
    fn char_offsets_count_scalars() -> Result<(), &'static str> {
        let line = "éx y".as_bytes();
        let k = eff(1, 2, false, Some(1), 2, false, 0);
        if key_slice(line, &k, None) != b"x" {
            return Err("scalar offset");
        }
        let line: &[u8] = &[0xff, b'a', b'b'];
        let k = eff(1, 2, false, Some(1), 3, false, 0);
        if key_slice(line, &k, None) != b"ab" {
            return Err("invalid byte offset");
        }
        Ok(())
    }

    #[test]
    fn lines_keys_last_resort() -> Result<(), &'static str> {
        let budget = ceil_budget()?;
        let keys = [eff(2, 1, false, Some(2), 0, false, N)];
        let c = cmp_lines(b"bob 30 x", b"eve 30 y", &keys, None, false, true, &budget)
            .map_err(|_| "cmp")?;
        ord(c, Ordering::Less)?;
        let c = cmp_lines(b"bob 30 x", b"eve 30 y", &keys, None, false, false, &budget)
            .map_err(|_| "cmp")?;
        ord(c, Ordering::Equal)?;
        let keys_r = [eff(2, 1, false, Some(2), 0, false, N | R)];
        let c = cmp_lines(b"bob 30 x", b"amy 25 y", &keys_r, None, false, true, &budget)
            .map_err(|_| "cmp")?;
        ord(c, Ordering::Less)?;
        let c = cmp_lines(b"bob 30 x", b"eve 30 y", &keys, None, true, true, &budget)
            .map_err(|_| "cmp")?;
        ord(c, Ordering::Greater)?;
        Ok(())
    }

    fn run_sort_script(script: &[u8], fuel: u64) -> Result<(i32, Vec<u8>, Vec<u8>), &'static str> {
        use crate::fiber::{Fiber, Opts, Step};
        use crate::fs::Vfs;
        use crate::mem::KRc;
        use crate::shell::{Config, Shell};
        crate::mem::testing::reset(1 << 30);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "meta")?;
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|_| "vfs")?, &meta)
            .map_err(|_| "vfs")?;
        let cfg = Config { profile: 1, overrides: &[], coverage: true, ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, 1 << 30).map_err(|_| "shell")?, &meta)
            .map_err(|_| "shell")?;
        let mut f = Fiber::spawn(sh, None, &Opts { script, ..Opts::default() }).map_err(|_| "spawn")?;
        let mut exit = -1;
        let mut done = false;
        for _ in 0..200_000u64 {
            match f.run(fuel) {
                Step::Done(r) => {
                    exit = r.exit;
                    done = true;
                    break;
                }
                Step::OutOfFuel => {}
                Step::Host { .. } => return Err("unexpected host call"),
            }
        }
        if !done {
            return Err("script did not finish");
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
        f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
        Ok((exit, out, err))
    }

    #[test]
    fn sort_resumes_with_small_fuel() -> Result<(), &'static str> {
        let long_lines: &[u8] = b"pear\napple\nfig\napple\nbanana\n";
        let script = b"printf 'pear\\napple\\nfig\\napple\\nbanana\\n' | sort -k 1,1";
        let _ = long_lines;
        let (c1, o1, e1) = run_sort_script(script, 1)?;
        let (c2, o2, e2) = run_sort_script(script, 100_000)?;
        if c1 != 0 || c2 != 0 || e1 != e2.as_slice() || o1 != o2 || o1 != b"apple\napple\nbanana\nfig\npear\n" {
            return Err("resumed run differs from uninterrupted run");
        }
        let (c3, o3, e3) = run_sort_script(b"printf 'b\\na\\n' | sort -c; echo $?", 1)?;
        if c3 != 0 {
            return Err("check-mode exit differs");
        }
        if o3 != b"1\n" {
            return Err("check-mode stdout differs");
        }
        if e3 != b"sort: -:2: disorder: a\n" {
            return Err("check-mode stderr differs");
        }
        let (c4, o4, e4) = run_sort_script(b"printf 'b\\na\\n' | sort -o out.txt; cat out.txt", 3)?;
        if c4 != 0 || o4 != b"a\nb\n" || !e4.is_empty() {
            return Err("output-file resumed run differs");
        }
        Ok(())
    }

    #[test]
    fn single_line_inputs() -> Result<(), &'static str> {
        // One terminated or unterminated line must reach the output (stdin, file, -u, -o).
        let cases: &[(&[u8], &[u8])] = &[
            (b"printf 'x\\n' | sort", b"x\n"),
            (b"printf 'x' | sort", b"x\n"),
            (b"printf 'only\\n' > one.txt; sort one.txt", b"only\n"),
            (b"printf 'only' > one.txt; sort one.txt", b"only\n"),
            (b"printf 'only\\n' | sort -u", b"only\n"),
            (b"printf 'only\\n' > one.txt; sort -u one.txt", b"only\n"),
            (b"printf 'only\\n' | sort -o out.txt; cat out.txt", b"only\n"),
            (b"printf '' | sort", b""),
            (b"printf 'b\\na\\n' | sort", b"a\nb\n"),
        ];
        for (script, want) in cases {
            let (code, out, err) = run_sort_script(script, 100_000)?;
            if code != 0 || out.as_slice() != *want || !err.is_empty() {
                return Err("single-line case differs");
            }
        }
        Ok(())
    }
}
