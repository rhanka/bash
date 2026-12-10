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

