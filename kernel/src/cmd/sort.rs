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

