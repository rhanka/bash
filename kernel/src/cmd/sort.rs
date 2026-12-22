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
        "-r", "-n", "-u", "-f", "-h", "-V", "-d", "-M", "-b", "-s", "-c", "-o", "-k", "-t",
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
struct EffKey {
    f1: u32,
    c1: u32,
    start_b: bool,
    f2: Option<u32>,
    c2: u32,
    end_b: bool,
    has_letter: bool,
    opts: u16,
}

struct Parsed {
    global: u16,
    key_a: KVec<(u32, u32)>,
    key_b: KVec<(u32, u32)>,
    key_opts: KVec<u32>,
    sep: Option<KBytes>,
    output: Option<KBytes>,
    operands: KVec<KBytes>,
}

/// Packs a key into (f1, c1), (f2 or 0, c2) and a word: option bits, then
/// start_b, end_b and has_letter above bit 16.
fn pack_key(k: &EffKey) -> ((u32, u32), (u32, u32), u32) {
    (
        (k.f1, k.c1),
        (k.f2.unwrap_or(0), k.c2),
        u32::from(k.opts)
            | (u32::from(k.start_b) << 16)
            | (u32::from(k.end_b) << 17)
            | (u32::from(k.has_letter) << 18),
    )
}

fn unpack_key(a: (u32, u32), b: (u32, u32), packed: u32) -> EffKey {
    EffKey {
        f1: a.0,
        c1: a.1,
        start_b: packed & (1 << 16) != 0,
        f2: (b.0 != 0).then_some(b.0),
        c2: b.1,
        end_b: packed & (1 << 17) != 0,
        has_letter: false,
        opts: (packed & 0xffff) as u16,
    }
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
fn parse_keydef(s: &[u8]) -> Option<EffKey> {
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
    Some(EffKey {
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
    let (mut global, mut sep, mut output) = (0u16, None, None);
    let mut key_a = KVec::new_in(&budget);
    let mut key_b = KVec::new_in(&budget);
    let mut key_opts = KVec::new_in(&budget);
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
                if name == b"--key" {
                    if let Some(v) = value {
                        if let Some(k) = parse_keydef(v) {
                            let (a, b, o) = pack_key(&k);
                            key_a.try_push(a)?;
                            key_b.try_push(b)?;
                            key_opts.try_push(o)?;
                        }
                    }
                } else if name == b"--output" {
                    output = match value {
                        Some(v) if !v.is_empty() => Some(bytes_in(v, &budget)?),
                        _ => None,
                    };
                } else if let Some(v) = value {
                    if !v.is_empty() {
                        sep = Some(bytes_in(v, &budget)?);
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
            if first == b'k' {
                if let Some(v) = value {
                    if let Some(k) = parse_keydef(v) {
                        let (a, b, o) = pack_key(&k);
                        key_a.try_push(a)?;
                        key_b.try_push(b)?;
                        key_opts.try_push(o)?;
                    }
                }
            } else if first == b'o' {
                output = match value {
                    Some(v) if !v.is_empty() => Some(bytes_in(v, &budget)?),
                    _ => None,
                };
            } else if let Some(v) = value {
                if !v.is_empty() {
                    sep = Some(bytes_in(v, &budget)?);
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
    Ok(Ok(Parsed { global, key_a, key_b, key_opts, sep, output, operands }))
}

fn is_blank(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// Length in bytes of the character at `pos`: one UTF-8 scalar, or one byte when invalid.
fn char_len(line: &[u8], pos: usize) -> usize {
    if line.get(pos).is_none() {
        return 0;
    }
    crate::regex::decode_scalar(line, pos).1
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
    let folded = |i: usize| -> u32 {
        match s.get(start + i) {
            Some(&c) => u32::from(c.to_ascii_uppercase()),
            None => 0,
        }
    };
    match (folded(0) << 16) | (folded(1) << 8) | folded(2) {
        0x4a_41_4e => 1,
        0x46_45_42 => 2,
        0x4d_41_52 => 3,
        0x41_50_52 => 4,
        0x4d_41_59 => 5,
        0x4a_55_4e => 6,
        0x4a_55_4c => 7,
        0x41_55_47 => 8,
        0x53_45_50 => 9,
        0x4f_43_54 => 10,
        0x4e_4f_56 => 11,
        0x44_45_43 => 12,
        _ => 0,
    }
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

fn push_transformed(out: &mut KVec<u8>, key: &[u8], opts: u16) -> Result<(), Fail> {
    for &c in key {
        if opts & D != 0 && !(is_blank(c) || c.is_ascii_alphanumeric()) {
            continue;
        }
        out.try_push(if opts & F != 0 { c.to_ascii_uppercase() } else { c })?;
    }
    Ok(())
}

fn transformed(key: &[u8], opts: u16, budget: &Budget) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(budget);
    push_transformed(&mut out, key, opts)?;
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Read,
    Check,
    Sort,
    Unique,
    WriteStdout,
    WriteFile,
    Done,
}

struct SortFrame {
    budget: Budget,
    global: u16,
    key_a: KVec<(u32, u32)>,
    key_b: KVec<(u32, u32)>,
    key_opts: KVec<u32>,
    sep: Option<KBytes>,
    output: Option<KBytes>,
    operands: KVec<KBytes>,
    lines: KVec<KBytes>,
    phase: Phase,
    status: i32,
    read_cursor: usize,
    read_in_flight: Option<VfsAccess>,
    write_in_flight: Option<VfsAccess>,
    stdin_taken: bool,
    sorted: KVec<u32>,
    aux: KVec<u32>,
    ranges: KVec<(u32, u32)>,
    xform_data: KVec<u8>,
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
    write_pos: usize,
    write_off: usize,
    since_yield: u32,
    since_charge: u32,
}

impl SortFrame {
    fn new(parsed: Parsed, ctx: &CmdCtx<'_>) -> Result<Self, Fail> {
        let budget = ctx.live_budget().clone();
        let mut key_a = parsed.key_a;
        let mut key_b = parsed.key_b;
        let mut key_opts = parsed.key_opts;
        if key_opts.is_empty() {
            let word = u32::from(parsed.global & ORDERING_FROM_GLOBAL)
                | if parsed.global & B != 0 { 1 << 16 } else { 0 };
            key_a.try_push((1, 1))?;
            key_b.try_push((0, 0))?;
            key_opts.try_push(word)?;
        } else {
            for p in key_opts.as_mut_slice() {
                if *p & (1 << 18) == 0 {
                    let bools = *p & ((1 << 16) | (1 << 17));
                    let merged = if parsed.global & B != 0 {
                        bools | (1 << 16) | (1 << 17)
                    } else {
                        bools
                    };
                    *p = merged | u32::from(parsed.global & ORDERING_FROM_GLOBAL);
                }
            }
            for a in key_a.as_mut_slice() {
                if a.1 == 0 {
                    a.1 = 1;
                }
            }
        }
        Ok(Self {
            budget: budget.clone(),
            global: parsed.global,
            key_a,
            key_b,
            key_opts,
            sep: parsed.sep,
            output: parsed.output,
            operands: parsed.operands,
            lines: KVec::new_in(&budget),
            phase: Phase::Read,
            status: 0,
            read_cursor: 0,
            read_in_flight: None,
            write_in_flight: None,
            stdin_taken: false,
            sorted: KVec::new_in(&budget),
            aux: KVec::new_in(&budget),
            ranges: KVec::new_in(&budget),
            xform_data: KVec::new_in(&budget),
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
            write_pos: 0,
            write_off: 0,
            since_yield: 0,
            since_charge: 0,
        })
    }

    fn key_count(&self) -> usize {
        self.key_opts.len()
    }

    fn key_at(&self, i: usize) -> EffKey {
        unpack_key(
            self.key_a.get(i).copied().unwrap_or((0, 0)),
            self.key_b.get(i).copied().unwrap_or((0, 0)),
            self.key_opts.get(i).copied().unwrap_or(0),
        )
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

    fn key_bytes_at<'a>(&'a self, line: &'a [u8], line_idx: u32, key_idx: usize) -> &'a [u8] {
        let stride = self.key_count().max(1);
        let at = (line_idx as usize).saturating_mul(stride).saturating_add(key_idx);
        let (s, e) = self.ranges.get(at).copied().unwrap_or((0, 0));
        if self.key_at(key_idx).opts & (D | F) != 0 {
            let end = (s as usize).saturating_add(e as usize);
            self.xform_data.as_slice().get(s as usize..end).unwrap_or(b"")
        } else {
            line.get(s as usize..e as usize).unwrap_or(b"")
        }
    }

    fn cmp_at_ranges(&self, ia: u32, ib: u32, last_resort: bool) -> Result<Ordering, Fail> {
        let a = self.lines.get(ia as usize).map(|l| l.as_slice()).unwrap_or(b"");
        let b = self.lines.get(ib as usize).map(|l| l.as_slice()).unwrap_or(b"");
        for ki in 0..self.key_count() {
            let key = self.key_at(ki);
            let (ka, kb) = (self.key_bytes_at(a, ia, ki), self.key_bytes_at(b, ib, ki));
            let c = cmp_typed(ka, kb, key.opts);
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
        self.path_error(ctx, operand, Code::NotFound)
    }

    /// The `-o FILE` diagnostic of a failed write (spec L9a-1 section 5.3.2).
    fn write_error(&self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<CmdPoll, Fail> {
        let shown = match code {
            Code::IsDirectory | Code::NotDirectory => code,
            Code::Permission | Code::ReadOnly => Code::Permission,
            _ => Code::NotFound,
        };
        let out = self.output.as_ref().map(|o| o.as_slice()).unwrap_or(b"");
        self.path_error(ctx, out, shown)
    }

    fn path_error(&self, ctx: &mut CmdCtx<'_>, operand: &[u8], code: Code) -> Result<CmdPoll, Fail> {
        let mut text = KBytes::new_in(&self.budget);
        text.try_extend_from_slice(operand)?;
        text.try_extend_from_slice(b": ")?;
        text.try_extend_from_slice(support::fs_err::reason(code).as_bytes())?;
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

    fn precompute_ranges(&mut self) -> Result<(), Fail> {
        let n = self.lines.len();
        self.ranges.clear();
        self.xform_data.clear();
        for li in 0..n {
            let line = self.lines.get(li).map(|l| l.as_slice()).unwrap_or(b"");
            for ki in 0..self.key_count() {
                let key = self.key_at(ki);
                let (s, e) = key_bounds(line, &key, self.sep());
                if key.opts & (D | F) != 0 {
                    let off = u32::try_from(self.xform_data.len()).unwrap_or(u32::MAX);
                    push_transformed(
                        &mut self.xform_data,
                        line.get(s..e).unwrap_or(b""),
                        key.opts,
                    )?;
                    let len = u32::try_from(self.xform_data.len())
                        .unwrap_or(u32::MAX)
                        .saturating_sub(off);
                    self.ranges.try_push((off, len))?;
                } else {
                    self.ranges.try_push((
                        u32::try_from(s).unwrap_or(u32::MAX),
                        u32::try_from(e).unwrap_or(u32::MAX),
                    ))?;
                }
            }
        }
        Ok(())
    }

    fn begin_sort(&mut self) -> Result<(), Fail> {
        let n = self.lines.len();
        self.precompute_ranges()?;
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
            if self.lines.len() <= 1 {
                self.phase = Phase::Done;
                self.status = 0;
            } else {
                self.precompute_ranges()?;
                self.unique_pos = 1;
                self.phase = Phase::Check;
            }
            return Ok(());
        }
        self.begin_sort()
    }

    #[inline(never)]
    fn step_check(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        let last_resort = self.global & S == 0;
        while self.unique_pos < self.lines.len() {
            if self.yield_due(ctx) {
                return Ok(Some(CmdPoll::Yield));
            }
            let cur = self.unique_pos as u32;
            let c = self.cmp_at_ranges(cur.saturating_sub(1), cur, last_resort)?;
            self.after_cmp(ctx)?;
            if c == Ordering::Greater {
                let label = self.operands.first().map(|o| o.as_slice()).unwrap_or(b"-");
                let line = self.lines.get(self.unique_pos).map(|l| l.as_slice()).unwrap_or(b"");
                let mut num_buf = [0u8; 20];
                let lno = support::fmt_u64((self.unique_pos + 1) as u64, &mut num_buf);
                support::write_stderr_parts(ctx, &[b"sort: ", label, b":", lno, b": disorder: ", line, b"\n"])?;
                self.phase = Phase::Done;
                self.status = 1;
                return Ok(Some(CmdPoll::Done(1)));
            }
            self.unique_pos += 1;
        }
        self.phase = Phase::Done;
        self.status = 0;
        Ok(Some(CmdPoll::Done(0)))
    }
}

impl SortFrame {
    fn aux_set(&mut self, pos: usize, v: u32) {
        if let Some(slot) = self.aux.as_mut_slice().get_mut(pos) {
            *slot = v;
        }
    }

    #[inline(never)]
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
        let mut total: u64 = 0;
        for pos in 0..self.order_len() {
            let idx = self.order_at(pos) as usize;
            let len = self.lines.get(idx).map(|l| l.len()).unwrap_or(0) as u64;
            total = total.saturating_add(len).saturating_add(1);
        }
        if self.output.is_none() && !ctx.fiber.out_len_ok(total) {
            return Err(Fail::Output);
        }
        if total > 0 {
            ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64))?;
        }
        self.write_pos = 0;
        self.write_off = 0;
        self.phase = if self.output.is_some() { Phase::WriteFile } else { Phase::WriteStdout };
        Ok(None)
    }

    #[inline(never)]
    fn step_write_file(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: &mut Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        if let Some(vfs) = self.write_in_flight.as_mut() {
            return match vfs.poll(ctx, outcome.take())? {
                VfsPoll::Pending(p) => Ok(Some(p)),
                VfsPoll::Ready(reply) => {
                    self.write_in_flight = None;
                    match reply {
                        Ok(_) => {
                            self.phase = Phase::Done;
                            self.status = 0;
                            Ok(Some(CmdPoll::Done(0)))
                        }
                        Err(Code::NoSpace) => Err(Fail::Mem(MemError::Ceiling)),
                        Err(code) => self.write_error(ctx, code).map(Some),
                    }
                }
            };
        }
        if ctx.should_yield() {
            return Ok(Some(CmdPoll::Yield));
        }
        let path = self.output.as_ref().map(|o| o.as_slice()).unwrap_or(b"");
        if path.contains(&0) {
            return self.file_error(ctx, path).map(Some);
        }
        let mut data = KBytes::new_in(&self.budget);
        for pos in 0..self.order_len() {
            let idx = self.order_at(pos) as usize;
            let line = self.lines.get(idx).map(|l| l.as_slice()).unwrap_or(b"");
            data.try_extend_from_slice(line)?;
            data.try_push(b'\n')?;
        }
        let access = VfsAccess::write_all(ctx, path, data.as_slice(), false, true, None, None)?;
        self.write_in_flight = Some(access);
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
                Phase::WriteStdout => self.step_write_stdout(ctx)?,
                Phase::WriteFile => self.step_write_file(ctx, &mut outcome)?,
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
        let ta = transformed(a, opts, &budget).map_err(|_| "cmp")?;
        let tb = transformed(b, opts, &budget).map_err(|_| "cmp")?;
        Ok(cmp_typed(ta.as_slice(), tb.as_slice(), opts))
    }

    fn eff(f1: u32, c1: u32, start_b: bool, f2: Option<u32>, c2: u32, end_b: bool, opts: u16) -> EffKey {
        EffKey { f1, c1, start_b, f2, c2, end_b, has_letter: false, opts }
    }

    fn key_slice<'a>(line: &'a [u8], key: &EffKey, sep: Option<&[u8]>) -> &'a [u8] {
        let (s, e) = key_bounds(line, key, sep);
        line.get(s..e).unwrap_or(b"")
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
        // Equal numeric keys fall back to the whole line unless -s; global -r reverses the fallback.
        let cases: &[(&[u8], &[u8])] = &[
            (b"printf 'eve 30 y\\nbob 30 x\\n' | sort -k 2,2n", b"bob 30 x\neve 30 y\n"),
            (b"printf 'eve 30 y\\nbob 30 x\\n' | sort -s -k 2,2n", b"eve 30 y\nbob 30 x\n"),
            (b"printf 'eve 30 y\\nbob 30 x\\n' | sort -r -k 2,2n", b"eve 30 y\nbob 30 x\n"),
            (b"printf 'amy 25 y\\nbob 30 x\\n' | sort -k 2,2nr", b"bob 30 x\namy 25 y\n"),
        ];
        for (script, want) in cases {
            let (code, out, err) = run_sort_script(script, 100_000)?;
            if code != 0 || out.as_slice() != *want || !err.is_empty() {
                return Err("last-resort case differs");
            }
        }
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
        Ok(())
    }

    #[test]
    fn single_line_inputs() -> Result<(), &'static str> {
        // One terminated or unterminated line must reach the output (stdin, file, -u).
        let cases: &[(&[u8], &[u8])] = &[
            (b"printf 'x\\n' | sort", b"x\n"),
            (b"printf 'x' | sort", b"x\n"),
            (b"printf 'only\\n' > one.txt; sort one.txt", b"only\n"),
            (b"printf 'only' > one.txt; sort one.txt", b"only\n"),
            (b"printf 'only\\n' | sort -u", b"only\n"),
            (b"printf 'only\\n' > one.txt; sort -u one.txt", b"only\n"),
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

    #[test]
    fn check_option_cases() -> Result<(), &'static str> {
        let cases: &[(&[u8], i32, &[u8], &[u8])] = &[
            (b"printf 'a\\nb\\nc\\n' > s.txt; sort -c s.txt", 0, b"", b""),
            (b"printf 'a\\nb\\nc\\n' > s.txt; sort --check s.txt", 0, b"", b""),
            (b"printf 'b\\na\\n' > w.txt; sort -c w.txt", 1, b"", b"sort: w.txt:2: disorder: a\n"),
            (b"printf 'b\\na\\n' | sort -c", 1, b"", b"sort: -:2: disorder: a\n"),
            (b"printf '10\\n9\\n' > n.txt; sort -c -n n.txt", 1, b"", b"sort: n.txt:2: disorder: 9\n"),
            (b"printf 'a\\nb\\n' > s.txt; sort -c -r s.txt", 1, b"", b"sort: s.txt:2: disorder: b\n"),
            (b"printf 'z 1\\na 1\\n' | sort -c -k2,2n", 1, b"", b"sort: -:2: disorder: a 1\n"),
            (b"printf 'z 1\\na 1\\n' | sort -c -s -k2,2n", 0, b"", b""),
            (b"printf 'a\\na\\n' | sort -cu", 0, b"", b""),
            (b"printf 'z 1\\na 1\\n' | sort -c -u -k2,2n", 1, b"", b"sort: -:2: disorder: a 1\n"),
            (b"printf 'a\\nc\\n' > a.txt; printf 'b\\n' > b.txt; sort -c a.txt b.txt", 1, b"", b"sort: a.txt:3: disorder: b\n"),
            (b"printf 'b\\na\\n' > w.txt; sort -c -o o.txt w.txt; echo $?; cat o.txt", 1, b"1\n", b"sort: w.txt:2: disorder: a\ncat: o.txt: No such file or directory\n"),
            (b"sort -c missing.txt", 1, b"", b"sort: missing.txt: No such file or directory\n"),
            (b"printf '' | sort -c", 0, b"", b""),
            (b"printf 'only\\n' | sort -c", 0, b"", b""),
        ];
        for (script, want_code, want_out, want_err) in cases {
            let (code, out, err) = run_sort_script(script, 100_000)?;
            if code != *want_code || out.as_slice() != *want_out || err.as_slice() != *want_err {
                return Err("check option case differs");
            }
        }
        Ok(())
    }

    #[test]
    fn output_option_and_clusters() -> Result<(), &'static str> {
        let cases: &[(&[u8], i32, &[u8], &[u8])] = &[
            (b"printf 'c\\na\\nb\\n' > w.txt; sort -o out.txt w.txt; cat out.txt", 0, b"a\nb\nc\n", b""),
            (b"printf 'c\\na\\nb\\n' > w.txt; sort -o w.txt w.txt; cat w.txt", 0, b"a\nb\nc\n", b""),
            (b"printf 'c\\na\\n' > w.txt; sort -o d/sub/out.txt w.txt; cat d/sub/out.txt", 0, b"a\nc\n", b""),
            (b"printf 'c\\na\\n' > w.txt; sort --output=o1.txt w.txt; cat o1.txt", 0, b"a\nc\n", b""),
            (b"printf 'c\\na\\n' > w.txt; sort --output o2.txt w.txt; cat o2.txt", 0, b"a\nc\n", b""),
            (b"printf 'c\\na\\n' > w.txt; sort -oo3.txt w.txt; cat o3.txt", 0, b"a\nc\n", b""),
            (b"printf 'c\\na\\n' > w.txt; sort -o '' w.txt", 0, b"a\nc\n", b""),
            (b"printf 'c\\na\\n' > w.txt; sort w.txt -o", 0, b"a\nc\n", b""),
            (b"printf 'c\\na\\n' > w.txt; sort -o a.txt -o b.txt w.txt; cat b.txt", 0, b"a\nc\n", b""),
            (b"printf 'c\\na\\n' > s.txt; sort -o a.txt -o '' s.txt; echo $?; cat a.txt", 1, b"a\nc\n0\n", b"cat: a.txt: No such file or directory\n"),
            (b"printf 'b\\na\\n' | sort -o a.txt -o; echo $?; cat a.txt", 1, b"a\nb\n0\n", b"cat: a.txt: No such file or directory\n"),
            (b"printf 'c\\na\\n' > s.txt; sort --output a.txt --output= s.txt; echo $?; cat a.txt", 1, b"a\nc\n0\n", b"cat: a.txt: No such file or directory\n"),
            (b"sort -o nope.out missing.txt; echo $?; cat nope.out", 1, b"1\n", b"sort: missing.txt: No such file or directory\ncat: nope.out: No such file or directory\n"),
            (b"printf 'b\\na\\n' > f; sort -o / f; echo $?; cat f", 0, b"1\nb\na\n", b"sort: /: Is a directory\n"),
            (b"printf 'a\\nb\\n' > s.txt; sort -robad.txt s.txt", 1, b"", b"sort: invalid option -- 'robad.txt'\n"),
            (b"sort --help | grep -c -- '-c, --check'", 0, b"1\n", b""),
            (b"sort -r --help missing.txt | grep -c -- '-o, --output=FILE'", 0, b"1\n", b""),
        ];
        for (script, want_code, want_out, want_err) in cases {
            let (code, out, err) = run_sort_script(script, 100_000)?;
            if code != *want_code || out.as_slice() != *want_out || err.as_slice() != *want_err {
                return Err("output option or cluster case differs");
            }
        }
        Ok(())
    }

    #[test]
    fn check_and_output_resume_small_fuel() -> Result<(), &'static str> {
        let (c1, o1, e1) = run_sort_script(b"printf 'b\\na\\n' | sort -c", 1)?;
        if c1 != 1 || !o1.is_empty() || e1 != b"sort: -:2: disorder: a\n" {
            return Err("check small fuel differs");
        }
        let (c2, o2, e2) = run_sort_script(b"printf 'c\\na\\nb\\n' > w.txt; sort -o w.txt w.txt; cat w.txt", 1)?;
        if c2 != 0 || o2 != b"a\nb\nc\n" || !e2.is_empty() {
            return Err("output small fuel differs");
        }
        Ok(())
    }
}
