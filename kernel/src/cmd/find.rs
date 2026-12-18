use super::cmd_ls::name_cmp;
use super::support;
use super::support::fs_err;
use super::{
    finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, FindTraceStats, KBytes, KVec, Outcome,
    VfsAccess, VfsPoll, VfsReply,
};
use crate::fiber::BYTE_CHUNK;
use crate::format::{format_strftime, process_format_escapes, FormatLimitKind};
use crate::fs::{Code, Kind};
use crate::glob::{CompiledGlob, GlobError, GlobOptions};
use crate::limits::{self, I_CALL_DEPTH, I_STRING_LENGTH, I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::mem::{Budget, MemError};
use crate::num::next_utf8_recovery;
use crate::util::bytes_in;
use core::cmp::Ordering;
use core::ops::{Deref, DerefMut};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "find",
    kind: CommandKind::Standard,
    flags: &[
        "-name", "-iname", "-type", "-empty", "-maxdepth", "-mindepth", "-print", "-print0", "-printf", "-delete",
    ],
    start,
}];

const HELP: &str = "find - search for files in a directory hierarchy\n\nUsage: find [path...] [expression]\n\nOptions:\n  -name PATTERN    file name matches shell pattern PATTERN\n  -iname PATTERN   like -name but case insensitive\n  -path PATTERN    file path matches shell pattern PATTERN\n  -ipath PATTERN   like -path but case insensitive\n  -regex PATTERN   file path matches regular expression PATTERN\n  -iregex PATTERN  like -regex but case insensitive\n  -type TYPE       file is of type: f (regular file), d (directory)\n  -empty           file is empty or directory is empty\n  -mtime N         file's data was modified N*24 hours ago\n  -newer FILE      file was modified more recently than FILE\n  -size N[ckMGb]   file uses N units of space (c=bytes, k=KB, M=MB, G=GB, b=512B blocks)\n  -perm MODE       file's permission bits are exactly MODE (octal)\n  -perm -MODE      all permission bits MODE are set\n  -perm /MODE      any permission bits MODE are set\n  -maxdepth LEVELS descend at most LEVELS directories\n  -mindepth LEVELS do not apply tests at levels less than LEVELS\n  -depth           process directory contents before directory itself\n  -prune           do not descend into this directory\n  -not, !          negate the following expression\n  -a, -and         logical AND (default)\n  -o, -or          logical OR\n  -exec CMD {} ;   execute CMD on each file ({} is replaced by filename)\n  -exec CMD {} +   execute CMD with multiple files at once\n  -print           print the full file name (default action)\n  -print0          print the full file name followed by a null character\n  -printf FORMAT   print FORMAT with directives: %f %h %p %P %s %d %m %M %t\n  -delete          delete found files/directories\n      --help       display this help and exit\n";

/// Instruction opcodes, the low `OP_BITS` bits of an instruction word; the rest holds its argument.
const OP_NAME: u32 = 0;
const OP_INAME: u32 = 1;
const OP_TYPE: u32 = 2;
const OP_EMPTY: u32 = 3;
const OP_PRINT: u32 = 4;
const OP_PRINT0: u32 = 5;
const OP_NOT: u32 = 6;
const OP_AND: u32 = 7;
const OP_OR: u32 = 8;
const OP_PATH: u32 = 9;
const OP_IPATH: u32 = 10;
const OP_REGEX: u32 = 11;
const OP_IREGEX: u32 = 12;
const OP_SIZE: u32 = 13;
const OP_PERM: u32 = 14;
const OP_MTIME: u32 = 15;
const OP_NEWER: u32 = 16;
const OP_PRUNE: u32 = 17;
const OP_PRINTF: u32 = 18;
const OP_DELETE: u32 = 19;
const OP_EXEC: u32 = 20;
const OP_PLUS: u32 = 21;
// Internal markers for replay after all roots have been sampled (§5.4).
const ROOT: u32 = 30;
const VISIT: u32 = 31;

/// Pre-check outcomes of §5.4 for one entry.
const PRE_DESCEND: u8 = 0;
const PRE_EARLY: u8 = 1;
const PRE_INCONCLUSIVE: u8 = 2;

/// Operator stack codes and their precedence (higher binds tighter); `OPS_OPEN` is a group barrier.
/// The implicit adjacency AND reduces like `OPS_AND` but never counts as a pending operator for
/// the `expected an expression after` diagnostic: `\( -name a \) \( -name b` at end of input
/// reports the missing parenthesis, not the adjacency before the second group.
const OPS_OPEN: u32 = 3;
const OPS_NOT: u32 = 2;
const OPS_AND: u32 = 1;
const OPS_OR: u32 = 0;
const OPS_AND_IMPLICIT: u32 = 4;

/// Evaluation work items.
const W_EVAL: u32 = 0;
const W_NOT: u32 = 1;
const W_AND: u32 = 2;
const W_OR: u32 = 3;

const OP_BITS: u32 = 5;
const OP_MASK: u32 = (1 << OP_BITS) - 1;
const AUX_MAX: u32 = (1 << (32 - OP_BITS)) - 1;
/// A `-name` pattern the glob compiler rejected: the predicate never matches (case 34 owns the words).
const NO_GLOB: u32 = u32::MAX;
const NO_AUX: u32 = u32::MAX;

/// Walk phases of one root.
const PH_ROOT: u8 = 0;
const PH_STAT: u8 = 1;
const PH_CLOCK: u8 = 2;
const PH_CLOCK_WAIT: u8 = 3;
const PH_NODE: u8 = 4;
const PH_WALK: u8 = 5;
const PH_END: u8 = 6;
const PH_END_WAIT: u8 = 7;
const PH_COPY: u8 = 8;
const PH_REF: u8 = 9;
const PH_PUSH: u8 = 10;
const PH_EVAL: u8 = 11;
const PH_ACTION: u8 = 12;
const PH_SCAN: u8 = 13;

/// Tags of the one pending filesystem access.
const PT_ROOT: u8 = 0;
const PT_STAT: u8 = 1;
const PT_READ: u8 = 2;
const PT_REF: u8 = 3;
const PT_FOLLOW: u8 = 4;
const PT_DEL: u8 = 5;

/// A walk entry's tag: depth, entry kind, known emptiness and the post-order marker.
const TAG_DEPTH: u32 = 0xFFFF;
const TAG_KIND: u32 = 16;
const TAG_EMPTY: u32 = 18;
const TAG_POST: u32 = 19;

fn word(op: u32, aux: u32) -> u32 {
    op | (aux << OP_BITS)
}

fn op_of(w: u32) -> u32 {
    w & OP_MASK
}

fn aux_of(w: u32) -> u32 {
    w >> OP_BITS
}

fn node_tag(depth: u32, kind: Kind, empty: bool, post: bool) -> u32 {
    (depth & TAG_DEPTH)
        | (kind_code(kind) << TAG_KIND)
        | (u32::from(empty) << TAG_EMPTY)
        | (u32::from(post) << TAG_POST)
}

fn kind_code(kind: Kind) -> u32 {
    match kind {
        Kind::File => 0,
        Kind::Dir => 1,
        Kind::Symlink => 2,
    }
}

fn tag_kind(tag: u32) -> Kind {
    match (tag >> TAG_KIND) & 3 {
        0 => Kind::File,
        1 => Kind::Dir,
        _ => Kind::Symlink,
    }
}

fn tag_depth(tag: u32) -> u32 {
    tag & TAG_DEPTH
}

fn tag_empty(tag: u32) -> bool {
    (tag >> TAG_EMPTY) & 1 == 1
}

fn tag_post(tag: u32) -> bool {
    (tag >> TAG_POST) & 1 == 1
}

fn starts_expression(w: &[u8]) -> bool {
    w.first() == Some(&b'-') || w == b"!" || w == b"("
}

/// The display form of a root: exactly one trailing slash removed, unless the root is `/` or empty.
fn display_of(raw: &[u8]) -> &[u8] {
    if raw.len() > 1 && raw.ends_with(b"/") {
        raw.get(..raw.len() - 1).unwrap_or(raw)
    } else {
        raw
    }
}

/// A slash-only root already supplies the separator. Keep extra slashes on named roots (§5.1).
fn child_display(parent: &[u8], name: &[u8], b: &Budget) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(b);
    out.try_extend_from_slice(parent)?;
    if parent.is_empty() || !parent.iter().all(|&c| c == b'/') {
        out.try_push(b'/')?;
    }
    out.try_extend_from_slice(name)?;
    Ok(out)
}

/// The name a `-name` pattern sees: the last component, or the whole display when it ends with `/`.
fn basename(display: &[u8]) -> &[u8] {
    if display.is_empty() || display.ends_with(b"/") {
        return display;
    }
    match display.iter().rposition(|&c| c == b'/') {
        Some(i) => display.get(i + 1..).unwrap_or(b""),
        None => display,
    }
}

/// `%h`: the display path up to its last slash, or `.` when there is none (§5.2).
fn dirname(display: &[u8]) -> &[u8] {
    match display.iter().rposition(|&c| c == b'/') {
        Some(i) if i > 0 => display.get(..i).unwrap_or(b"."),
        _ => b".",
    }
}

/// The `%T` letters the reference accepts (§5.2): the strftime format each one stands for. A
/// letter outside this set keeps its directive text instead of a time.
fn t_suffix(suffix: u8) -> Option<&'static [u8]> {
    match suffix {
        b'Y' => Some(b"%Y"),
        b'm' => Some(b"%m"),
        b'd' => Some(b"%d"),
        b'H' => Some(b"%H"),
        b'M' => Some(b"%M"),
        b'S' => Some(b"%S"),
        b'F' => Some(b"%Y-%m-%d"),
        b'T' => Some(b"%H:%M:%S"),
        _ => None,
    }
}

/// Check each decoded format once. A dormant action still requests metadata, but only a
/// reached action reports its first cap violation, before it writes any part of the format.
fn inspect_fmt(fmt: &[u8], needs_stat: &mut bool) -> Option<&'static [u8]> {
    let mut limit: Option<&'static [u8]> = None;
    let mut i = 0;
    while let Some(skip) = fmt.get(i..)?.iter().position(|&c| c == b'%') {
        let f = field_at(fmt, i + skip)?;
        *needs_stat |= matches!(f.conv, b's' | b'm' | b'M' | b't' | b'T');
        if limit.is_none() {
            if f.width > FMT_CAP {
                limit = Some(b"width");
            } else if f.prec > FMT_CAP as i64 {
                limit = Some(b"precision");
            }
        }
        i = f.end;
    }
    limit
}

/// The cap failure (§5.2): `bash: format <what> limit exceeded (10485760 bytes)` at status 126,
/// with everything the run printed dropped.
fn fmt_limit(ctx: &CmdCtx<'_>, what: &[u8]) -> Fail {
    let mut text = KBytes::new_in(ctx.live_budget());
    let mut nb = [0u8; 20];
    let built = (|| {
        text.try_extend_from_slice(b"format ")?;
        text.try_extend_from_slice(what)?;
        text.try_extend_from_slice(b" limit exceeded (")?;
        text.try_extend_from_slice(support::fmt_u64(FMT_CAP, &mut nb))?;
        text.try_extend_from_slice(b" bytes)")
    })();
    match built {
        Ok(()) => Fail::CmdLimit { text, limit: "maxStringLength" },
        Err(err) => Fail::Mem(err),
    }
}

/// The action loop already spends one tick. Large paths and numeric operands also pay
/// for each additional byte chunk scanned or copied by a single operation.
fn action_work(ctx: &mut CmdCtx<'_>, bytes: usize) -> Result<(), Fail> {
    let extra = (bytes.saturating_sub(1) / BYTE_CHUNK) as u64;
    ctx.charge_work(1 + extra)?;
    ctx.fiber.burn_ticks(extra);
    Ok(())
}

const REPLACEMENT: &[u8] = "\u{fffd}".as_bytes();

/// Width and precision count UTF-16 units across the parts, as in printf. Stream complete
/// UTF-8 scalars and replace a lone high surrogate at the precision boundary.
fn put_field(ctx: &mut CmdCtx<'_>, f: &mut Field<'_>, parts: &[&[u8]]) -> Result<(), Fail> {
    let mut left = if f.prec < 0 { usize::MAX } else { f.prec as usize };
    if f.width != 0 {
        let len: usize = parts.iter().map(|p| support::utf8::utf16_len(p) as usize).sum();
        f.pad = (f.width as usize).saturating_sub(len.min(left));
    }
    if !f.left && f.pad != 0 {
        return Ok(());
    }
    for &part in parts {
        if f.prec < 0 {
            ctx.stdout(part)?;
            continue;
        }
        let mut tail = part;
        while left > 0 && !tail.is_empty() {
            let (cp, n) = next_utf8_recovery(tail);
            let units = if cp > 0xffff { 2 } else { 1 };
            if units > left {
                break;
            }
            left -= units;
            tail = tail.get(n..).unwrap_or_default();
        }
        ctx.stdout(part.get(..part.len() - tail.len()).unwrap_or_default())?;
        if !tail.is_empty() {
            if left != 0 {
                ctx.stdout(REPLACEMENT)?;
            }
            break;
        }
    }
    Ok(())
}

/// Drain padding independently so yielding never repeats output or restarts the padding.
fn spaces(ctx: &mut CmdCtx<'_>, remaining: &mut usize) -> Result<(), Fail> {
    const RUN: &[u8] = b"                                                                ";
    while *remaining != 0 && !ctx.should_yield() {
        let take = (*remaining).min(RUN.len());
        ctx.charge_work(1)?;
        ctx.stdout(RUN.get(..take).unwrap_or_default())?;
        *remaining -= take;
    }
    Ok(())
}

/// Writes an unrecognised directive back as text (§5.2 case 40): the marker, the left flag, the
/// width, `.`, the precision (absent is `-1`) and the byte itself, with no padding at all.
fn put_spec(ctx: &mut CmdCtx<'_>, f: &Field<'_>) -> Result<(), Fail> {
    if f.conv == 0 {
        // The format ended inside the directive: only the marker is written (§5.2 case 40).
        return ctx.stdout(b"%");
    }
    let mut buf = [0u8; 56];
    let mut n = 0usize;
    let mut push = |b: u8| {
        if let Some(slot) = buf.get_mut(n) {
            *slot = b;
            n += 1;
        }
    };
    push(b'%');
    if f.width != 0 || f.prec >= 0 {
        if f.left && f.width != 0 {
            push(b'-');
        }
        let mut wb = [0u8; 24];
        for &c in digits(&mut wb, f.width, 10) {
            push(c);
        }
        push(b'.');
        if f.prec < 0 {
            push(b'-');
        }
        let mut pb = [0u8; 24];
        for &c in digits(&mut pb, f.prec.unsigned_abs(), 10) {
            push(c);
        }
    }
    push(f.conv);
    ctx.stdout(buf.get(..n).unwrap_or(b""))
}

/// Writes `v` in `base` (10 or 8) at the tail of `buf` and returns the digits written (§5.2).
fn digits(buf: &mut [u8], mut v: u64, base: u64) -> &[u8] {
    let mut i = buf.len();
    loop {
        i = i.saturating_sub(1);
        if let Some(slot) = buf.get_mut(i) {
            *slot = b'0' + (v % base) as u8;
        }
        v /= base;
        if v == 0 || i == 0 {
            break;
        }
    }
    buf.get(i..).unwrap_or(b"0")
}

/// The `%` directive of one `-printf` format (§5.2): `at` is the index of the marker, `end` the
/// index just past the conversion byte, and `suffix` the full `%T` suffix scalar, if present.
struct Field<'a> {
    pad: usize,
    left: bool,
    digits: bool,
    width: u64,
    prec: i64,
    conv: u8,
    suffix: &'a [u8],
    end: usize,
}

/// Parses the directive at `at`, tolerating a format that ends inside it (§5.2 case 40).
fn field_at(fmt: &[u8], at: usize) -> Option<Field<'_>> {
    let mut i = at.checked_add(1)?;
    let left = fmt.get(i) == Some(&b'-');
    if left {
        i = i.saturating_add(1);
    }
    let mut digits = false;
    let mut width = 0u64;
    while let Some(&c) = fmt.get(i) {
        if !c.is_ascii_digit() {
            break;
        }
        digits = true;
        width = width.saturating_mul(10).saturating_add(u64::from(c - b'0'));
        i = i.saturating_add(1);
    }
    let mut prec: i64 = -1;
    if fmt.get(i) == Some(&b'.') {
        i = i.saturating_add(1);
        prec = 0;
        while let Some(&c) = fmt.get(i) {
            if !c.is_ascii_digit() {
                break;
            }
            prec = prec.saturating_mul(10).saturating_add(i64::from(c - b'0'));
            i = i.saturating_add(1);
        }
    }
    let conv = fmt.get(i).copied().unwrap_or(0);
    if conv != 0 {
        i = i.saturating_add(1);
    }
    let suffix = if conv == b'T' && i < fmt.len() {
        let tail = fmt.get(i..)?;
        tail.get(..next_utf8_recovery(tail).1)?
    } else {
        b""
    };
    let end = i + suffix.len();
    Some(Field { pad: 0, left, digits, width, prec, conv, suffix, end })
}

/// The resumable heapsort state of one directory listing (§5.1): the heap bound `hi`, the next
/// build root `i`, the sift cursor (`usize::MAX` between sifts) and its bound.
#[derive(Clone, Copy)]
struct Sort {
    hi: usize,
    i: usize,
    sift: usize,
    bound: usize,
    build: bool,
}

impl Sort {
    fn new(n: usize) -> Self {
        Self { hi: n, i: n / 2, sift: usize::MAX, bound: n, build: true }
    }
}

/// One heapsort step over the entry list: a single sift comparison, one job pick, or the final
/// extraction check. Returns true when the list is ordered. Each step is O(1), so a 50,000-entry
/// listing costs O(n log n) comparisons in bounded slices between yields, charged per step.
fn sort_step(entries: &mut [(KBytes, Kind)], st: &mut Sort) -> bool {
    if st.sift != usize::MAX {
        let p = st.sift;
        let left = p.saturating_mul(2).saturating_add(1);
        if left >= st.bound {
            st.sift = usize::MAX;
            return false;
        }
        let mut child = left;
        if left + 1 < st.bound {
            if let (Some(a), Some(b)) = (entries.get(left + 1), entries.get(left)) {
                if name_cmp(a.0.as_slice(), b.0.as_slice()) == Ordering::Greater {
                    child = left + 1;
                }
            }
        }
        let grow = match (entries.get(child), entries.get(p)) {
            (Some(a), Some(b)) => name_cmp(a.0.as_slice(), b.0.as_slice()) == Ordering::Greater,
            _ => false,
        };
        if grow {
            entries.swap(p, child);
            st.sift = child;
        } else {
            st.sift = usize::MAX;
        }
        return false;
    }
    if st.build {
        if st.i == 0 {
            st.build = false;
            st.hi = entries.len();
            return false;
        }
        st.i -= 1;
        st.sift = st.i;
        st.bound = entries.len();
        return false;
    }
    if st.hi > 1 {
        st.hi -= 1;
        entries.swap(0, st.hi);
        st.sift = 0;
        st.bound = st.hi;
        return false;
    }
    true
}

/// A `-maxdepth`/`-mindepth` value: one or more decimal digits within the safe-integer bound the
/// oracle accepts (2^53-1), clamped to `u32::MAX` for the walk's own depth arithmetic (§5.1).
fn depth_value(v: &[u8]) -> Option<u32> {
    if v.is_empty() {
        return None;
    }
    let mut n = 0u64;
    for &c in v {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n.checked_mul(10)?.checked_add(u64::from(c - b'0'))?;
        if n > 9_007_199_254_740_991 {
            return None;
        }
    }
    Some(n.min(u64::from(u32::MAX)) as u32)
}

/// Writes a `find: <pre><arg><post>` diagnostic line and reports that the scan stopped.
fn diag1(ctx: &mut CmdCtx<'_>, pre: &[u8], arg: &[u8], post: &[u8]) -> Result<bool, Fail> {
    support::write_stderr_parts(ctx, &[b"find: ", pre, arg, post, b"\n"])?;
    Ok(true)
}

/// The node-style words of a refused removal (§5.3): the adapter reports the errno name, the
/// message and the `rm` call against the VFS path.
fn del_words(code: Code) -> &'static [u8] {
    match code {
        Code::NotEmpty => b"ENOTEMPTY: directory not empty, rm '",
        Code::NotFound => b"ENOENT: no such file or directory, rm '",
        Code::Permission => b"EACCES: permission denied, rm '",
        Code::ReadOnly => b"EROFS: read-only file system, rm '",
        Code::IsDirectory => b"EISDIR: illegal operation on a directory, rm '",
        _ => b"EIO: i/o error, rm '",
    }
}

/// The largest numeric bound the oracle accepts for `-size`/`-mtime`: 2^53-1 (§5.2 cases 36-37).
/// The one field cap of `-printf` (§5.2): a wider field or a longer precision fails the run with
/// that number, whatever the limits say.
const FMT_CAP: u64 = 10_485_760;

const NUM_MAX: u128 = 9_007_199_254_740_991;

/// Parses `[+-]digits` within `NUM_MAX` into (relation, value): relation -1/0/1 for `-`/none/`+`.
fn signed_num(v: &[u8]) -> Option<(i8, u64)> {
    let (rel, digits) = match v.first() {
        Some(b'-') => (-1, v.get(1..).unwrap_or(b"")),
        Some(b'+') => (1, v.get(1..).unwrap_or(b"")),
        _ => (0, v),
    };
    if digits.is_empty() {
        return None;
    }
    let mut n: u128 = 0;
    for &c in digits {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n * 10 + u128::from(c - b'0');
        if n > NUM_MAX {
            return None;
        }
    }
    Some((rel, n as u64))
}

/// Parses a `-size` operand `[+-]N[c|k|M|G|b]` of §5.2; the unit class drives the exact form.
fn size_spec(v: &[u8]) -> Option<SizeSpec> {
    let (rel, rest) = match v.first() {
        Some(b'-') => (-1, v.get(1..).unwrap_or(b"")),
        Some(b'+') => (1, v.get(1..).unwrap_or(b"")),
        _ => (0, v),
    };
    let split = rest.iter().position(|c| !c.is_ascii_digit()).unwrap_or(rest.len());
    let digits = rest.get(..split).unwrap_or(b"");
    let (unit, cls) = match rest.get(split..) {
        None | Some([]) => (512, 1),
        Some(suf) if suf.len() == 1 => match suf[0] {
            b'c' => (1, 0),
            b'b' => (512, 1),
            b'k' => (1024, 2),
            b'M' => (1 << 20, 2),
            b'G' => (1 << 30, 2),
            _ => return None,
        },
        Some(_) => return None,
    };
    let (_, n) = signed_num(digits)?;
    Some(SizeSpec { n, unit, rel, cls })
}

/// Parses a `-mtime` operand `[+-]N` of §5.2.
fn mtime_spec(v: &[u8]) -> Option<MtimeSpec> {
    let (rel, n) = signed_num(v)?;
    Some(MtimeSpec { n, rel })
}

/// Parses a `-perm` operand `[MODE|-MODE|/MODE]` of §5.2 into its packed aux word: the kind
/// (0 exact, 1 all, 2 any) above the mode, which is one to four octal digits (up to `07777`).
fn perm_spec(v: &[u8]) -> Option<u32> {
    let (kind, mode) = match v.first() {
        Some(b'-') => (1, v.get(1..).unwrap_or(b"")),
        Some(b'/') => (2, v.get(1..).unwrap_or(b"")),
        _ => (0, v),
    };
    if mode.is_empty() || mode.len() > 4 {
        return None;
    }
    let mut m = 0u32;
    for &c in mode {
        if !(b'0'..=b'7').contains(&c) {
            return None;
        }
        m = m * 8 + u32::from(c - b'0');
    }
    Some((kind << 12) | m)
}

/// Writes the `invalid argument` diagnostic of §5.1 and reports that the scan stopped.
fn invalid_arg(ctx: &mut CmdCtx<'_>, val: &[u8], word: &[u8]) -> Result<bool, Fail> {
    let parts = [b"find: invalid argument `".as_slice(), val, b"' to `".as_slice(), word, b"'\n".as_slice()];
    support::write_stderr_parts(ctx, &parts)?;
    Ok(true)
}

/// The `expected an expression after` diagnostic for one pending operator.
fn diag_expected(ctx: &mut CmdCtx<'_>, op: u32) -> Result<bool, Fail> {
    diag1(ctx, b"expected an expression after `", op_word(op), b"'")
}

/// The `missing closing ')'` diagnostic of an unclosed group.
fn diag_missing(ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
    diag1(ctx, b"missing closing `)'", b"", b"")
}

/// Whether the operator stack holds an open group barrier.
fn has_open(ops: &KVec<u32>) -> bool {
    ops.as_slice().iter().any(|op| *op == OPS_OPEN)
}

/// Expression token codes of §5.1 beyond the predicate opcodes: groups, negation, the two binary
/// operators and the three depth globals.
const T_OPEN: u32 = 32;
const T_CLOSE: u32 = 33;
const T_NOT: u32 = 34;
const T_AND: u32 = 35;
const T_OR: u32 = 36;
const G_MAX: u32 = 37;
const G_MIN: u32 = 38;
const G_DEPTH: u32 = 39;

/// Every expression word of §5.1: its token and the number of words it consumes.
const WORDS: &[(&[u8], u32, u8)] = &[
    (b"(", T_OPEN, 0),
    (b")", T_CLOSE, 0),
    (b"!", T_NOT, 0),
    (b"-not", T_NOT, 0),
    (b"-a", T_AND, 0),
    (b"-and", T_AND, 0),
    (b"-o", T_OR, 0),
    (b"-or", T_OR, 0),
    (b"-maxdepth", G_MAX, 1),
    (b"-mindepth", G_MIN, 1),
    (b"-depth", G_DEPTH, 0),
    (b"-name", OP_NAME, 1),
    (b"-iname", OP_INAME, 1),
    (b"-type", OP_TYPE, 1),
    (b"-empty", OP_EMPTY, 0),
    (b"-path", OP_PATH, 1),
    (b"-ipath", OP_IPATH, 1),
    (b"-regex", OP_REGEX, 1),
    (b"-iregex", OP_IREGEX, 1),
    (b"-size", OP_SIZE, 1),
    (b"-perm", OP_PERM, 1),
    (b"-mtime", OP_MTIME, 1),
    (b"-newer", OP_NEWER, 1),
    (b"-prune", OP_PRUNE, 0),
    (b"-printf", OP_PRINTF, 1),
    (b"-delete", OP_DELETE, 0),
    (b"-exec", OP_EXEC, 0),
    (b"-print", OP_PRINT, 0),
    (b"-print0", OP_PRINT0, 0),
];

/// The token of one expression word and the number of words it consumes.
fn word_of(w: &[u8]) -> Option<(u32, u8)> {
    WORDS.iter().find(|(name, _, _)| *name == w).map(|&(_, code, step)| (code, step))
}

fn push_node(prog: &mut KVec<u32>, op: u32, aux: u32) -> Result<(), Fail> {
    if aux != NO_AUX && aux > AUX_MAX {
        return Err(Fail::Arguments);
    }
    let slot = if aux == NO_AUX { NO_AUX } else { aux };
    Ok(prog.try_push(word(op, slot))?)
}

/// Combines the top operator with the subexpressions of the part stack into one node, appending it
/// in postfix order: a unary node keeps its only child, a binary node its left one, and the right
/// child of a binary node is always the node just before it.
fn reduce(
    ops: &mut KVec<u32>,
    parts: &mut KVec<u32>,
    prog: &mut KVec<u32>,
) -> Result<(), Fail> {
    let Some(op) = ops.pop() else {
        return Ok(());
    };
    if op != OPS_NOT {
        parts.pop();
    }
    let Some(child) = parts.pop() else {
        return Ok(());
    };
    let code = match op {
        OPS_NOT => OP_NOT,
        OPS_AND | OPS_AND_IMPLICIT => OP_AND,
        _ => OP_OR,
    };
    push_node(prog, code, child)?;
    Ok(parts.try_push(prog.len() as u32 - 1)?)
}

/// Check even dormant branches after syntax validation. Reverse postfix visits the right
/// child first, so save the left child's negation parity on the emptied operator stack.
fn negated_delete(prog: &[u32], stack: &mut KVec<u32>) -> Result<bool, Fail> {
    let mut negated = false;
    for &node in prog.iter().rev() {
        match op_of(node) {
            OP_NOT => negated = !negated,
            OP_AND | OP_OR => stack.try_push(u32::from(negated))?,
            OP_DELETE if negated => return Ok(true),
            _ => negated = stack.pop() == Some(1),
        }
    }
    Ok(false)
}

/// Reduces pending operators down to `floor`, stopping at a group barrier or an empty stack.
fn reduce_down(
    ops: &mut KVec<u32>,
    parts: &mut KVec<u32>,
    prog: &mut KVec<u32>,
    floor: u32,
) -> Result<(), Fail> {
    while let Some(op) = ops.as_slice().last() {
        if *op == OPS_OPEN || *op < floor {
            break;
        }
        reduce(ops, parts, prog)?;
    }
    Ok(())
}

/// The `fail` operand word of a malformed expression: the loosest operator pending below the
/// first group barrier, for the `expected an expression after` body.
fn loosest(ops: &KVec<u32>) -> Option<u32> {
    let mut found: Option<u32> = None;
    for op in ops.as_slice() {
        if *op == OPS_OPEN {
            break;
        }
        if *op == OPS_AND_IMPLICIT {
            continue;
        }
        found = match found {
            Some(prev) if prev <= *op => Some(prev),
            _ => Some(*op),
        };
    }
    found
}

fn op_word(op: u32) -> &'static [u8] {
    match op {
        OPS_NOT => b"!",
        OPS_AND => b"-a",
        _ => b"-o",
    }
}

/// One `-size` operand: the bound `n`, its unit in bytes, the relation of §5.2 (`-1` less,
/// `0` exact, `1` greater) and the unit class (`0` = `c`, `1` = `b`/bare, `2` = `k`/`M`/`G`).
#[derive(Clone, Copy)]
struct SizeSpec {
    n: u64,
    unit: u32,
    rel: i8,
    cls: u8,
}

/// One `-mtime` operand: the day bound and its relation (`-1`/`0`/`1`, §5.2).
#[derive(Clone, Copy)]
struct MtimeSpec {
    n: u64,
    rel: i8,
}

/// Sampled entry metadata of §5.4, carried on the walk stack across a post-order marker.
#[derive(Clone, Copy)]
struct Meta {
    size: u64,
    mode: u32,
    mtime: i64,
}

// A plus action owns one accumulated argv across roots and traversal waves.
struct Queue {
    argv: KVec<KBytes>,
    bytes: u64,
    from: usize,
    hole: usize,
}

/// Buffers must also drop when abort or timeout unwinds a parked
/// find frame without calling CmdFrame::release on the active command.
struct Owned {
    prog: KVec<u32>,
    globs: KVec<CompiledGlob>,
    roots: KVec<KBytes>,
    stack: KVec<KBytes>,
    stack_tags: KVec<u32>,
    stack_meta: KVec<Meta>,
    levels: KVec<u32>,
    entries: KVec<(KBytes, Kind)>,
    list: KVec<(KBytes, Kind)>,
    eval_work: KVec<u32>,
    eval_vals: KVec<u8>,
    eval_actions: KVec<u32>,
    drain: KVec<u32>,
    queues: KVec<Queue>,
    argv: KVec<KBytes>,
    args: KVec<KBytes>,
    samples: KVec<Meta>,
    paths: KVec<KBytes>,
    fmts: KVec<(KBytes, Option<&'static [u8]>)>,
    glob_pats: KVec<KBytes>,
    regexes: KVec<crate::regex::CompiledRegex>,
    sizes: KVec<SizeSpec>,
    mtimes: KVec<MtimeSpec>,
    newers: KVec<KBytes>,
    newer_times: KVec<(bool, i64)>,
    spans: KVec<u32>,
    alts: KVec<u32>,
    probe: Option<VfsAccess>,
    pending: Option<KBytes>,
    root_raw: KBytes,
    root_disp: KBytes,
    root_res: KBytes,
}

/// The resumable find walk and its saved action state.
struct Find {
    owned: Owned,
    probe_tag: u8,
    pending_tag: u32,
    maxdepth: u32,
    mindepth: u32,
    phase: u8,
    status: i32,
    start_ns: u64,
    sort: Sort,
    sorting: bool,
    push_marked: bool,
    stat_done: bool,
    read_done: bool,
    post: bool,
    has_empty: bool,
    needs_stat: bool,
    has_prune: bool,
    pre_done: bool,
    cur_pre: u8,
    fallback_prune: bool,
    refs_done: bool,
    ref_idx: u32,
    eval_collect: bool,
    eval_pruned: bool,
    meta_size: u64,
    meta_mode: u32,
    meta_mtime: i64,
    has_action: bool,
    act_at: u32,
    queue: usize,
    drain_at: usize,
    copy_at: usize,
    argv_bytes: u64,
    holes: usize,
    operand: bool,
    cmd_from: usize,
    scan_at: usize,
    sample_at: usize,
    path_at: usize,
    defer: bool,
    fmt_at: usize,
    fmt_pad: usize,
    stats: FindTraceStats,
    final_stats: FindTraceStats,
}

impl Deref for Find {
    type Target = Owned;
    fn deref(&self) -> &Owned {
        &self.owned
    }
}

impl DerefMut for Find {
    fn deref_mut(&mut self) -> &mut Owned {
        &mut self.owned
    }
}

impl Find {
    fn new(ctx: &CmdCtx<'_>) -> Result<Self, Fail> {
        let b = ctx.live_budget();
        Ok(Self {
            owned: Owned {
                prog: KVec::new_in(b),
                globs: KVec::new_in(b),
                roots: KVec::new_in(b),
                stack: KVec::new_in(b),
                stack_tags: KVec::new_in(b),
                stack_meta: KVec::new_in(b),
                levels: KVec::new_in(b),
                entries: KVec::new_in(b),
                list: KVec::new_in(b),
                eval_work: KVec::new_in(b),
                eval_vals: KVec::new_in(b),
                eval_actions: KVec::new_in(b),
                drain: KVec::new_in(b),
                queues: KVec::new_in(b),
                argv: KVec::new_in(b),
                args: KVec::new_in(b),
                samples: KVec::new_in(b),
                paths: KVec::new_in(b),
                fmts: KVec::new_in(b),
                glob_pats: KVec::new_in(b),
                regexes: KVec::new_in(b),
                sizes: KVec::new_in(b),
                mtimes: KVec::new_in(b),
                newers: KVec::new_in(b),
                newer_times: KVec::new_in(b),
                spans: KVec::new_in(b),
                alts: KVec::new_in(b),
                probe: None,
                pending: None,
                root_raw: KBytes::new_in(b),
                root_disp: KBytes::new_in(b),
                root_res: KBytes::new_in(b),
            },
            probe_tag: 0,
            pending_tag: 0,
            // The walk tag encodes depth in 16 bits, so the effective bound never exceeds it.
            maxdepth: TAG_DEPTH,
            mindepth: 0,
            phase: PH_ROOT,
            status: 0,
            start_ns: 0,
            sort: Sort::new(0),
            sorting: false,
            push_marked: false,
            stat_done: false,
            read_done: false,
            post: false,
            has_empty: false,
            needs_stat: false,
            has_prune: false,
            pre_done: false,
            cur_pre: PRE_DESCEND,
            fallback_prune: false,
            refs_done: false,
            ref_idx: 0,
            eval_collect: true,
            eval_pruned: false,
            meta_size: 0,
            meta_mode: 0,
            meta_mtime: 0,
            has_action: false,
            act_at: 0,
            queue: 0,
            drain_at: 0,
            copy_at: 0,
            argv_bytes: 0,
            holes: 0,
            operand: false,
            cmd_from: 0,
            scan_at: 0,
            sample_at: 0,
            path_at: 0,
            defer: false,
            fmt_at: 0,
            fmt_pad: 0,
            stats: FindTraceStats::default(),
            final_stats: FindTraceStats::default(),
        })
    }

    /// Scans the expression of §5.1 into `prog` and `globs`; `Ok(true)` is a written diagnostic.
    #[inline(never)]
    fn scan(&mut self, ctx: &mut CmdCtx<'_>, args: &[KBytes], from: usize) -> Result<bool, Fail> {
        let b = ctx.live_budget().clone();

        let mut ops = KVec::<u32>::new_in(&b);
        let mut parts = KVec::<u32>::new_in(&b);
        let mut expect = true;
        let mut command = 0;
        let mut i = from;
        while let Some(w) = args.get(i).map(KBytes::as_slice) {
            let Some((code, step)) = word_of(w) else {
                // A word of no token: a late path operand, or a predicate this slice does not know.
                return if w.first() == Some(&b'-') {
                    diag1(ctx, b"unknown predicate '", w, b"'")
                } else {
                    diag1(ctx, b"paths must precede expression: `", w, b"'")
                };
            };
            match code {
                T_OPEN | T_NOT => {
                    if !expect {
                        push_and(&mut ops, &mut parts, &mut self.prog)?;
                    }
                    let top = if code == T_OPEN { OPS_OPEN } else { OPS_NOT };
                    ops.try_push(top)?;
                    expect = true;
                }
                T_CLOSE => {
                    if !has_open(&ops) {
                        return match (expect, loosest(&ops)) {
                            (true, Some(op)) => diag_expected(ctx, op),
                            _ => diag1(ctx, b"unexpected `)'", b"", b""),
                        };
                    }
                    if expect {
                        return diag_missing(ctx);
                    }
                    reduce_down(&mut ops, &mut parts, &mut self.prog, OPS_OR)?;
                    ops.pop();
                    expect = false;
                }
                T_AND | T_OR => {
                    if expect {
                        return match loosest(&ops) {
                            Some(op) => diag_expected(ctx, op),
                            None if has_open(&ops) => diag_missing(ctx),
                            None => diag1(ctx, b"invalid expression", b"", b""),
                        };
                    }
                    let prec = if code == T_AND { OPS_AND } else { OPS_OR };
                    reduce_down(&mut ops, &mut parts, &mut self.prog, prec)?;
                    ops.try_push(prec)?;
                    expect = true;
                }
                G_MAX | G_MIN => {
                    let v = args.get(i + 1).and_then(|a| depth_value(a.as_slice())).unwrap_or(0);
                    if code == G_MAX { self.maxdepth = v.min(TAG_DEPTH) } else { self.mindepth = v }
                    i += 2;
                    continue;
                }
                G_DEPTH => {
                    self.post = true;
                    i += 1;
                    continue;
                }
                _ => {
                    if !expect {
                        push_and(&mut ops, &mut parts, &mut self.prog)?;
                    }
                    let (opcode, aux) = if code == OP_EXEC {
                        let from = i + 1;
                        i = *self.eval_work.get(command).ok_or(Fail::Arguments)? as usize;
                        command += 1;
                        self.has_action = true;
                        self.defer = true;
                        if args.get(i).is_some_and(|a| a.as_slice() == b"+") {
                            let id = self.queues.len() as u32;
                            self.queues.try_push(Queue {
                                argv: KVec::new_in(&b), bytes: 0, from, hole: i - 1,
                            })?;
                            (OP_PLUS, id)
                        } else {
                            (OP_EXEC, from as u32)
                        }
                    } else {
                        let Some(leaf) = self.leaf(ctx, args, i, code)? else { return Ok(true) };
                        leaf
                    };
                    push_node(&mut self.prog, opcode, aux)?;
                    parts.try_push(self.prog.len() as u32 - 1)?;
                    expect = false;
                    i += 1 + usize::from(step);
                    continue;
                }
            }
            i += 1;
        }
        if has_open(&ops) {
            return match loosest(&ops) {
                Some(op) => diag_expected(ctx, op),
                None => diag_missing(ctx),
            };
        }
        if expect {
            if let Some(op) = loosest(&ops) {
                return diag_expected(ctx, op);
            }
        }
        reduce_down(&mut ops, &mut parts, &mut self.prog, OPS_OR)?;
        if self.post && negated_delete(self.prog.as_slice(), &mut ops)? {
            return diag1(ctx, b"refusing to evaluate `-delete' under negation", b"", b"");
        }
        self.analyze(ctx)?;
        Ok(false)
    }

    /// Derives the expression-wide facts of §5.4: whether metadata sampling and the prune
    /// pre-check apply, the subtree spans, and the top-level OR alternatives in source order.
    fn analyze(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        let b = ctx.live_budget().clone();
        self.spans.clear();
        self.alts.clear();
        for idx in 0..self.prog.len() {
            let node = *self.prog.as_slice().get(idx).unwrap_or(&0);
            match op_of(node) {
                OP_EMPTY | OP_SIZE | OP_PERM | OP_MTIME | OP_NEWER => self.needs_stat = true,
                OP_PRUNE => self.has_prune = true,
                _ => {}
            }
            let extra = match op_of(node) {
                OP_NOT => *self.spans.as_slice().get(aux_of(node) as usize).unwrap_or(&0),
                OP_AND | OP_OR => self
                    .spans
                    .as_slice()
                    .get(aux_of(node) as usize)
                    .unwrap_or(&0)
                    .saturating_add(*self.spans.as_slice().get(idx - 1).unwrap_or(&0)),
                _ => 0,
            };
            self.spans.try_push(extra.saturating_add(1))?;
        }
        if !self.prog.is_empty() {
            let mut stack = KVec::<u32>::new_in(&b);
            stack.try_push((self.prog.len() - 1) as u32)?;
            while let Some(at) = stack.pop() {
                match self.prog.as_slice().get(at as usize) {
                    Some(&node) if op_of(node) == OP_OR => {
                        stack.try_push(at - 1)?;
                        stack.try_push(aux_of(node))?;
                    }
                    Some(_) => self.alts.try_push(at)?,
                    None => {}
                }
            }
        }
        Ok(())
    }

    /// Parses one predicate or action of `code` into `(opcode, argument)`; `None` is a written
    /// diagnostic. The caller has already flushed the implicit AND of adjacency.
    #[inline(never)]
    fn leaf(&mut self, ctx: &mut CmdCtx<'_>, args: &[KBytes], i: usize, code: u32) -> Result<Option<(u32, u32)>, Fail> {
        let w = args.get(i).map_or(b"".as_slice(), KBytes::as_slice);
        let leaf = match code {
            OP_NAME | OP_INAME | OP_PATH | OP_IPATH => {
                let Some(v) = args.get(i + 1) else {
                    diag1(ctx, b"missing argument to `", w, b"'")?;
                    return Ok(None);
                };
                if glob_diag(ctx, v.as_slice())? {
                    return Ok(None);
                }
                let nocase = code == OP_INAME || code == OP_IPATH;
                (code, self.push_glob(ctx, v.as_slice(), nocase)?)
            }
            OP_REGEX | OP_IREGEX => {
                let Some(v) = args.get(i + 1) else {
                    diag1(ctx, b"missing argument to `", w, b"'")?;
                    return Ok(None);
                };
                (code, self.push_regex(ctx, v.as_slice(), code == OP_IREGEX)?)
            }
            OP_TYPE => {
                let Some(v) = args.get(i + 1) else {
                    diag1(ctx, b"missing argument to `", w, b"'")?;
                    return Ok(None);
                };
                match v.as_slice() {
                    b"f" => (OP_TYPE, 0),
                    b"d" => (OP_TYPE, 1),
                    other => {
                        diag1(ctx, b"Unknown argument to -type: ", other, b"")?;
                        return Ok(None);
                    }
                }
            }
            OP_SIZE | OP_PERM | OP_MTIME | OP_NEWER => {
                let Some(v) = args.get(i + 1) else {
                    diag1(ctx, b"missing argument to `", w, b"'")?;
                    return Ok(None);
                };
                let aux = match code {
                    OP_SIZE => match size_spec(v.as_slice()) {
                        Some(spec) => {
                            let index = self.sizes.len() as u32;
                            self.sizes.try_push(spec)?;
                            index
                        }
                        None => {
                            invalid_arg(ctx, v.as_slice(), w)?;
                            return Ok(None);
                        }
                    },
                    OP_PERM => match perm_spec(v.as_slice()) {
                        Some(aux) => aux,
                        None => {
                            invalid_arg(ctx, v.as_slice(), w)?;
                            return Ok(None);
                        }
                    },
                    OP_MTIME => match mtime_spec(v.as_slice()) {
                        Some(spec) => {
                            let index = self.mtimes.len() as u32;
                            self.mtimes.try_push(spec)?;
                            index
                        }
                        None => {
                            invalid_arg(ctx, v.as_slice(), w)?;
                            return Ok(None);
                        }
                    },
                    _ => {
                        let index = self.newers.len() as u32;
                        self.newers.try_push(bytes_in(v.as_slice(), ctx.live_budget())?)?;
                        index
                    }
                };
                (code, aux)
            }
            OP_PRUNE => (OP_PRUNE, NO_AUX),
            OP_EMPTY => {
                self.has_empty = true;
                (OP_EMPTY, NO_AUX)
            }
            OP_PRINTF => {
                let Some(v) = args.get(i + 1) else {
                    diag1(ctx, b"missing argument to `", w, b"'")?;
                    return Ok(None);
                };
                self.has_action = true;
                (OP_PRINTF, self.push_fmt(ctx, v.as_slice())?)
            }
            OP_DELETE => {
                // `-delete` is an action, and it forces the post-order walk of §5.1.
                self.has_action = true;
                self.post = true;
                (OP_DELETE, NO_AUX)
            }
            OP_PRINT => {
                self.has_action = true;
                (OP_PRINT, NO_AUX)
            }
            _ => {
                self.has_action = true;
                (OP_PRINT0, NO_AUX)
            }
        };
        Ok(Some(leaf))
    }

    /// Doubles every backslash outside a character class: the oracle's glob conversion keeps a
    /// backslash literal, so `a\*` is a backslash followed by a wildcard (§5.2 case 34).
    fn glob_escape(pattern: &[u8], b: &Budget) -> Result<KBytes, Fail> {
        let mut out = KBytes::new_in(b);
        let mut in_class = false;
        let mut fresh = false;
        for &c in pattern {
            if in_class {
                out.try_push(c)?;
                if c == b']' && !fresh {
                    in_class = false;
                } else if c != b'^' {
                    fresh = false;
                }
                continue;
            }
            match c {
                b'\\' => {
                    out.try_push(b'\\')?;
                    out.try_push(b'\\')?;
                }
                b'[' => {
                    in_class = true;
                    fresh = true;
                    out.try_push(c)?;
                }
                _ => out.try_push(c)?,
            }
        }
        Ok(out)
    }

    /// Compiles one `-name`/`-iname`/`-path`/`-ipath` pattern; an invalid pattern keeps `NO_GLOB`
    /// and never matches. The source pattern is kept for the `-path` root quirk of §5.2.
    #[inline(never)]
    fn push_glob(&mut self, ctx: &CmdCtx<'_>, pattern: &[u8], nocase: bool) -> Result<u32, Fail> {
        let b = ctx.live_budget().clone();
        let depth = ctx.limits().vals[I_CALL_DEPTH].min(u64::from(u32::MAX)) as u32;
        let opts = GlobOptions { extglob: false, nocase, pathname: false, dotglob: true, max_extglob_depth: depth };
        let escaped = Self::glob_escape(pattern, &b)?;
        match CompiledGlob::compile(escaped.as_slice(), opts, &b) {
            Ok(glob) => {
                let index = self.globs.len() as u32;
                self.globs.try_push(glob)?;
                self.glob_pats.try_push(bytes_in(pattern, &b)?)?;
                Ok(index)
            }
            Err(GlobError::Mem(err)) => Err(err.into()),
            Err(_) => Ok(NO_GLOB),
        }
    }

    /// Compiles one `-regex`/`-iregex` pattern on the shared extended engine; a syntax error
    /// keeps `NO_GLOB` and never matches, while an engine cap fails loudly (§5.2).
    fn push_regex(&mut self, ctx: &CmdCtx<'_>, pattern: &[u8], nocase: bool) -> Result<u32, Fail> {
        use crate::regex::{CompileLimits, CompiledRegex, RegexError, RegexFlags, RegexMode};
        let b = ctx.live_budget().clone();
        let flags = RegexFlags { ignore_case: nocase, ..RegexFlags::default() };
        match CompiledRegex::compile(pattern, RegexMode::Extended, flags, CompileLimits::default(), &b) {
            Ok(re) => {
                let index = self.regexes.len() as u32;
                self.regexes.try_push(re)?;
                Ok(index)
            }
            Err(RegexError::Mem(e)) => Err(e.into()),
            Err(RegexError::CompileCap(_)) => Err(Fail::Work),
            Err(_) => Ok(NO_GLOB),
        }
    }

    /// The filesystem path of one walk entry: the resolved root followed by the display suffix
    /// (§5.1). An empty operand walks the current directory while displaying `/name` paths.
    fn vpath(&self, display: &[u8], b: &Budget) -> Result<KBytes, Fail> {
        let mut out = KBytes::new_in(b);
        out.try_extend_from_slice(self.root_res.as_slice())?;
        if let Some(suffix) = display.get(self.root_disp.len()..) {
            out.try_extend_from_slice(suffix)?;
        }
        Ok(out)
    }

    fn begin_root(&mut self, raw: &[u8]) -> Result<(), Fail> {
        self.root_raw.clear();
        self.root_raw.try_extend_from_slice(raw)?;
        self.root_disp.clear();
        self.root_disp.try_extend_from_slice(display_of(raw))?;
        self.stack.clear();
        self.stack_tags.clear();
        self.stack_meta.clear();
        self.entries.clear();
        self.list.clear();
        self.sorting = false;
        self.levels.clear();
        self.pending = None;
        self.meta_size = 0;
        self.meta_mode = 0;
        self.meta_mtime = 0;
        self.pre_done = false;
        self.cur_pre = PRE_DESCEND;
        self.fallback_prune = false;
        self.start_ns = 0;
        self.stats = FindTraceStats::default();
        self.phase = PH_CLOCK;
        Ok(())
    }

    /// Reports one root the VFS could not reach; the walk continues with the later roots (§5.1).
    fn root_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace {
            return Err(MemError::Ceiling.into());
        }
        let parts = [b"find: ".as_slice(), self.root_raw.as_slice(), b": ", fs_err::reason(code).as_bytes(), b"\n"];
        support::write_stderr_parts(ctx, &parts)?;
        self.status = 1;
        Ok(())
    }

    /// Publishes the trace pair of one successful root (§5.3): `summary` then `searchPath`.
    #[inline(never)]
    fn end_root(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<(), Fail> {
        let end_ns = match outcome {
            Some(Outcome::Clock { monotonic_ns, .. }) => monotonic_ns,
            _ => self.start_ns,
        };
        let stats = self.final_stats;
        ctx.emit_find_trace_exact(self.root_disp.as_slice(), self.start_ns, end_ns, &stats)?;
        self.phase = PH_ROOT;
        Ok(())
    }

    /// Counts one visited node, charging its work and bounding the walk by the traversal limits.
    #[inline(never)]
    fn count_node(&mut self, ctx: &mut CmdCtx<'_>, depth: u32) -> Result<(), Fail> {
        let entries = ctx.limits().vals[I_TRAVERSAL_ENTRIES];
        let depths = ctx.limits().vals[I_TRAVERSAL_DEPTH];
        ctx.charge_work(1)?;
        self.stats.node_count = self.stats.node_count.saturating_add(1);
        if self.stats.node_count > entries {
            return Err(MemError::Limit(limits::id_of_index(I_TRAVERSAL_ENTRIES)).into());
        }
        if u64::from(depth) > depths {
            return Err(MemError::Limit(limits::id_of_index(I_TRAVERSAL_DEPTH)).into());
        }
        // The walk revisits shallow depths after a deep branch, so the counters only ever grow.
        let at = depth as usize;
        if self.levels.len() <= at {
            self.levels.try_resize(at + 1, 0)?;
        }
        let count = &mut self.levels.as_mut_slice()[at];
        *count = count.saturating_add(1);
        Ok(())
    }

    /// `sum over levels of ceil(level nodes / 500)`: the logical batch count of §5.3.
    fn batch_count(&self) -> u64 {
        let mut total = 0u64;
        for count in self.levels.as_slice() {
            total = total.saturating_add(u64::from(*count).div_ceil(500));
        }
        total
    }

    /// Handles one popped entry: counts it, then asks the VFS for what the expression needs.
    fn pop_node(&mut self, ctx: &mut CmdCtx<'_>, display: KBytes, tag: u32, meta: Meta) -> Result<(), Fail> {
        if tag_post(tag) {
            self.pending = Some(display);
            self.pending_tag = tag;
            self.stat_done = true;
            self.read_done = true;
            self.meta_size = meta.size;
            self.meta_mode = meta.mode;
            self.meta_mtime = meta.mtime;
            self.pre_done = true;
            self.phase = PH_NODE;
            return Ok(());
        }
        self.count_node(ctx, tag_depth(tag))?;
        self.pending = Some(display);
        self.pending_tag = tag;
        self.stat_done = false;
        self.read_done = false;
        self.meta_size = 0;
        self.meta_mode = 0;
        self.meta_mtime = 0;
        self.pre_done = false;
        self.cur_pre = PRE_DESCEND;
        self.fallback_prune = false;
        self.phase = PH_NODE;
        Ok(())
    }

    /// Advances the pending entry through its metadata and listing phases, then evaluates it.
    #[inline(never)]
    fn step_node(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        // The prune pre-check runs before any listing, so an early prune skips it (§5.4).
        if !self.pre_done && !self.post && self.has_prune && self.pending.is_some() && !tag_post(self.pending_tag) {
            self.cur_pre = self.precheck(ctx)?;
            self.pre_done = true;
        }
        let Some(display) = self.pending.as_ref() else {
            self.phase = PH_WALK;
            return Ok(());
        };
        let tag = self.pending_tag;
        let (kind, depth) = (tag_kind(tag), tag_depth(tag));
        if self.needs_stat && !self.stat_done {
            let path = self.vpath(display.as_slice(), ctx.live_budget())?;
            let access = VfsAccess::stat(ctx, path.as_slice(), false)?;
            self.probe = Some(access);
            self.probe_tag = PT_STAT;
            return Ok(());
        }
        let descend = kind == Kind::Dir && depth < self.maxdepth;
        let early = self.cur_pre == PRE_EARLY && kind == Kind::Dir;
        if kind == Kind::Dir && (descend || self.has_empty) && !self.read_done && !early {
            let path = self.vpath(display.as_slice(), ctx.live_budget())?;
            let access = VfsAccess::read_dir(ctx, path.as_slice(), false)?;
            self.probe = Some(access);
            self.probe_tag = PT_READ;
            return Ok(());
        }
        if self.cur_pre == PRE_INCONCLUSIVE && kind == Kind::Dir && descend && !self.prog.is_empty() {
            // The fallback descent decision: the full expression without its actions (§5.4).
            let root = (self.prog.len() - 1) as u32;
            let (_, pruned) = self.eval_sync(ctx, root)?;
            self.fallback_prune = pruned;
        }
        self.finish_node(ctx)
    }

    /// Evaluates the pending entry in its result phase and queues its children (§5.1, §5.4).
    #[inline(never)]
    fn finish_node(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let Some(display) = self.pending.take() else {
            self.phase = PH_WALK;
            return Ok(());
        };
        let tag = self.pending_tag;
        let (kind, depth) = (tag_kind(tag), tag_depth(tag));
        let post = tag_post(tag);
        let descend = kind == Kind::Dir && depth < self.maxdepth;
        // `-depth` evaluates a descended directory once, at its post marker (§5.1).
        let late = self.post && !post && descend;
        // The §5.4 evaluation accounting of this entry, charged at its result visit.
        if !self.prog.is_empty() {
            let add = if late {
                0
            } else if self.post || !self.has_prune {
                u64::from(depth >= self.mindepth)
            } else if self.cur_pre == PRE_EARLY && kind == Kind::Dir {
                u64::from(depth >= self.mindepth)
            } else if depth >= self.mindepth {
                2
            } else {
                1
            };
            self.stats.eval_calls = self.stats.eval_calls.saturating_add(add);
            if !self.post && self.cur_pre == PRE_EARLY && kind == Kind::Dir && !post {
                self.stats.early_prunes = self.stats.early_prunes.saturating_add(1);
            }
        }
        if !late && depth >= self.mindepth {
            if self.prog.is_empty() {
                if !self.has_action {
                    self.print(ctx, display.as_slice(), false)?;
                }
            } else {
                self.eval_work.clear();
                self.eval_vals.clear();
                if !self.defer {
                    self.eval_actions.clear();
                }
                self.act_at = self.eval_actions.len() as u32;
                self.eval_collect = true;
                self.eval_pruned = false;
                let root = (self.prog.len() as u32).saturating_sub(1);
                self.eval_work.try_push(word(W_EVAL, root))?;
                self.pending = Some(display);
                self.phase = PH_EVAL;
                return Ok(());
            }
        }
        if descend && !post {
            // Children queue in PH_PUSH, one per yield check: the sorted entries still pop from
            // the end, so the last name is queued first and the stack pops the first name first.
            self.pending = Some(display);
            self.push_marked = false;
            self.phase = PH_PUSH;
            return Ok(());
        }
        self.entries.clear();
        self.phase = PH_WALK;
        Ok(())
    }

    /// Queues the sorted children of the pending directory onto the walk stack, one per check.
    #[inline(never)]
    fn step_push(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            if self.fallback_prune {
                // A pruned subtree drops its children without queueing them (§5.4).
                self.entries.clear();
                self.pending = None;
                self.phase = PH_WALK;
                return Ok(None);
            }
            if self.post && !self.push_marked {
                // `-depth` marks a descended directory for its post visit before its children.
                self.push_marked = true;
                let tag = self.pending_tag;
                let mark = node_tag(tag_depth(tag), tag_kind(tag), tag_empty(tag), true);
                let mut slot = KBytes::new_in(ctx.live_budget());
                {
                    let Some(display) = self.pending.as_ref() else {
                        self.phase = PH_WALK;
                        return Ok(None);
                    };
                    slot.try_extend_from_slice(display.as_slice())?;
                }
                self.stack.try_push(slot)?;
                self.stack_tags.try_push(mark)?;
                let meta = Meta { size: self.meta_size, mode: self.meta_mode, mtime: self.meta_mtime };
                self.stack_meta.try_push(meta)?;
                ctx.charge_work(1)?;
                continue;
            }
            let Some((name, kind)) = self.entries.pop() else {
                self.pending = None;
                self.phase = PH_WALK;
                return Ok(None);
            };
            let b = ctx.live_budget().clone();
            let child = {
                let Some(display) = self.pending.as_ref() else {
                    self.phase = PH_WALK;
                    return Ok(None);
                };
                child_display(display.as_slice(), name.as_slice(), &b)?
            };
            let tag = self.pending_tag;
            self.stack.try_push(child)?;
            self.stack_tags.try_push(node_tag(tag_depth(tag) + 1, kind, false, false))?;
            self.stack_meta.try_push(Meta { size: 0, mode: 0, mtime: 0 })?;
            ctx.charge_work(1)?;
        }
    }

    /// Whether one top-level OR alternative of §5.4 is eligible for the prune pre-check: its
    /// whole subtree holds only boolean operators, name/path/regex tests, `-type` and `-prune`.
    fn alt_eligible(&self, alt: u32) -> bool {
        let span = *self.spans.as_slice().get(alt as usize).unwrap_or(&0);
        let start = (alt + 1).saturating_sub(span);
        for at in start..=alt {
            match self.prog.as_slice().get(at as usize) {
                Some(&node)
                    if matches!(
                        op_of(node),
                        OP_NOT
                            | OP_AND
                            | OP_OR
                            | OP_NAME
                            | OP_INAME
                            | OP_PATH
                            | OP_IPATH
                            | OP_REGEX
                            | OP_IREGEX
                            | OP_TYPE
                            | OP_PRUNE
                    ) => {}
                _ => return false,
            }
        }
        true
    }

    /// The §5.4 prune pre-check of one entry: follow the top-level OR alternatives in source
    /// order, stopping at the first true alternative, reached `-prune` or ineligible one.
    fn precheck(&mut self, ctx: &mut CmdCtx<'_>) -> Result<u8, Fail> {
        for idx in 0..self.alts.len() {
            let alt = *self.alts.as_slice().get(idx).unwrap_or(&0);
            if !self.alt_eligible(alt) {
                // A final conjunction can independently prune before listing
                // even after an action made a previous branch inconclusive
                // (48c). A bare prune still needs the full fallback (48).
                if self.defer && tag_kind(self.pending_tag) == Kind::Dir {
                    if let Some(&last) = self.alts.last() {
                        if self.prog.get(last as usize).is_some_and(|&n| op_of(n) == OP_AND)
                            && self.alt_eligible(last) && self.eval_sync(ctx, last)?.1
                        {
                            return Ok(PRE_EARLY);
                        }
                    }
                }
                return Ok(PRE_INCONCLUSIVE);
            }
            let (val, pruned) = self.eval_sync(ctx, alt)?;
            if pruned {
                return Ok(PRE_EARLY);
            }
            if val {
                return Ok(PRE_DESCEND);
            }
        }
        Ok(PRE_DESCEND)
    }

    /// One bounded, charged evaluation of the subtree at `root` against the pending entry: the
    /// §5.4 pre-check and fallback passes never record actions and charge one work unit per item,
    /// so a wide expression still feeds the fuel meter.
    fn eval_sync(&mut self, ctx: &mut CmdCtx<'_>, root: u32) -> Result<(bool, bool), Fail> {
        self.eval_work.clear();
        self.eval_vals.clear();
        self.eval_collect = false;
        self.eval_pruned = false;
        self.eval_work.try_push(word(W_EVAL, root))?;
        loop {
            ctx.charge_work(1)?;
            if let Some(matched) = self.eval_step(ctx)? {
                let pruned = self.eval_pruned;
                self.eval_collect = true;
                return Ok((matched, pruned));
            }
        }
    }

    /// Runs the pending expression evaluation one charged work item per yield check; the frame
    /// holds the stacks between checks, so a long expression resumes where it stopped.
    #[inline(never)]
    fn step_eval(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            ctx.charge_work(1)?;
            let Some(matched) = self.eval_step(ctx)? else {
                continue;
            };
            // The finished evaluation opens the action phase of the pending entry: every reached
            // explicit action runs or queues once, and the implicit print belongs to a match with
            // no action anywhere in the expression (§5.1).
            if self.has_action && !self.defer {
                self.act_at = 0;
                self.phase = PH_ACTION;
                return Ok(None);
            }
            let Some(display) = self.pending.take() else {
                self.phase = PH_WALK;
                return Ok(None);
            };
            if matched && !self.has_action {
                self.print(ctx, display.as_slice(), false)?;
            }
            return self.queue_kids(display);
        }
    }

    // Keep a single sample for the reached actions of one visit. An unselected
    // entry needs no storage. Never run a child during traversal or pre-check.
    fn save_visit(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let tag = self.pending_tag;
        let meta = Meta { size: self.meta_size, mode: self.meta_mode, mtime: self.meta_mtime };
        let display = self.pending.as_ref().ok_or(Fail::Arguments)?;
        ctx.charge_work(1)?;
        let path = bytes_in(display.as_slice(), ctx.live_budget())?;
        self.paths.try_push(path)?;
        self.samples.try_push(meta)?;
        self.eval_actions.try_push(word(VISIT, tag))?;
        Ok(())
    }

    fn saved_path(&mut self, ctx: &CmdCtx<'_>) -> Result<KBytes, Fail> {
        let i = self.path_at;
        self.path_at += 1;
        let path = self.paths.get_mut(i).ok_or(Fail::Arguments)?;
        Ok(core::mem::replace(path, KBytes::new_in(ctx.live_budget())))
    }

    // Copy at most one window per tick. The source is always a complete
    // argv word or the original display path, never parsed shell input.
    #[inline(never)]
    fn copy_arg(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        ctx.charge_work(1)?;
        let owned = &mut self.owned;
        let word = owned.args.get(self.cmd_from).ok_or(Fail::Arguments)?.as_slice();
        if word == b"+" {
            let queue = owned.queues.get_mut(self.queue).ok_or(Fail::Arguments)?;
            core::mem::swap(&mut owned.argv, &mut queue.argv);
            core::mem::swap(&mut self.argv_bytes, &mut queue.bytes);
            self.cmd_from = 0;
            return Ok(None);
        }
        if word == b";" {
            self.cmd_from = 0;
            self.argv_bytes = 0;
            let argv = core::mem::replace(&mut owned.argv, KVec::new_in(ctx.live_budget()));
            return Ok(Some(CmdPoll::Request { argv, stdin: super::NestedStdin::Empty }));
        }
        let source = if word == b"{}" {
            owned.pending.as_ref().ok_or(Fail::Arguments)?.as_slice()
        } else {
            word
        };
        if self.copy_at == 0 {
            let cap = ctx.limits().vals[limits::I_ARRAY_ELEMENTS];
            if owned.argv.len() as u64 >= cap {
                return Err(support::limit(ctx, "find", "array elements", cap, false, "maxArrayElements"));
            }
            let bytes = ctx.limits().vals[I_STRING_LENGTH];
            self.argv_bytes = self.argv_bytes.saturating_add(source.len() as u64);
            if self.argv_bytes > bytes {
                return Err(support::limit(ctx, "find", "string length", bytes, true, "maxStringLength"));
            }
            owned.argv.try_push(KBytes::new_in(ctx.live_budget()))?;
        }
        let end = self.copy_at.saturating_add(crate::fiber::BYTE_CHUNK).min(source.len());
        let dest = owned.argv.as_mut_slice().last_mut().ok_or(Fail::Arguments)?;
        dest.try_extend_from_slice(source.get(self.copy_at..end).ok_or(Fail::Arguments)?)?;
        self.copy_at = end;
        if end == source.len() {
            self.copy_at = 0;
            self.cmd_from += 1;
        }
        Ok(None)
    }

    /// Runs the recorded actions of the pending entry one per yield check (§5.4): the frame keeps
    /// the action cursor, so a slow action resumes where it stopped.
    #[inline(never)]
    fn step_action(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            if self.cmd_from != 0 {
                if let Some(poll) = self.copy_arg(ctx)? {
                    return Ok(Some(poll));
                }
                continue;
            }
            let Some(&node) = self.eval_actions.get(self.act_at as usize) else {
                if self.defer {
                    if let Some(&id) = self.drain.get(self.drain_at) {
                        ctx.charge_work(1)?;
                        self.drain_at += 1;
                        let q = self.queues.get_mut(id as usize).ok_or(Fail::Arguments)?;
                        let argv = core::mem::replace(&mut q.argv, KVec::new_in(ctx.live_budget()));
                        return Ok(Some(CmdPoll::Request { argv, stdin: super::NestedStdin::Empty }));
                    }
                    return Ok(Some(CmdPoll::Done(self.status)));
                }
                let Some(display) = self.pending.take() else {
                    self.phase = PH_WALK;
                    return Ok(None);
                };
                return self.queue_kids(display);
            };
            ctx.charge_work(1)?;
            if op_of(node) == OP_PLUS {
                self.queue = aux_of(node) as usize;
                let owned = &mut self.owned;
                let q = owned.queues.get_mut(self.queue).ok_or(Fail::Arguments)?;
                // Case 45: independent alternatives can reach the second
                // queue first. Record each queue once, on first use.
                self.cmd_from = if q.argv.is_empty() {
                    owned.drain.try_push(aux_of(node))?;
                    q.from
                } else {
                    q.hole
                };
                core::mem::swap(&mut owned.argv, &mut q.argv);
                core::mem::swap(&mut self.argv_bytes, &mut q.bytes);
                self.act_at += 1;
                continue;
            }
            if op_of(node) == OP_EXEC {
                self.cmd_from = aux_of(node) as usize;
                self.act_at += 1;
                continue;
            }
            if op_of(node) == ROOT {
                self.root_disp = self.saved_path(ctx)?;
                self.root_res = self.saved_path(ctx)?;
                self.act_at += 1;
                continue;
            }
            if op_of(node) == VISIT {
                self.pending = Some(self.saved_path(ctx)?);
                self.pending_tag = aux_of(node);
                let meta = *self.samples.get(self.sample_at).ok_or(Fail::Arguments)?;
                self.meta_size = meta.size;
                self.meta_mode = meta.mode;
                self.meta_mtime = meta.mtime;
                self.sample_at += 1;
                self.act_at += 1;
                continue;
            }
            let Some(display) = self.pending.take() else {
                self.phase = PH_WALK;
                return Ok(None);
            };
            let op = op_of(node);
            if op == OP_PRINTF {
                let done = self.render(ctx, aux_of(node), display.as_slice())?;
                self.pending = Some(display);
                if !done {
                    continue;
                }
                self.act_at = self.act_at.saturating_add(1);
                continue;
            }
            if op == OP_DELETE {
                action_work(ctx, display.len())?;
                // A removal counts as a result even when it fails (§5.3), and it leaves its reply
                // to `del_reply`, which resumes this same phase.
                let path = self.vpath(display.as_slice(), ctx.live_budget())?;
                self.pending = Some(display);
                self.probe = Some(VfsAccess::remove(ctx, path.as_slice(), false, false)?);
                self.probe_tag = PT_DEL;
                return Ok(None);
            }
            self.print(ctx, display.as_slice(), op == OP_PRINT0)?;
            self.pending = Some(display);
            self.act_at = self.act_at.saturating_add(1);
        }
    }

    /// Ends the pending entry after its last action: a descended directory still queues its
    /// children, every other entry returns to the walk (§5.1).
    fn queue_kids(&mut self, display: KBytes) -> Result<Option<CmdPoll>, Fail> {
        let tag = self.pending_tag;
        if tag_kind(tag) == Kind::Dir && tag_depth(tag) < self.maxdepth && !tag_post(tag) {
            self.pending = Some(display);
            self.push_marked = false;
            self.phase = PH_PUSH;
        } else {
            self.entries.clear();
            self.phase = PH_WALK;
        }
        Ok(None)
    }

    /// One work item of the pending expression evaluation (short-circuit, no recursion): the work
    /// stack, the value stack and the recorded actions live on the frame, so the state survives a
    /// yield between items. `Some(matched)` is the finished evaluation.
    #[inline(never)]
    fn eval_step(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<bool>, Fail> {
        let Some(item) = self.eval_work.pop() else {
            return Ok(Some(self.eval_vals.pop() == Some(1)));
        };
        let tag = self.pending_tag;
        let (kind, empty) = (tag_kind(tag), tag_empty(tag));
        match op_of(item) {
            W_EVAL => {
                let at = aux_of(item) as usize;
                let Some(node) = self.prog.get(at).copied() else {
                    return Ok(Some(false));
                };
                match op_of(node) {
                    OP_NOT => {
                        self.eval_work.try_push(word(W_NOT, 0))?;
                        self.eval_work.try_push(word(W_EVAL, aux_of(node)))?;
                    }
                    OP_AND | OP_OR => {
                        let code = if op_of(node) == OP_AND { W_AND } else { W_OR };
                        self.eval_work.try_push(word(code, at as u32))?;
                        self.eval_work.try_push(word(W_EVAL, aux_of(node)))?;
                    }
                    op => {
                        let hit = match op {
                            OP_NAME | OP_INAME => {
                                let index = aux_of(node);
                                let name =
                                    self.pending.as_ref().map_or(b"".as_slice(), |d| basename(d.as_slice()));
                                match self.globs.get(index as usize) {
                                    Some(glob) if index != NO_GLOB => glob_hit(ctx, glob, name)?,
                                    _ => false,
                                }
                            }
                            OP_PATH | OP_IPATH => {
                                let index = aux_of(node);
                                let pat = self
                                    .glob_pats
                                    .as_slice()
                                    .get(index as usize)
                                    .map(KBytes::as_slice)
                                    .unwrap_or(b"");
                                let blocked = index == NO_GLOB
                                    || path_anomaly(self.root_disp.as_slice(), pat, op == OP_IPATH);
                                let subject =
                                    self.pending.as_ref().map_or(b"".as_slice(), |d| d.as_slice());
                                match self.globs.get(index as usize) {
                                    Some(glob) if !blocked => glob_hit(ctx, glob, subject)?,
                                    _ => false,
                                }
                            }
                            OP_REGEX | OP_IREGEX => {
                                let index = aux_of(node);
                                // The display and the pattern set are disjoint fields of the
                                // owned bag, so the search reads one while the engine
                                // state of the other is taken mutably.
                                let owned = &mut self.owned;
                                let subject = owned.pending.as_ref().map_or(b"".as_slice(), |d| d.as_slice());
                                match owned.regexes.as_mut_slice().get_mut(index as usize) {
                                    Some(re) if index != NO_GLOB => regex_hit(ctx, re, subject)?,
                                    _ => false,
                                }
                            }
                            OP_TYPE => {
                                let want = aux_of(node);
                                u32::from(kind_code(kind)) == want && kind != Kind::Symlink
                            }
                            OP_EMPTY => empty,
                            OP_PRUNE => {
                                self.eval_pruned = true;
                                true
                            }
                            OP_SIZE => match self.sizes.as_slice().get(aux_of(node) as usize) {
                                Some(spec) => size_hit(spec, self.meta_size),
                                None => false,
                            },
                            OP_PERM => {
                                let aux = aux_of(node);
                                let (kind, mask) = (aux >> 12, aux & 0xFFF);
                                let bits = self.meta_mode & mask;
                                match kind {
                                    1 => bits == mask,
                                    2 => bits != 0,
                                    _ => (self.meta_mode & 0o7777) == mask,
                                }
                            }
                            OP_MTIME => match self.mtimes.as_slice().get(aux_of(node) as usize) {
                                Some(spec) => mtime_hit(spec, ctx.virt_ms(), self.meta_mtime),
                                None => false,
                            },
                            OP_NEWER => match self.newer_times.as_slice().get(aux_of(node) as usize) {
                                Some(&(true, t)) => self.meta_mtime > t,
                                _ => false,
                            },
                            _ => {
                                if self.eval_collect {
                                    if self.defer && self.act_at as usize == self.eval_actions.len() {
                                        self.save_visit(ctx)?;
                                    }
                                    self.stats.results_found = self.stats.results_found.saturating_add(1);
                                    self.eval_actions.try_push(node)?;
                                }
                                true
                            }
                        };
                        self.eval_vals.try_push(u8::from(hit))?;
                    }
                }
            }
            _ => {
                let value = self.eval_vals.pop().unwrap_or(0);
                if op_of(item) == W_NOT {
                    self.eval_vals.try_push(u8::from(value == 0))?;
                } else {
                    let short = if op_of(item) == W_AND { value == 0 } else { value != 0 };
                    if short {
                        self.eval_vals.try_push(u8::from(value != 0))?;
                    } else {
                        self.eval_work.try_push(word(W_EVAL, aux_of(item).saturating_sub(1)))?;
                    }
                }
            }
        }
        Ok(None)
    }

    fn print(&mut self, ctx: &mut CmdCtx<'_>, display: &[u8], zero: bool) -> Result<(), Fail> {
        action_work(ctx, display.len())?;
        ctx.stdout(display)?;
        ctx.stdout(if zero { b"\0".as_slice() } else { b"\n".as_slice() })?;
        if !self.has_action {
            self.stats.results_found = self.stats.results_found.saturating_add(1);
        }
        Ok(())
    }

    /// Decodes and stores one `-printf` format (§5.2): the literal escapes resolve once, at
    /// parse time, into the byte string the action renders.
    fn push_fmt(&mut self, ctx: &mut CmdCtx<'_>, raw: &[u8]) -> Result<u32, Fail> {
        let b = ctx.live_budget().clone();
        let cap = ctx.limits().vals[I_STRING_LENGTH] as usize;
        let mut exceeded = false;
        let fmt = {
            let mut work = |units| ctx.charge_work(units).map_err(|_| exceeded = true);
            process_format_escapes(raw, cap, &b, &mut work)
        }
        .map_err(|e| match e {
            _ if exceeded => Fail::Work,
            FormatLimitKind::Mem(err) => Fail::Mem(err),
            _ => Fail::StringLength,
        })?;
        let limit = inspect_fmt(fmt.as_slice(), &mut self.needs_stat);
        let index = self.fmts.len() as u32;
        self.fmts.try_push((fmt, limit))?;
        Ok(index)
    }

    /// `%P`: the display path without the walked root (§5.2); a slash-only root keeps it whole.
    fn rel<'a>(&self, display: &'a [u8]) -> &'a [u8] {
        match display.get(self.root_disp.len()..) {
            Some([b'/', relative @ ..]) => relative,
            Some([_, ..]) => display,
            _ => b"",
        }
    }

    /// Advance by one directive or one literal chunk per action tick. The entry, action
    /// index and result count stay put until the whole format has been written.
    #[inline(never)]
    fn render(&mut self, ctx: &mut CmdCtx<'_>, index: u32, display: &[u8]) -> Result<bool, Fail> {
        let resume = self.fmt_pad != 0;
        if resume {
            spaces(ctx, &mut self.fmt_pad)?;
            if self.fmt_pad != 0 {
                return Ok(false);
            }
        }
        let Some((fmt, limit)) = self.fmts.get(index as usize) else {
            return Ok(true);
        };
        if let Some(what) = limit {
            return Err(fmt_limit(ctx, what));
        }
        let fmt = fmt.as_slice();
        let at = self.fmt_at;
        let tail = fmt.get(at..).unwrap_or_default();
        let end = if tail.first() == Some(&b'%') {
            let Some(mut f) = field_at(fmt, at) else { return Ok(true) };
            if resume && f.left {
                // Only a split %T surrogate can follow the trailing padding.
                if f.suffix.len() == 4 {
                    ctx.stdout(REPLACEMENT)?;
                }
            } else {
                if resume {
                    f.width = 0;
                } else {
                    // Charge long digit runs and path scans even when precision suppresses output.
                    let path = if matches!(f.conv, b'p' | b'P' | b'f' | b'h') { display.len() } else { 0 };
                    action_work(ctx, (f.end - at).saturating_add(path))?;
                }
                self.field(ctx, &mut f, display)?;
                if f.pad != 0 {
                    self.fmt_pad = f.pad;
                    return Ok(false);
                }
            }
            f.end
        } else {
            let run = tail.get(..BYTE_CHUNK).unwrap_or(tail);
            let len = run.iter().position(|&b| b == b'%').unwrap_or(run.len());
            ctx.charge_work(1)?;
            ctx.stdout(run.get(..len).unwrap_or_default())?;
            at + len
        };
        let done = end == fmt.len();
        self.fmt_at = if done { 0 } else { end };
        Ok(done)
    }

    /// Writes one parsed directive (§5.2): a conversion takes its padded value from the entry, a
    /// lone `%%` is the marker itself and anything else keeps its own text.
    fn field(&self, ctx: &mut CmdCtx<'_>, f: &mut Field<'_>, display: &[u8]) -> Result<(), Fail> {
        let mut nb = [0u8; 24];
        let mut mode = [0u8; 10];
        let value: &[u8] = match f.conv {
            b'p' => display,
            b'f' => basename(display),
            b'h' => dirname(display),
            b'P' => self.rel(display),
            b'd' => digits(&mut nb, u64::from(tag_depth(self.pending_tag)), 10),
            b's' => digits(&mut nb, self.meta_size, 10),
            b'm' => digits(&mut nb, u64::from(self.meta_mode & 0o777), 8),
            b'M' => {
                // A link reports its own mode under a `-` marker, so only a directory keeps `d`.
                let kind = if tag_kind(self.pending_tag) == Kind::Dir { Kind::Dir } else { Kind::File };
                support::mode_fmt::mode_string(kind, self.meta_mode, &mut mode);
                &mode
            }
            b't' => return self.strf(ctx, b"%a %b %e %H:%M:%S %Y", f),
            b'T' if f.suffix == b"@" => return self.epoch_at(ctx, f),
            b'T' => match t_suffix(f.suffix.first().copied().unwrap_or(0)) {
                Some(sfx) => return self.strf(ctx, sfx, f),
                None => {
                    // %T takes one UTF-16 unit. The low surrogate follows the field as
                    // literal text. Keep the pair intact unless padding or a cut separates it.
                    if f.suffix.len() == 4 {
                        if (0..3).contains(&f.prec) || (f.left && f.width > 3) {
                            put_field(ctx, f, &[b"%T", REPLACEMENT])?;
                            return if f.pad == 0 { ctx.stdout(REPLACEMENT) } else { Ok(()) };
                        }
                        f.pad = (f.width as usize).saturating_sub(3);
                        if f.pad != 0 {
                            return Ok(());
                        }
                        ctx.stdout(b"%T")?;
                        return ctx.stdout(f.suffix);
                    }
                    let suffix = f.suffix;
                    return put_field(ctx, f, &[b"%T", suffix]);
                }
            },
            b'%' if !f.left && !f.digits && f.prec < 0 => return ctx.stdout(b"%"),
            _ => return put_spec(ctx, f),
        };
        put_field(ctx, f, &[value])
    }

    /// Writes one strftime-backed field (§5.2): `%t` and the `%T` letters share the renderer of
    /// `date`, and the padding of a field applies to the bytes it returns.
    fn strf(&self, ctx: &mut CmdCtx<'_>, fmt: &[u8], f: &mut Field<'_>) -> Result<(), Fail> {
        let mut noop = |_: u64| Ok(());
        let text = format_strftime(fmt, self.meta_mtime.div_euclid(1000), None, 1024, 4096, ctx.live_budget(), &mut noop)
            .map_err(|e| match e {
                FormatLimitKind::Mem(err) => Fail::Mem(err),
                _ => Fail::Mem(MemError::Ceiling),
            })?;
        put_field(ctx, f, &[text.as_slice()])
    }

    /// Writes `%T@` (§5.2): the epoch seconds, then the milliseconds behind a dot with their
    /// trailing zeros dropped, and no dot at all for a whole second.
    fn epoch_at(&self, ctx: &mut CmdCtx<'_>, f: &mut Field<'_>) -> Result<(), Fail> {
        let magnitude = self.meta_mtime.unsigned_abs();
        let sign: &[u8] = if self.meta_mtime < 0 { b"-" } else { b"" };
        let mut buf = [0u8; 20];
        let seconds = support::fmt_u64(magnitude / 1000, &mut buf);
        let ms = magnitude % 1000;
        let fraction = [
            b'.',
            b'0' + (ms / 100) as u8,
            b'0' + ((ms / 10) % 10) as u8,
            b'0' + (ms % 10) as u8,
        ];
        let mut len = if ms == 0 { 0 } else { fraction.len() };
        while len > 2 && fraction.get(len - 1) == Some(&b'0') {
            len -= 1;
        }
        put_field(ctx, f, &[sign, seconds, fraction.get(..len).unwrap_or(b"")])
    }

    #[inline(never)]
    fn root_reply(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match reply {
            Ok(VfsReply::Info(stat)) => {
                if stat.kind == Kind::Symlink {
                    // A link root is visited with its own no-follow metadata, but only when the
                    // followed target exists; a dangling link reports missing (§5.4). The
                    // existence stat is not counted in `statCalls`.
                    self.meta_size = stat.size;
                    self.meta_mode = stat.mode;
                    self.meta_mtime = stat.mtime_ms;
                    let access = VfsAccess::stat(ctx, self.root_res.as_slice(), true)?;
                    self.probe = Some(access);
                    self.probe_tag = PT_FOLLOW;
                    return Ok(());
                }
                self.stats.stat_calls = self.stats.stat_calls.saturating_add(1);
                let b = ctx.live_budget().clone();
                let display = bytes_in(self.root_disp.as_slice(), &b)?;
                let tag = node_tag(0, stat.kind, false, false);
                self.pending = Some(display);
                self.pending_tag = tag;
                self.stat_done = false;
                self.read_done = false;
                self.stats.node_count = 0;
                self.stats.readdir_calls = 0;
                self.stats.eval_calls = 0;
                self.stats.results_found = 0;
                self.meta_size = stat.size;
                self.meta_mode = stat.mode;
                self.meta_mtime = stat.mtime_ms;
                self.root_ready(ctx)
            }
            Ok(_) => {
                self.root_diag(ctx, Code::Io)?;
                self.phase = PH_ROOT;
                Ok(())
            }
            Err(code) => {
                self.root_diag(ctx, code)?;
                self.phase = PH_ROOT;
                Ok(())
            }
        }
    }

    /// Counts the root node and applies the stat-gated `-empty` shortcut once its kind is settled.
    fn root_ready(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        self.count_node(ctx, 0)?;
        if self.defer {
            let owned = &mut self.owned;
            owned.paths.try_push(bytes_in(owned.root_disp.as_slice(), ctx.live_budget())?)?;
            owned.paths.try_push(bytes_in(owned.root_res.as_slice(), ctx.live_budget())?)?;
            owned.eval_actions.try_push(ROOT)?;
        }
        if self.needs_stat {
            self.stat_done = true;
            let kind = tag_kind(self.pending_tag);
            let empty = kind != Kind::Dir && self.meta_size == 0;
            self.pending_tag = node_tag(0, kind, empty, false);
        }
        self.phase = PH_NODE;
        Ok(())
    }

    /// Accepts a link root whose followed target exists (its no-follow metadata is already
    /// sampled); a dangling link root reports missing without a trace (§5.4).
    fn follow_reply(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match reply {
            Ok(VfsReply::Info(_)) => {
                self.stats.stat_calls = self.stats.stat_calls.saturating_add(1);
                let b = ctx.live_budget().clone();
                let display = bytes_in(self.root_disp.as_slice(), &b)?;
                let empty = self.needs_stat && self.meta_size == 0;
                self.pending = Some(display);
                self.pending_tag = node_tag(0, Kind::Symlink, empty, false);
                self.stat_done = self.needs_stat;
                self.read_done = false;
                self.stats.node_count = 0;
                self.stats.readdir_calls = 0;
                self.stats.eval_calls = 0;
                self.stats.results_found = 0;
                self.root_ready(ctx)
            }
            Ok(_) => {
                self.root_diag(ctx, Code::Io)?;
                self.phase = PH_ROOT;
                Ok(())
            }
            Err(code) => {
                self.root_diag(ctx, code)?;
                self.phase = PH_ROOT;
                Ok(())
            }
        }
    }

    fn stat_reply(&mut self, _ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        self.stats.stat_calls = self.stats.stat_calls.saturating_add(1);
        self.stat_done = true;
        if let (Ok(VfsReply::Info(stat)), true) = (reply, self.pending.is_some()) {
            self.meta_size = stat.size;
            self.meta_mode = stat.mode;
            self.meta_mtime = stat.mtime_ms;
            let empty = stat.kind != Kind::Dir && stat.size == 0;
            let depth = tag_depth(self.pending_tag);
            self.pending_tag = node_tag(depth, stat.kind, empty, false);
        }
        self.phase = PH_NODE;
        Ok(())
    }

    /// Ends one `-delete` (§5.3): the walk continues either way, and a refused removal reports the
    /// node-style words of the underlying `rm` against the display and the VFS paths.
    fn del_reply(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        self.act_at = self.act_at.saturating_add(1);
        self.phase = PH_ACTION;
        let Err(code) = reply else {
            return Ok(());
        };
        if code == Code::NoSpace {
            return Err(fs_err::fail_of(code));
        }
        // The last failure wins, including a delete after a synchronous child.
        self.status = 1;
        let Some(display) = self.pending.as_ref() else {
            return Ok(());
        };
        let path = self.vpath(display.as_slice(), ctx.live_budget())?;
        let parts: [&[u8]; 5] = [
            b"find: cannot delete '",
            display.as_slice(),
            b"': ",
            del_words(code),
            path.as_slice(),
        ];
        support::write_stderr_parts(ctx, &parts)?;
        ctx.stderr(b"'\n")
    }

    /// Stores one sampled `-newer` reference time (§5.4): the reference stat is sampled once
    /// before the walk and is not counted in `statCalls`; a missing reference never matches.
    fn ref_reply(&mut self, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        let sampled = match reply {
            Ok(VfsReply::Info(stat)) => (true, stat.mtime_ms),
            _ => (false, 0),
        };
        self.newer_times.try_push(sampled)?;
        self.ref_idx = self.ref_idx.saturating_add(1);
        self.phase = PH_REF;
        Ok(())
    }

    #[inline(never)]
    fn read_reply(&mut self, _ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        self.read_done = true;
        self.entries.clear();
        if let Ok(VfsReply::Entries(entries)) = reply {
            self.stats.readdir_calls = self.stats.readdir_calls.saturating_add(1);
            self.list = entries;
            self.phase = PH_COPY;
            return Ok(());
        }
        self.phase = PH_NODE;
        Ok(())
    }

    /// Copies the host listing into the frame's own budget, one entry per yield check, charging
    /// each name for its copy and its ordering pass (the `ls` host-listing meter), then orders
    /// the copy with one charged heapsort step per check.
    #[inline(never)]
    fn step_list(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            if !self.sorting {
                let Some((name, kind)) = self.list.pop() else {
                    let empty = self.entries.is_empty();
                    if self.pending.is_some() {
                        let tag = self.pending_tag;
                        let (depth, kind) = (tag_depth(tag), tag_kind(tag));
                        self.pending_tag = node_tag(depth, kind, empty, tag_post(tag));
                    }
                    self.sort = Sort::new(self.entries.len());
                    self.sorting = true;
                    continue;
                };
                let remaining = self.entries.len() + self.list.len() + 1;
                let passes = u64::from(remaining.max(1).ilog2()) + 1;
                ctx.charge_work((1 + name.len() as u64) * passes)?;
                let owned = bytes_in(name.as_slice(), ctx.live_budget())?;
                self.entries.try_push((owned, kind))?;
                continue;
            }
            ctx.charge_work(1)?;
            let owned = &mut self.owned;
            if sort_step(owned.entries.as_mut_slice(), &mut self.sort) {
                self.sorting = false;
                self.phase = PH_NODE;
                return Ok(None);
            }
        }
    }
}

/// Appends the implicit AND of adjacency, reducing the tighter pending operators first.
fn push_and(
    ops: &mut KVec<u32>,
    parts: &mut KVec<u32>,
    prog: &mut KVec<u32>,
) -> Result<(), Fail> {
    reduce_down(ops, parts, prog, OPS_AND)?;
    Ok(ops.try_push(OPS_AND_IMPLICIT)?)
}

/// The anchored regex source the oracle builds for one glob pattern (§5.2 case 34): `*` and
/// `?` become `.*` and `.`, a character class is copied verbatim, the metacharacters
/// `\.+()|^${}` are escaped and a backslash stays a literal backslash.
fn glob_regex(pattern: &[u8], b: &Budget) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(b);
    out.try_push(b'^')?;
    let mut i = 0usize;
    while i < pattern.len() {
        match pattern[i] {
            b'*' => {
                out.try_extend_from_slice(b".*")?;
                i += 1;
            }
            b'?' => {
                out.try_push(b'.')?;
                i += 1;
            }
            b'[' => {
                out.try_push(b'[')?;
                i += 1;
                let mut fresh = true;
                while i < pattern.len() {
                    let c = pattern[i];
                    out.try_push(c)?;
                    i += 1;
                    if c == b'\\' && i < pattern.len() {
                        out.try_push(pattern[i])?;
                        i += 1;
                        fresh = false;
                    } else if c == b']' && !fresh {
                        break;
                    } else if c != b'^' {
                        fresh = false;
                    }
                }
            }
            b'.' | b'+' | b'(' | b')' | b'|' | b'^' | b'$' | b'{' | b'}' => {
                out.try_push(b'\\')?;
                out.try_push(pattern[i])?;
                i += 1;
            }
            b'\\' => {
                out.try_extend_from_slice(b"\\\\")?;
                i += 1;
            }
            c => {
                out.try_push(c)?;
                i += 1;
            }
        }
    }
    out.try_push(b'$')?;
    Ok(out)
}

/// One character of a converted character class at `at`: its byte value and raw length.
fn class_char(conv: &[u8], at: usize) -> (u8, usize) {
    match (conv.get(at), conv.get(at + 1)) {
        (Some(b'\\'), Some(&escaped)) => (escaped, 2),
        (Some(&c), _) => (c, 1),
        _ => (0, 1),
    }
}

/// The first character-class defect of a converted regex, in Go syntax terms: the message and
/// the fragment span (the trailing `$` anchor belongs to the text, so `[a-` reads range `a-$`).
fn glob_class_error(conv: &[u8]) -> Option<(&'static [u8], usize, usize)> {
    const MISSING: &[u8] = b"missing closing ]";
    const RANGE: &[u8] = b"invalid character class range";
    let mut i = 1usize;
    while i < conv.len() {
        if conv[i] == b'\\' {
            i += 2;
            continue;
        }
        if conv[i] != b'[' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        if conv.get(i) == Some(&b'^') {
            i += 1;
        }
        let mut first = true;
        loop {
            if i >= conv.len() {
                return Some((MISSING, start, conv.len()));
            }
            let (lo, raw) = class_char(conv, i);
            if !first && lo == b']' && raw == 1 {
                i += raw;
                break;
            }
            let first_close = first && lo == b']' && raw == 1;
            first = false;
            let after = i + raw;
            if conv.get(after) == Some(&b'-') {
                let hi_at = after + 1;
                if hi_at < conv.len() && conv[hi_at] != b']' {
                    let (hi, hraw) = class_char(conv, hi_at);
                    if lo > hi {
                        return Some((RANGE, i, hi_at + hraw));
                    }
                    i = hi_at + hraw;
                    if conv.get(i) == Some(&b']') {
                        i += 1;
                        break;
                    }
                    continue;
                }
            }
            i = after;
            if !first_close && conv.get(i) == Some(&b']') {
                i += 1;
                break;
            }
            if i >= conv.len() {
                return Some((MISSING, start, conv.len()));
            }
        }
    }
    None
}

/// Writes the oracle's invalid-glob diagnostic for `pattern` when its converted regex has a
/// class defect (§5.2 case 34); `Ok(true)` when a diagnostic was written.
fn glob_diag(ctx: &mut CmdCtx<'_>, pattern: &[u8]) -> Result<bool, Fail> {
    let b = ctx.live_budget().clone();
    let conv = glob_regex(pattern, &b)?;
    let Some((msg, lo, hi)) = glob_class_error(conv.as_slice()) else {
        return Ok(false);
    };
    let parts = [
        b"find: Invalid regular expression: /".as_slice(),
        conv.as_slice(),
        b"/: error parsing regexp: ".as_slice(),
        msg,
        b": `".as_slice(),
        conv.get(lo..hi).unwrap_or(b""),
        b"`\n".as_slice(),
    ];
    support::write_stderr_parts(ctx, &parts)?;
    Ok(true)
}

/// One `-name`/`-iname`/`-path`/`-ipath` match against the budgeted glob engine, charging its
/// work units.
fn glob_hit(ctx: &mut CmdCtx<'_>, glob: &CompiledGlob, subject: &[u8]) -> Result<bool, Fail> {
    let b = ctx.live_budget().clone();
    let mut charge = |units| ctx.charge_work(units).map_err(|_| ());
    match glob.is_match(subject, &b, &mut charge) {
        Ok(hit) => Ok(hit),
        Err(GlobError::Mem(err)) => Err(err.into()),
        Err(GlobError::FuelExhausted) => Err(Fail::Work),
        Err(_) => Ok(false),
    }
}

/// One `-regex`/`-iregex` match against the shared extended engine, searching anywhere in
/// the display path and charging its work units; engine limits fail loudly (§5.2).
fn regex_hit(ctx: &mut CmdCtx<'_>, re: &mut crate::regex::CompiledRegex, subject: &[u8]) -> Result<bool, Fail> {
    let b = ctx.live_budget().clone();
    let mut charge = |units| ctx.charge_work(units).map_err(|_| ());
    match re.is_match(subject, &b, &mut charge) {
        Ok(hit) => Ok(hit),
        Err(crate::regex::MatchError::Mem(e)) => Err(e.into()),
        Err(_) => Err(Fail::Work),
    }
}

/// One `-size` comparison (§5.2 case 36): less/greater compare the raw byte count against
/// `n * unit`; exact is byte equality for `c`/`k`/`M`/`G` and a 512-byte ceiling for `b`/bare.
fn size_hit(spec: &SizeSpec, bytes: u64) -> bool {
    let b = u128::from(bytes);
    let t = u128::from(spec.n) * u128::from(spec.unit);
    match spec.rel {
        -1 => b < t,
        1 => b > t,
        _ => {
            if spec.cls == 1 && bytes > 0 {
                (bytes - 1) / u64::from(spec.unit) + 1 == spec.n
            } else if spec.cls == 1 {
                spec.n == 0
            } else {
                b == t
            }
        }
    }
}

/// One `-mtime` comparison (§5.2 case 37): the floored day age against the bound, where
/// `+n` admits age `n` itself and `-n` is a strict bound.
fn mtime_hit(spec: &MtimeSpec, now_ms: u64, mtime_ms: i64) -> bool {
    let age = (i128::from(now_ms) - i128::from(mtime_ms)).div_euclid(86_400_000);
    let n = i128::from(spec.n);
    match spec.rel {
        -1 => age < n,
        1 => age >= n,
        _ => age == n,
    }
}

/// The bare-root literal-prefix quirk of `-path`/`-ipath` (case 34): under a root that does not
/// start with `.` or `/`, a pattern beginning with the display root itself never matches.
fn path_anomaly(root_disp: &[u8], pattern: &[u8], nocase: bool) -> bool {
    if root_disp.is_empty() || matches!(root_disp.first(), Some(b'.') | Some(b'/')) {
        return false;
    }
    let Some(head) = pattern.get(..root_disp.len()) else {
        return false;
    };
    let same = if nocase {
        head.eq_ignore_ascii_case(root_disp)
    } else {
        head == root_disp
    };
    same && (root_disp.ends_with(b"/") || pattern.get(root_disp.len()) == Some(&b'/'))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, HELP);
    }
    let mut frame = Find::new(ctx)?;
    frame.args = args;
    frame.phase = PH_SCAN;
    finish_frame(ctx, frame)
}

impl Find {
    // Validate globals before compiling the expression. Child words belong
    // to the child, even when they look like depth options. Remember the end
    // of each command in the otherwise idle evaluation work stack.
    #[inline(never)]
    fn index_args(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        while let Some(arg) = self.owned.args.get(self.scan_at) {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            ctx.charge_work(1)?;
            let w = arg.as_slice();
            let i = self.scan_at;
            if self.cmd_from != 0 {
                if matches!(w, b";" | b"+") {
                    if i == self.cmd_from {
                        break;
                    }
                    if w == b"+" && (self.holes != 1 || self.args.get(i - 1).map(KBytes::as_slice) != Some(b"{}")) {
                        invalid_arg(ctx, w, b"-exec")?;
                        return Ok(Some(CmdPoll::Done(1)));
                    }
                    self.eval_work.try_push(i as u32)?;
                    self.cmd_from = 0;
                } else if w == b"{}" {
                    self.holes += 1;
                }
            } else {
                if matches!(w, b"-maxdepth" | b"-mindepth") {
                    let Some(val) = self.args.get(i + 1) else {
                        diag1(ctx, b"missing argument to `", w, b"'")?;
                        return Ok(Some(CmdPoll::Done(1)));
                    };
                    if depth_value(val.as_slice()).is_none() {
                        invalid_arg(ctx, val.as_slice(), w)?;
                        return Ok(Some(CmdPoll::Done(1)));
                    }
                }
                if w == b"-depth" {
                    self.post = true;
                }
                if !self.operand && w == b"-exec" {
                    self.cmd_from = i + 1;
                    self.holes = 0;
                } else {
                    self.operand = !self.operand && word_of(w).is_some_and(|(_, n)| n == 1);
                }
            }
            self.scan_at += 1;
        }
        if self.cmd_from != 0 {
            diag1(ctx, b"missing argument to `", b"-exec", b"'")?;
            return Ok(Some(CmdPoll::Done(1)));
        }
        let args = core::mem::replace(&mut self.args, KVec::new_in(ctx.live_budget()));
        if self.prepare(ctx, args.as_slice())? {
            return Ok(Some(CmdPoll::Done(1)));
        }
        if self.defer {
            self.args = args;
        }
        self.eval_work.clear();
        self.phase = PH_ROOT;
        Ok(None)
    }

    /// Collects the root operands and scans the expression; `Ok(true)` is a written diagnostic.
    fn prepare(&mut self, ctx: &mut CmdCtx<'_>, args: &[KBytes]) -> Result<bool, Fail> {
        let mut i = 0usize;
        while let Some(word) = args.get(i) {
            let word = word.as_slice();
            if starts_expression(word) {
                break;
            }
            let root = bytes_in(word, ctx.live_budget())?;
            self.roots.try_push(root)?;
            i += 1;
        }
        if self.roots.is_empty() {
            let root = bytes_in(b".", ctx.live_budget())?;
            self.roots.try_push(root)?;
        }
        self.roots.as_mut_slice().reverse();
        self.scan(ctx, args, i)
    }
}

impl CmdFrame for Find {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if let Some(Outcome::CommandExit(code)) = &outcome {
            if *code != 0 {
                self.status = *code;
            }
        }
        let poll = self.drive(ctx, outcome);
        if let Ok(CmdPoll::Request { argv, .. }) = &poll {
            // Use command lookup for an explicit script path (case 44).
            ctx.fiber.nested_cmd_hit = argv.first().is_some_and(|w| w.contains(&b'/'));
        }
        poll
    }
}

impl Find {
    /// The phase machine of one find run.
    #[inline(never)]
    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(mut access) = self.probe.take() {
                let tag = self.probe_tag;
                let reply = match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => {
                        self.probe = Some(access);
                        return Ok(poll);
                    }
                    VfsPoll::Ready(reply) => reply,
                };
                match tag {
                    PT_ROOT => self.root_reply(ctx, reply)?,
                    PT_STAT => self.stat_reply(ctx, reply)?,
                    PT_REF => self.ref_reply(reply)?,
                    PT_FOLLOW => self.follow_reply(ctx, reply)?,
                    PT_DEL => self.del_reply(ctx, reply)?,
                    _ => self.read_reply(ctx, reply)?,
                }
                continue;
            }
            match self.phase {
                PH_SCAN => {
                    if let Some(poll) = self.index_args(ctx)? {
                        return Ok(poll);
                    }
                }
                PH_ROOT => {
                    if !self.refs_done && !self.newers.is_empty() {
                        self.phase = PH_REF;
                        continue;
                    }
                    let Some(raw) = self.roots.pop() else {
                        if self.defer {
                            self.act_at = 0;
                            self.phase = PH_ACTION;
                            // Park the find frame before the first explicit-path
                            // request, which uses the VM's command lookup mode.
                            return Ok(CmdPoll::Yield);
                        }
                        return Ok(CmdPoll::Done(self.status));
                    };
                    self.begin_root(raw.as_slice())?;
                }
                PH_REF => {
                    if (self.ref_idx as usize) >= self.newers.len() {
                        self.refs_done = true;
                        self.phase = PH_ROOT;
                    } else if let Some(raw) = self.newers.as_slice().get(self.ref_idx as usize) {
                        match ctx.vfs().resolve(ctx.cwd(), raw.as_slice()) {
                            Ok(path) => {
                                let access = VfsAccess::stat(ctx, path.as_slice(), true)?;
                                self.probe = Some(access);
                                self.probe_tag = PT_REF;
                            }
                            Err(_) => {
                                self.newer_times.try_push((false, 0))?;
                                self.ref_idx = self.ref_idx.saturating_add(1);
                            }
                        }
                    }
                }
                PH_STAT => {
                    let key = if self.root_disp.is_empty() { b".".as_slice() } else { self.root_disp.as_slice() };
                    match ctx.vfs().resolve(ctx.cwd(), key) {
                        Ok(path) => {
                            self.root_res.clear();
                            self.root_res.try_extend_from_slice(path.as_slice())?;
                            let access = VfsAccess::stat(ctx, path.as_slice(), false)?;
                            self.probe = Some(access);
                            self.probe_tag = PT_ROOT;
                        }
                        Err(code) => {
                            self.root_diag(ctx, code)?;
                            self.phase = PH_ROOT;
                        }
                    }
                }
                PH_CLOCK | PH_END => match ctx.trace_clock_req() {
                    Some(req) => {
                        if self.phase == PH_END {
                            self.final_stats = FindTraceStats { batch_count: self.batch_count(), ..self.stats };
                            self.phase = PH_END_WAIT;
                        } else {
                            self.phase = PH_CLOCK_WAIT;
                        }
                        return Ok(CmdPoll::Host(req));
                    }
                    None => self.phase = if self.phase == PH_END { PH_ROOT } else { PH_STAT },
                },
                PH_CLOCK_WAIT => {
                    if let Some(Outcome::Clock { monotonic_ns, .. }) = outcome.take() {
                        self.start_ns = monotonic_ns;
                    }
                    self.phase = PH_STAT;
                }
                PH_COPY | PH_PUSH | PH_EVAL | PH_ACTION => {
                    let poll = match self.phase {
                        PH_COPY => self.step_list(ctx),
                        PH_PUSH => self.step_push(ctx),
                        PH_ACTION => self.step_action(ctx),
                        _ => self.step_eval(ctx),
                    };
                    if let Some(poll) = poll? {
                        return Ok(poll);
                    }
                }
                PH_NODE => {
                    // An empty expression prints here, including for consecutive file roots.
                    if ctx.should_yield() {
                        return Ok(CmdPoll::Yield);
                    }
                    self.step_node(ctx)?;
                }
                PH_WALK => {
                    if self.stack.is_empty() {
                        self.phase = PH_END;
                        continue;
                    }
                    if ctx.should_yield() {
                        return Ok(CmdPoll::Yield);
                    }
                    if let Some(display) = self.stack.pop() {
                        let tag = self.stack_tags.pop().unwrap_or(0);
                        let meta = self.stack_meta.pop().unwrap_or(Meta { size: 0, mode: 0, mtime: 0 });
                        self.pop_node(ctx, display, tag, meta)?;
                    }
                }
                _ => self.end_root(ctx, outcome.take())?,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        aux_of, basename, child_display, name_cmp, depth_value, display_of, glob_class_error, mtime_hit, mtime_spec,
        node_tag, op_of, perm_spec, size_hit, size_spec, sort_step, tag_depth, tag_empty, tag_kind, tag_post, word,
        word_of, MtimeSpec, SizeSpec, OP_NAME, Sort, T_OR,
    };
    use core::cmp::Ordering;
    use crate::util::bytes_in;
    use crate::fiber::{Fiber, Opts, Step};
    use crate::fs::{Kind, Op, Vfs};
    use crate::mem::{Budget, KRc, LimitId};
    use crate::shell::{Config, Shell};
    use std::{format, string::String, vec::Vec};

    const CEIL: u64 = 1 << 30;
    type Res = Result<(), String>;

    fn eq<T: PartialEq + core::fmt::Debug>(got: T, want: T, tag: &str) -> Res {
        if got == want { Ok(()) } else { Err(format!("{tag}: got {got:?}, want {want:?}")) }
    }

    fn msg(tag: &str, e: impl core::fmt::Debug) -> String {
        format!("{tag}: {e:?}")
    }

    /// Runs `script` in a fresh shell over a fixture tree: `/w/a`, `/w/dir/c.txt`, `/w/dir/sub/z`.
    fn run(script: &str) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
        run_sliced(script, 200_000, &mut 0)
    }

    fn run_sliced(script: &str, fuel: u64, yields: &mut u32) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| msg("meta", e))?;
        let vfs = Vfs::create(1 << 20, LimitId(30)).map_err(|e| msg("vfs", e))?;
        let dir = Op::Mkdir { path: b"/w/dir/sub", recursive: true, mode: None };
        vfs.op(dir).map_err(|e| msg("mkdir", e))?;
        for (path, data) in [
            (b"/w/a".as_slice(), b"a".as_slice()),
            (b"/w/dir/c.txt".as_slice(), b"abc".as_slice()),
            (b"/w/dir/sub/z".as_slice(), b"".as_slice()),
        ] {
            let op = Op::WriteFile { path, data, offset: None, truncate: true, mode: None, mtime_ms: None };
            vfs.op(op).map_err(|e| msg("write", e))?;
        }
        let vfs = KRc::try_new_in(vfs, &meta).map_err(|_| String::from("vfs rc"))?;
        let cfg = Config { profile: 1, env: &[(b"PATH", b"/usr/bin:/bin", true)], cwd: Some(b"/w"), ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| msg("shell", e))?, &meta)
            .map_err(|_| String::from("shell rc"))?;
        let opts = Opts { script: script.as_bytes(), ..Opts::default() };
        let mut fiber = Fiber::spawn(sh, None, &opts).map_err(|e| msg("spawn", e))?;
        let result = loop {
            match fiber.run(fuel) {
                Step::Done(r) => break r,
                Step::OutOfFuel if *yields < 100_000 => *yields += 1,
                Step::OutOfFuel => return Err(String::from("find did not finish")),
                Step::Host { .. } => return Err(String::from("unexpected host call")),
            }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        fiber.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
        fiber.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
        Ok((result.exit, out, err))
    }

    #[test]
    fn find_exec_fuel_one() -> Res {
        let script = r#"find dir -name sub -prune -o \( -name c.txt \
            -exec sh -c 'printf z > "$1"; echo sync >> log; echo sync' _ '{}' \; \
            -size 3c -exec sh -c 'echo queued >> log; echo queued; find "$1" -maxdepth 0' _ '{}' + \
            -printf '%s\n' \); cat log dir/c.txt"#;
        let (code, out, err) = run_sliced(script, 1, &mut 0)?;
        eq(code, 0, "exit")?;
        eq(err.as_slice(), b"".as_slice(), "stderr")?;
        eq(out.as_slice(), b"sync\n3\nqueued\ndir/c.txt\nsync\nqueued\nz".as_slice(), "actions")?;
        let (code, out, _) = run_sliced(
            r#"find a dir -exec echo -depth '{}' \; -exec sh -c 'exit 8' \; -exec true '{}' +"#, 1, &mut 0,
        )?;
        eq(code, 8, "status")?;
        eq(out.as_slice(), b"-depth a\n-depth dir\n-depth dir/c.txt\n-depth dir/sub\n-depth dir/sub/z\n".as_slice(), "roots")
    }

    #[test]
    fn find_display_paths_and_names() -> Res {
        eq(display_of(b"dir/"), &b"dir"[..], "one trailing slash")?;
        eq(display_of(b"dir//"), &b"dir/"[..], "exactly one slash")?;
        eq(display_of(b"/"), &b"/"[..], "root")?;
        eq(display_of(b""), &b""[..], "empty")?;
        eq(display_of(b"."), &b"."[..], "dot")?;
        eq(basename(b"dir//c.txt"), &b"c.txt"[..], "last component")?;
        eq(basename(b"dir/"), &b"dir/"[..], "trailing slash is the whole name")?;
        eq(basename(b""), &b""[..], "empty name")?;
        crate::mem::testing::reset(CEIL);
        let budget = Budget::root(LimitId::HEADROOM, 1 << 20).map_err(|e| msg("budget", e))?;
        eq(child_display(b"dir/", b"c.txt", &budget).map_err(|e| msg("child", e))?.as_slice(), &
            b"dir//c.txt"[..], "child of a slash display")?;
        eq(child_display(b"", b"x", &budget).map_err(|e| msg("child", e))?.as_slice(), &b"/x"[..],
            "child of the empty display")
    }

    #[test]
    fn find_tags_and_depth_values() -> Res {
        let tag = node_tag(3, Kind::Dir, true, true);
        eq((tag_depth(tag), tag_kind(tag), tag_empty(tag), tag_post(tag)), (3, Kind::Dir, true, true), "tag roundtrip")?;
        let file = node_tag(0, Kind::File, false, false);
        eq((tag_depth(file), tag_kind(file), tag_empty(file), tag_post(file)), (0, Kind::File, false, false), "file tag")?;
        eq(tag_kind(node_tag(0, Kind::Symlink, false, false)), Kind::Symlink, "symlink tag")?;
        eq(depth_value(b"0"), Some(0), "zero depth")?;
        eq(depth_value(b"12"), Some(12), "two digits")?;
        eq(depth_value(b""), None, "no digits")?;
        eq(depth_value(b"1x"), None, "trailing letter")?;
        eq(depth_value(b"-1"), None, "sign")?;
        eq(depth_value(b"99999999999"), Some(u32::MAX), "past u32 clamps")?;
        eq(depth_value(b"4294967296"), Some(u32::MAX), "2^32 clamps")?;
        eq(depth_value(b"9007199254740991"), Some(u32::MAX), "safe integer bound")?;
        eq(depth_value(b"9007199254740993"), None, "past the safe integer bound")?;
        eq(depth_value(b"99999999999999999999999999"), None, "overflow")?;
        eq((op_of(word(OP_NAME, 7)), aux_of(word(OP_NAME, 7))), (OP_NAME, 7), "instruction word")?;
        eq(word_of(b"-o").map(|(code, _)| code), Some(T_OR), "operator word")?;
        eq(word_of(b"-name").map(|(code, _)| code), Some(OP_NAME), "predicate word")
    }

    #[test]
    fn find_sort_entries_utf16_order() -> Res {
        crate::mem::testing::reset(CEIL);
        let budget = Budget::root(LimitId::HEADROOM, 1 << 20).map_err(|e| msg("budget", e))?;
        let mut entries = Vec::new();
        for name in [b"\xf0\x90\x80\x80".as_slice(), b"a", b"B", b"\xef\xbf\xbf", b"."] {
            entries.push((bytes_in(name, &budget).map_err(|e| msg("name", e))?, Kind::File));
        }
        let mut state = Sort::new(entries.len());
        while !sort_step(&mut entries, &mut state) {}
        let names: Vec<&[u8]> = entries.iter().map(|e| e.0.as_slice()).collect();
        let want: Vec<&[u8]> = std::vec![
            b".".as_slice(),
            b"B".as_slice(),
            b"a".as_slice(),
            b"\xf0\x90\x80\x80".as_slice(),
            b"\xef\xbf\xbf".as_slice(),
        ];
        eq(names, want, "utf-16 code units put U+FFFF after the non-BMP name")?;
        let mut reversed = Vec::new();
        for n in (0..2000u32).rev() {
            let name = format!("f{n:05}");
            reversed.push((bytes_in(name.as_bytes(), &budget).map_err(|e| msg("name", e))?, Kind::File));
        }
        let mut state = Sort::new(reversed.len());
        while !sort_step(&mut reversed, &mut state) {}
        for pair in reversed.windows(2) {
            let (Some(a), Some(b)) = (pair.first(), pair.get(1)) else { continue };
            if name_cmp(a.0.as_slice(), b.0.as_slice()) == Ordering::Greater {
                return Err(String::from("resumable heapsort left a descending pair"));
            }
        }
        eq(reversed.first().map(|e| e.0.as_slice()), Some(b"f00000".as_slice()), "smallest first")?;
        eq(reversed.last().map(|e| e.0.as_slice()), Some(b"f01999".as_slice()), "largest last")
    }

    #[test]
    fn find_walk_order_prints_and_limits() -> Res {
        let (code, out, err) = run("find")?;
        eq((code, err.as_slice()), (0, b"".as_slice()), "plain find")?;
        eq(out, Vec::from(&b".\n./a\n./dir\n./dir/c.txt\n./dir/sub\n./dir/sub/z\n"[..]), "plain order")?;
        let (_, depth, _) = run("find . -depth")?;
        eq(depth, Vec::from(&b"./a\n./dir/c.txt\n./dir/sub/z\n./dir/sub\n./dir\n.\n"[..]), "depth order")?;
        let (_, nul, _) = run("find . -maxdepth 1 -print0 -print")?;
        eq(nul, Vec::from(&b".\0.\n./a\0./a\n./dir\0./dir\n"[..]), "explicit print then print0")?;
        let (_, window, _) = run("find . -mindepth 2 -maxdepth 2")?;
        eq(window, Vec::from(&b"./dir/c.txt\n./dir/sub\n"[..]), "depth window")?;
        let (_, empty, _) = run("find . -empty")?;
        eq(empty, Vec::from(&b"./dir/sub/z\n"[..]), "empty predicate is stat-gated")?;
        let (_, shallow, _) = run("find . -maxdepth 1 -empty")?;
        eq(shallow, Vec::new(), "no empty entry at depth one")?;
        let (_, named, _) = run("find . -type f -name '*.txt'")?;
        eq(named, Vec::from(&b"./dir/c.txt\n"[..]), "type and glob")?;
        let (_, huge, _) = run("find a -maxdepth 4294967296")?;
        eq(huge, Vec::from(&b"a\n"[..]), "maxdepth past u32 is accepted")?;
        let (_, post, _) = run("find dir -name '-depth' -o -print")?;
        eq(post, Vec::from(&b"dir/c.txt\ndir/sub/z\ndir/sub\ndir\n"[..]), "depth word as pattern still applies")
    }

    #[test]
    fn find_release_returns_every_live_budget_handle() -> Res {
        use super::{Find, FindTraceStats, KBytes, KVec, Owned};
        crate::mem::testing::reset(CEIL);
        let live = Budget::root(LimitId(99), 1 << 30).map_err(|e| msg("live", e))?;
        let base = live.used();
        let bag = |b: &Budget| Owned {
            prog: KVec::new_in(b),
            globs: KVec::new_in(b),
            roots: KVec::new_in(b),
            stack: KVec::new_in(b),
            stack_tags: KVec::new_in(b),
            stack_meta: KVec::new_in(b),
            levels: KVec::new_in(b),
            entries: KVec::new_in(b),
            list: KVec::new_in(b),
            eval_work: KVec::new_in(b),
            eval_vals: KVec::new_in(b),
            eval_actions: KVec::new_in(b),
            drain: KVec::new_in(b),
            queues: KVec::new_in(b),
            argv: KVec::new_in(b),
            args: KVec::new_in(b),
            samples: KVec::new_in(b),
            paths: KVec::new_in(b),
            fmts: KVec::new_in(b),
            glob_pats: KVec::new_in(b),
            regexes: KVec::new_in(b),
            sizes: KVec::new_in(b),
            mtimes: KVec::new_in(b),
            newers: KVec::new_in(b),
            newer_times: KVec::new_in(b),
            spans: KVec::new_in(b),
            alts: KVec::new_in(b),
            probe: None,
            pending: None,
            root_raw: KBytes::new_in(b),
            root_disp: KBytes::new_in(b),
            root_res: KBytes::new_in(b),
        };
        let mut frame = Find {
            owned: bag(&live),
            probe_tag: 0,
            pending_tag: 0,
            maxdepth: 0,
            mindepth: 0,
            phase: 0,
            status: 0,
            start_ns: 0,
            sort: Sort::new(0),
            sorting: false,
            push_marked: false,
            stat_done: false,
            read_done: false,
            post: false,
            has_empty: false,
            needs_stat: false,
            has_prune: false,
            pre_done: false,
            cur_pre: 0,
            fallback_prune: false,
            refs_done: false,
            ref_idx: 0,
            eval_collect: true,
            eval_pruned: false,
            meta_size: 0,
            meta_mode: 0,
            meta_mtime: 0,
            has_action: false,
            act_at: 0,
            queue: 0,
            drain_at: 0,
            copy_at: 0,
            argv_bytes: 0,
            holes: 0,
            operand: false,
            cmd_from: 0,
            scan_at: 0,
            sample_at: 0,
            path_at: 0,
            defer: false,
            fmt_at: 0,
            fmt_pad: 0,
            stats: FindTraceStats::default(),
            final_stats: FindTraceStats::default(),
        };
        frame.prog.try_push(7).map_err(|e| msg("prog", e))?;
        frame.roots.try_push(bytes_in(b"./x", &live).map_err(|e| msg("root", e))?).map_err(|e| msg("roots", e))?;
        frame.entries.try_push((bytes_in(b"a", &live).map_err(|e| msg("name", e))?, Kind::File)).map_err(|e| msg("entries", e))?;
        frame.pending = Some(bytes_in(b"p", &live).map_err(|e| msg("pending", e))?);
        frame.root_raw.try_extend_from_slice(b"raw").map_err(|e| msg("raw", e))?;
        if live.used() <= base {
            return Err(format!("nothing held: {} base {base}", live.used()));
        }
        frame.paths.try_push(bytes_in(b"queued", &live).map_err(|e| msg("path", e))?).map_err(|e| msg("paths", e))?;
        drop(frame);
        eq(live.used(), base, "unwinding releases every live charge")
    }

    #[test]
    fn find_expression_diagnostics() -> Res {
        let (code, out, err) = run("find . -unknown; echo \"s=$?\"")?;
        eq((code, out), (0, Vec::from(&b"s=1\n"[..])), "unknown predicate status")?;
        eq(err, Vec::from(&b"find: unknown predicate '-unknown'\n"[..]), "unknown predicate words")?;
        let (_, _, stray) = run("find . -name b dir")?;
        eq(stray, Vec::from(&b"find: paths must precede expression: `dir'\n"[..]), "late path")?;
        let (_, _, trailing) = run("find . -name a -a")?;
        eq(trailing, Vec::from(&b"find: expected an expression after `-a'\n"[..]), "dangling operator")?;
        let (_, _, bad) = run("find . \\( -name a")?;
        eq(bad, Vec::from(&b"find: missing closing `)'\n"[..]), "unclosed group")?;
        let (_, _, second) = run("find . \\( -name a \\) \\( -name b")?;
        eq(second, Vec::from(&b"find: missing closing `)'\n"[..]), "second unclosed group")?;
        let (_, _, globals) = run("find . -maxdepth x -name")?;
        eq(globals, Vec::from(&b"find: invalid argument `x' to `-maxdepth'\n"[..]), "global pre-pass wins")?;
        let (code, out, file) = run("find nope dir; echo \"m=$?\"")?;
        eq((code, out), (0, Vec::from(&b"dir\ndir/c.txt\ndir/sub\ndir/sub/z\nm=1\n"[..])), "missing root keeps walking")?;
        eq(file, Vec::from(&b"find: nope: No such file or directory\n"[..]), "missing root diagnostic")?;
        let (code, out, dangling) = run("ln -s missing broken; find broken a; echo \"s=$?\"")?;
        eq((code, out), (0, Vec::from(&b"a\ns=1\n"[..])), "dangling symlink root keeps walking")?;
        eq(dangling, Vec::from(&b"find: broken: No such file or directory\n"[..]), "dangling root diagnostic")
    }

    #[test]
    fn find_size_perm_mtime_values() -> Res {
        eq(size_spec(b"0c").map(|s| (s.n, s.unit, s.rel, s.cls)), Some((0, 1, 0, 0)), "size 0c")?;
        eq(size_spec(b"-1k").map(|s| (s.n, s.unit, s.rel, s.cls)), Some((1, 1024, -1, 2)), "size -1k")?;
        eq(size_spec(b"+2").map(|s| (s.n, s.unit, s.rel, s.cls)), Some((2, 512, 1, 1)), "bare size is 512")?;
        eq(size_spec(b"1").map(|s| s.n), Some(1), "bare number without a suffix")?;
        eq(size_spec(b"1M").map(|s| s.unit), Some(1 << 20), "size M")?;
        eq(size_spec(b"1K").map(|s| s.n), None, "uppercase k invalid")?;
        eq(size_spec(b"1T").map(|s| s.n), None, "suffix T invalid")?;
        eq(size_spec(b"9007199254740991c").map(|s| s.n), Some(9007199254740991), "bound at 2^53-1")?;
        eq(size_spec(b"9007199254740992c").map(|s| s.n), None, "bound above 2^53-1")?;
        eq(size_hit(&SizeSpec { n: 1, unit: 512, rel: 0, cls: 1 }, 511), true, "1b accepts 511")?;
        eq(size_hit(&SizeSpec { n: 1, unit: 512, rel: 0, cls: 1 }, 512), true, "1b accepts 512")?;
        eq(size_hit(&SizeSpec { n: 1, unit: 512, rel: 0, cls: 1 }, 513), false, "1b rejects 513")?;
        eq(size_hit(&SizeSpec { n: 1, unit: 512, rel: 0, cls: 1 }, 0), false, "1b rejects empty")?;
        eq(size_hit(&SizeSpec { n: 0, unit: 512, rel: 0, cls: 1 }, 0), true, "0b accepts empty")?;
        eq(size_hit(&SizeSpec { n: 1, unit: 1024, rel: 0, cls: 2 }, 513), false, "1k is exact multiples")?;
        eq(size_hit(&SizeSpec { n: 1, unit: 1024, rel: 0, cls: 2 }, 1024), true, "1k accepts 1024")?;
        eq(size_hit(&SizeSpec { n: 1, unit: 512, rel: -1, cls: 1 }, 511), true, "-1b raw threshold")?;
        eq(size_hit(&SizeSpec { n: 1, unit: 512, rel: -1, cls: 1 }, 512), false, "-1b excludes 512")?;
        eq(size_hit(&SizeSpec { n: 0, unit: 1, rel: 1, cls: 0 }, 0), false, "+0c excludes empty")?;
        eq(perm_spec(b"640"), Some(0o640), "perm exact")?;
        eq(perm_spec(b"-0640"), Some((1 << 12) | 0o640), "perm all")?;
        eq(perm_spec(b"/777"), Some((2 << 12) | 0o777), "perm any")?;
        eq(perm_spec(b"07777"), None, "perm five digits invalid")?;
        eq(perm_spec(b"888"), None, "perm non-octal")?;
        eq(perm_spec(b"-0"), Some(1 << 12), "perm minus zero")?;
        eq(mtime_spec(b"+2").map(|s| (s.n, s.rel)), Some((2, 1)), "mtime plus")?;
        eq(mtime_spec(b"x").map(|s| s.n), None, "mtime invalid")?;
        eq(mtime_hit(&MtimeSpec { n: 1, rel: 0 }, 86_400_000, 0), true, "age one day exact")?;
        eq(mtime_hit(&MtimeSpec { n: 1, rel: 1 }, 86_400_000, 0), true, "plus one admits one day")?;
        eq(mtime_hit(&MtimeSpec { n: 0, rel: 1 }, 0, 1), false, "plus zero excludes the future")?;
        eq(mtime_hit(&MtimeSpec { n: 0, rel: -1 }, 0, 1), true, "minus zero admits the future")?;
        eq(glob_class_error(b"^[$"), Some((b"missing closing ]".as_slice(), 1, 3)), "unterminated class")?;
        eq(glob_class_error(b"^[z-a]x$"), Some((b"invalid character class range".as_slice(), 2, 5)), "bad range")?;
        eq(glob_class_error(b"^[]a]$"), None, "leading close is a member")?;
        eq(glob_class_error(b"^[]]$"), None, "sole close member closes")?;
        eq(glob_class_error(b"^[^]]$"), None, "negated sole close member")?;
        eq(glob_class_error(b"^[!]]$"), None, "bang sole close member")?;
        eq(glob_class_error(b"^[]]]$"), None, "sole close member plus literal")?;
        eq(glob_class_error(b"^[]$"), Some((b"missing closing ]".as_slice(), 1, 4)), "empty class still missing")?;
        eq(glob_class_error(b"^[a-]$"), None, "trailing dash is a member")
    }

    #[test]
    fn find_metadata_path_regex_prune_walk() -> Res {
        let (_, sized, _) = run("find . -size 0c")?;
        eq(sized, Vec::from(&b".\n./dir\n./dir/sub\n./dir/sub/z\n"[..]), "size zero includes dirs")?;
        let (_, blocks, _) = run("find . -size 1b")?;
        eq(blocks, Vec::from(&b"./a\n./dir/c.txt\n"[..]), "one block files")?;
        let (_, pathed, _) = run("find . -path './dir/*'")?;
        eq(pathed, Vec::from(&b"./dir/c.txt\n./dir/sub\n./dir/sub/z\n"[..]), "path glob crosses slashes")?;
        let (_, re, _) = run("find . -regex 'c\\.txt'")?;
        eq(re, Vec::from(&b"./dir/c.txt\n"[..]), "regex searches anywhere")?;
        let (_, fresh, _) = run("find . -mtime 0")?;
        eq(fresh, Vec::from(&b".\n./a\n./dir\n./dir/c.txt\n./dir/sub\n./dir/sub/z\n"[..]), "fixture files are fresh")?;
        let (_, perms, _) = run("find . -perm -600 -type f")?;
        eq(perms, Vec::from(&b"./a\n./dir/c.txt\n./dir/sub/z\n"[..]), "perm all bits")?;
        let (_, pruned, _) = run("find . -name dir -prune -o -print")?;
        eq(pruned, Vec::from(&b".\n./a\n"[..]), "prune skips the subtree and its print")?;
        let (code, _, err) = run("find . -name '['")?;
        eq((code, err), (1, Vec::from(&b"find: Invalid regular expression: /^[$/: error parsing regexp: missing closing ]: `[$`\n"[..])), "invalid glob diagnostic")?;
        let (code, closer, err) = run("printf x > ']'; find . -maxdepth 1 -name '[]]'; find . -maxdepth 1 -name '[^]]'")?;
        eq((code, closer, err), (0, Vec::from(&b"./]\n.\n./a\n"[..]), Vec::new()), "sole close member classes")
    }

    #[test]
    fn find_resumes_inside_padding_and_between_actions() -> Res {
        let mut short = 0;
        run_sliced("find a -printf '%00001p'", 1, &mut short)?;
        let mut wide = 0;
        let (code, out, err) = run_sliced("find a -printf '%65537p'", 1, &mut wide)?;
        eq(wide > short + 32, true, "padding itself spans many slices")?;
        eq((code, out, err), (0, format!("{}a", " ".repeat(65536)).into_bytes(), Vec::new()), "right pad")?;

        let literal = "é".repeat(4097);
        let fields = "%p%.0t".repeat(128);
        let script = format!("find a -print0 -printf '{literal}{fields}%-4097f' -delete -printf '%4099T😀|%-4099T😀' -print");
        let pad = " ".repeat(4096);
        let expected = format!("a\0{literal}{}a{pad}{pad}%T😀|%T\u{fffd}{pad}\u{fffd}a\n", "a".repeat(128));
        for fuel in [1, 7, 2048] {
            let (code, out, err) = run_sliced(&script, fuel, &mut 0)?;
            eq((code, out.as_slice(), err), (0, expected.as_bytes(), Vec::new()), "resume each action once")?;
        }
        Ok(())
    }

    /// One fixture file carries no mtime, so the date conversions of the test tree are the epoch
    /// itself: that pins the layout without depending on the machine clock.
    #[test]
    fn find_printf_tokens_and_padding() -> Res {
        let (_, tokens, _) = run("find dir/c.txt -printf '%p|%f|%h|%P|%s|%d|%m|%M\\n'")?;
        eq(
            tokens,
            Vec::from(&b"dir/c.txt|c.txt|dir||3|0|644|-rw-r--r--\n"[..]),
            "path, size, depth and mode tokens of one root",
        )?;
        let (_, pad, _) = run("find dir -maxdepth 0 -printf '[%12p][%-8f][%.2p][%05d]\\n'")?;
        eq(pad, Vec::from(&b"[         dir][dir     ][di][    0]\n"[..]), "width pads and precision truncates")?;
        let (_, dates, _) = run("find dir -maxdepth 0 -printf '%t|%TY|%Tm|%Td|%TH|%TM|%TS|%TF|%TT|%T@\\n'")?;
        eq(
            dates,
            Vec::from(&b"Thu Jan  1 00:00:00 1970|1970|01|01|00|00|00|1970-01-01|00:00:00|0\n"[..]),
            "textual mtime and the date suffixes",
        )?;
        let (_, literal, _) = run("find dir -maxdepth 0 -printf 'a\\tb\\x41%%\\n'")?;
        eq(literal, Vec::from(&b"a\tbA%\n"[..]), "decoded escapes and a doubled percent")
    }

    /// The reference rebuilds the directives it does not implement instead of dropping them, and a
    /// format cut inside one keeps only its marker (§5.2 case 40).
    #[test]
    fn find_printf_unknown_directives() -> Res {
        let (_, raw, _) = run("find dir -maxdepth 0 -printf '[%10q][%.3q][%5x][%-q][%10%%]'")?;
        eq(
            raw,
            Vec::from(&b"[%10.-1q][%0.3q][%5.-1x][%q][%10.-1%%]"[..]),
            "unknown directives keep their own spec",
        )?;
        let (_, cut, _) = run("find dir -maxdepth 0 -printf 'x%5'; find dir -maxdepth 0 -printf 'y%10T'")?;
        eq(cut, Vec::from(&b"x%y        %T"[..]), "a cut directive keeps the marker only")?;
        let (_, unknown_t, _) = run("find dir -maxdepth 0 -printf '[%10Tz][%.2Tz]'")?;
        eq(unknown_t, Vec::from(&b"[       %Tz][%T]"[..]), "an unknown %T letter is a padded field")
    }

    /// The field cap is one fixed number, and it only fires when an action actually renders.
    #[test]
    fn find_printf_cap_and_delete() -> Res {
        let (code, out, err) = run("find dir -maxdepth 0 -printf '%10485761p\\n'")?;
        eq(
            (code, out, err),
            (
                126,
                Vec::new(),
                Vec::from(&b"bash: format width limit exceeded (10485760 bytes)\n"[..]),
            ),
            "width past the cap fails the run",
        )?;
        let (code, out, _) = run("find dir -name absent -printf '%10485761p\\n'; echo rc=$?")?;
        eq((code, out), (0, Vec::from(&b"rc=0\n"[..])), "an unrendered format never checks the cap")?;
        let (code, out, err) = run("find dir/sub -delete; echo rc=$?; ls dir")?;
        eq(
            (code, out, err),
            (0, Vec::from(&b"rc=0\nc.txt\n"[..]), Vec::new()),
            "delete removes an empty directory after its children",
        )?;
        let (code, out, err) = run("find dir -maxdepth 0 -delete; echo rc=$?")?;
        eq(
            (code, out, err),
            (
                0,
                Vec::from(&b"rc=1\n"[..]),
                Vec::from(&b"find: cannot delete 'dir': ENOTEMPTY: directory not empty, rm '/w/dir'\n"[..]),
            ),
            "a nonempty removal reports the rm words and sets status 1",
        )
    }
}
