use super::cmd_ls::cmp_names;
use super::support;
use super::support::fs_err;
use super::{
    finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, FindTraceStats, KBytes, KVec, Outcome,
    VfsAccess, VfsPoll, VfsReply,
};
use crate::fs::{Code, Kind};
use crate::glob::{CompiledGlob, GlobError, GlobOptions};
use crate::limits::{self, I_CALL_DEPTH, I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::mem::{Budget, MemError};
use crate::util::bytes_in;
use core::cmp::Ordering;
use core::mem::ManuallyDrop;
use core::ops::{Deref, DerefMut};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "find",
    kind: CommandKind::Standard,
    flags: &["-name", "-iname", "-type", "-empty", "-maxdepth", "-mindepth", "-print", "-print0"],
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

/// Operator stack codes and their precedence (higher binds tighter); `OPS_OPEN` is a group barrier.
const OPS_OPEN: u32 = 3;
const OPS_NOT: u32 = 2;
const OPS_AND: u32 = 1;
const OPS_OR: u32 = 0;

/// Evaluation work items.
const W_EVAL: u32 = 0;
const W_NOT: u32 = 1;
const W_AND: u32 = 2;
const W_OR: u32 = 3;

const OP_BITS: u32 = 4;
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
const PH_SORT: u8 = 9;
const PH_PUSH: u8 = 10;

/// Tags of the one pending filesystem access.
const PT_ROOT: u8 = 0;
const PT_STAT: u8 = 1;
const PT_READ: u8 = 2;
const PT_ROOTCHK: u8 = 3;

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

/// The child display path of §5.1: the parent display, a slash and the entry name.
fn child_display(parent: &[u8], name: &[u8], b: &Budget) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(b);
    out.try_extend_from_slice(parent)?;
    out.try_push(b'/')?;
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
                if cmp_names(a.0.as_slice(), b.0.as_slice()) == Ordering::Greater {
                    child = left + 1;
                }
            }
        }
        let grow = match (entries.get(child), entries.get(p)) {
            (Some(a), Some(b)) => cmp_names(a.0.as_slice(), b.0.as_slice()) == Ordering::Greater,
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

/// Expression token codes of §5.1 beyond the predicate opcodes: groups, negation, the two binary
/// operators and the three depth globals.
const T_OPEN: u32 = 9;
const T_CLOSE: u32 = 10;
const T_NOT: u32 = 11;
const T_AND: u32 = 12;
const T_OR: u32 = 13;
const G_MAX: u32 = 14;
const G_MIN: u32 = 15;
const G_DEPTH: u32 = 16;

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
    (b"-print", OP_PRINT, 0),
    (b"-print0", OP_PRINT0, 0),
];

/// The token of one expression word and the number of words it consumes.
fn word_of(w: &[u8]) -> Option<(u32, u8)> {
    WORDS.iter().find(|(name, _, _)| *name == w).map(|&(_, code, step)| (code, step))
}

/// Validates every `-maxdepth`/`-mindepth` operand of the expression before the main scan, and
/// applies a `-depth` word wherever it stands — even as another predicate's operand (§5.1).
fn depth_globals(ctx: &mut CmdCtx<'_>, args: &[KBytes], from: usize, post: &mut bool) -> Result<bool, Fail> {
    let mut i = from;
    while let Some(w) = args.get(i).map(KBytes::as_slice) {
        if w == b"-depth" {
            *post = true;
        }
        if w == b"-maxdepth" || w == b"-mindepth" {
            match args.get(i + 1) {
                None => return diag1(ctx, b"missing argument to `", w, b"'"),
                Some(v) if depth_value(v.as_slice()).is_none() => {
                    let parts = [b"find: invalid argument `", v.as_slice(), b"' to `", w, b"'\n"];
                    support::write_stderr_parts(ctx, &parts)?;
                    return Ok(true);
                }
                Some(_) => {}
            }
        }
        i += 1;
    }
    Ok(false)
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
        OPS_AND => OP_AND,
        _ => OP_OR,
    };
    push_node(prog, code, child)?;
    Ok(parts.try_push(prog.len() as u32 - 1)?)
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

/// The buffers one `find` run owns. The frame keeps them in `ManuallyDrop` and gives them back in
/// `Find::release`: rule R10 counts one drop glue per owned type, so the boxed frame holds only
/// scalars of its own and releases these by hand.
struct Owned {
    prog: KVec<u32>,
    globs: KVec<CompiledGlob>,
    roots: KVec<KBytes>,
    stack: KVec<KBytes>,
    stack_tags: KVec<u32>,
    levels: KVec<u32>,
    entries: KVec<(KBytes, Kind)>,
    list: KVec<(KBytes, Kind)>,
    eval_work: KVec<u32>,
    eval_vals: KVec<u8>,
    eval_actions: KVec<u32>,
    probe: Option<VfsAccess>,
    pending: Option<KBytes>,
    root_raw: KBytes,
    root_disp: KBytes,
    root_res: KBytes,
}

/// The resumable `find` walk. Field access reaches `Owned` through `Deref`, so the frame owns no
/// buffer of its own and costs no drop glue (rule R10).
struct Find {
    owned: ManuallyDrop<Owned>,
    probe_tag: u8,
    pending_tag: u32,
    maxdepth: u32,
    mindepth: u32,
    phase: u8,
    status: i32,
    start_ns: u64,
    root_size: u64,
    list_i: usize,
    sort: Sort,
    stat_done: bool,
    read_done: bool,
    post: bool,
    has_empty: bool,
    has_action: bool,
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
            owned: ManuallyDrop::new(Owned {
                prog: KVec::new_in(b),
                globs: KVec::new_in(b),
                roots: KVec::new_in(b),
                stack: KVec::new_in(b),
                stack_tags: KVec::new_in(b),
                levels: KVec::new_in(b),
                entries: KVec::new_in(b),
                list: KVec::new_in(b),
                eval_work: KVec::new_in(b),
                eval_vals: KVec::new_in(b),
                eval_actions: KVec::new_in(b),
                probe: None,
                pending: None,
                root_raw: KBytes::new_in(b),
                root_disp: KBytes::new_in(b),
                root_res: KBytes::new_in(b),
            }),
            probe_tag: 0,
            pending_tag: 0,
            // The walk tag encodes depth in 16 bits, so the effective bound never exceeds it.
            maxdepth: TAG_DEPTH,
            mindepth: 0,
            phase: PH_ROOT,
            status: 0,
            start_ns: 0,
            root_size: 0,
            list_i: 0,
            sort: Sort::new(0),
            stat_done: false,
            read_done: false,
            post: false,
            has_empty: false,
            has_action: false,
            stats: FindTraceStats::default(),
            final_stats: FindTraceStats::default(),
        })
    }

    /// Hands every buffer back to its budget, handle included: `Done` ends the walk, and so does
    /// an error or a cancellation. The frame itself owns nothing that needs dropping (rule R10),
    /// so no destructor runs this; each container also drops its cloned live-budget handle, which
    /// `clear` alone would leave pinned on the fibre's budget tree.
    fn release(&mut self) {
        let owned = &mut *self.owned;
        owned.prog.release();
        owned.globs.release();
        owned.roots.release();
        owned.stack.release();
        owned.stack_tags.release();
        owned.levels.release();
        owned.entries.release();
        owned.list.release();
        owned.eval_work.release();
        owned.eval_vals.release();
        owned.eval_actions.release();
        owned.pending = None;
        owned.root_raw.release();
        owned.root_disp.release();
        owned.root_res.release();
        owned.probe = None;
    }

    /// Scans the expression of §5.1 into `prog` and `globs`; `Ok(true)` is a written diagnostic.
    #[inline(never)]
    fn scan(&mut self, ctx: &mut CmdCtx<'_>, args: &[KBytes], from: usize) -> Result<bool, Fail> {
        let b = ctx.live_budget().clone();
        // The depth globals are validated over the whole expression before the main scan (§5.1).
        if depth_globals(ctx, args, from, &mut self.post)? {
            return Ok(true);
        }
        let mut ops = KVec::<u32>::new_in(&b);
        let mut parts = KVec::<u32>::new_in(&b);
        let mut expect = true;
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
                    if !ops.as_slice().iter().any(|op| *op == OPS_OPEN) {
                        return match (expect, loosest(&ops)) {
                            (true, Some(op)) => diag1(ctx, b"expected an expression after `", op_word(op), b"'"),
                            _ => diag1(ctx, b"unexpected `)'", b"", b""),
                        };
                    }
                    if expect {
                        return diag1(ctx, b"missing closing `)'", b"", b"");
                    }
                    reduce_down(&mut ops, &mut parts, &mut self.prog, OPS_OR)?;
                    ops.pop();
                    expect = false;
                }
                T_AND | T_OR => {
                    if expect {
                        return match loosest(&ops) {
                            Some(op) => diag1(ctx, b"expected an expression after `", op_word(op), b"'"),
                            None if ops.as_slice().iter().any(|op| *op == OPS_OPEN) => {
                                diag1(ctx, b"missing closing `)'", b"", b"")
                            }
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
                    let Some((opcode, aux)) = self.leaf(ctx, args, i, code)? else { return Ok(true) };
                    push_node(&mut self.prog, opcode, aux)?;
                    parts.try_push(self.prog.len() as u32 - 1)?;
                    expect = false;
                    i += 1 + usize::from(step);
                    continue;
                }
            }
            i += 1;
        }
        if ops.as_slice().iter().any(|op| *op == OPS_OPEN) {
            return match loosest(&ops) {
                Some(op) => diag1(ctx, b"expected an expression after `", op_word(op), b"'"),
                None => diag1(ctx, b"missing closing `)'", b"", b""),
            };
        }
        if expect {
            if let Some(op) = loosest(&ops) {
                return diag1(ctx, b"expected an expression after `", op_word(op), b"'");
            }
        }
        reduce_down(&mut ops, &mut parts, &mut self.prog, OPS_OR)?;
        Ok(false)
    }

    /// Parses one predicate or action of `code` into `(opcode, argument)`; `None` is a written
    /// diagnostic. The caller has already flushed the implicit AND of adjacency.
    #[inline(never)]
    fn leaf(&mut self, ctx: &mut CmdCtx<'_>, args: &[KBytes], i: usize, code: u32) -> Result<Option<(u32, u32)>, Fail> {
        let w = args.get(i).map_or(b"".as_slice(), KBytes::as_slice);
        let leaf = match code {
            OP_NAME | OP_INAME | OP_TYPE => {
                let Some(v) = args.get(i + 1) else {
                    diag1(ctx, b"missing argument to `", w, b"'")?;
                    return Ok(None);
                };
                match code {
                    OP_TYPE => match v.as_slice() {
                        b"f" => (OP_TYPE, 0),
                        b"d" => (OP_TYPE, 1),
                        other => {
                            diag1(ctx, b"Unknown argument to -type: ", other, b"")?;
                            return Ok(None);
                        }
                    },
                    _ => (code, self.push_glob(ctx, v.as_slice(), code == OP_INAME)?),
                }
            }
            OP_EMPTY => {
                self.has_empty = true;
                (OP_EMPTY, NO_AUX)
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

    /// Compiles one `-name`/`-iname` pattern; an invalid pattern keeps `NO_GLOB` and never matches.
    fn push_glob(&mut self, ctx: &CmdCtx<'_>, pattern: &[u8], nocase: bool) -> Result<u32, Fail> {
        let b = ctx.live_budget().clone();
        let depth = ctx.limits().vals[I_CALL_DEPTH].min(u64::from(u32::MAX)) as u32;
        let opts = GlobOptions { extglob: false, nocase, pathname: false, dotglob: true, max_extglob_depth: depth };
        match CompiledGlob::compile(pattern, opts, &b) {
            Ok(glob) => {
                let index = self.globs.len() as u32;
                self.globs.try_push(glob)?;
                Ok(index)
            }
            Err(GlobError::Mem(err)) => Err(err.into()),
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
        self.entries.clear();
        self.list.clear();
        self.list_i = 0;
        self.levels.clear();
        self.pending = None;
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

    fn push_node(&mut self, ctx: &mut CmdCtx<'_>, display: &[u8], tag: u32) -> Result<(), Fail> {
        let mut slot = KBytes::new_in(ctx.live_budget());
        slot.try_extend_from_slice(display)?;
        self.stack.try_push(slot)?;
        self.stack_tags.try_push(tag)?;
        ctx.charge_work(1)
    }

    /// Handles one popped entry: counts it, then asks the VFS for what the expression needs.
    fn pop_node(&mut self, ctx: &mut CmdCtx<'_>, display: KBytes, tag: u32) -> Result<(), Fail> {
        if tag_post(tag) {
            self.pending = Some(display);
            self.pending_tag = tag;
            self.stat_done = true;
            self.read_done = true;
            self.phase = PH_NODE;
            return Ok(());
        }
        self.count_node(ctx, tag_depth(tag))?;
        self.pending = Some(display);
        self.pending_tag = tag;
        self.stat_done = false;
        self.read_done = false;
        self.phase = PH_NODE;
        Ok(())
    }

    /// Advances the pending entry through its metadata and listing phases, then evaluates it.
    #[inline(never)]
    fn step_node(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let Some(display) = self.pending.as_ref() else {
            self.phase = PH_WALK;
            return Ok(());
        };
        let tag = self.pending_tag;
        let (kind, depth) = (tag_kind(tag), tag_depth(tag));
        if self.has_empty && !self.stat_done {
            let path = self.vpath(display.as_slice(), ctx.live_budget())?;
            let access = VfsAccess::stat(ctx, path.as_slice(), false)?;
            self.probe = Some(access);
            self.probe_tag = PT_STAT;
            return Ok(());
        }
        let descend = kind == Kind::Dir && depth < self.maxdepth;
        if kind == Kind::Dir && (descend || self.has_empty) && !self.read_done {
            let path = self.vpath(display.as_slice(), ctx.live_budget())?;
            let access = VfsAccess::read_dir(ctx, path.as_slice(), false)?;
            self.probe = Some(access);
            self.probe_tag = PT_READ;
            return Ok(());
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
        let empty = tag_empty(tag);
        let post = tag_post(tag);
        let descend = kind == Kind::Dir && depth < self.maxdepth;
        // `-depth` evaluates a descended directory once, at its post marker (§5.1).
        let late = self.post && !post && descend;
        if !late {
            self.eval_node(ctx, display.as_slice(), kind, depth, empty)?;
        }
        if descend && !post {
            if self.post {
                let tag = node_tag(depth, kind, empty, true);
                self.push_node(ctx, display.as_slice(), tag)?;
            }
            // Children queue in PH_PUSH, one per yield check: the sorted entries still pop from
            // the end, so the last name is queued first and the stack pops the first name first.
            self.pending = Some(display);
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
            ctx.charge_work(1)?;
        }
    }

    /// Runs the result phase of one entry: the compiled expression, then the implicit or explicit print.
    #[inline(never)]
    fn eval_node(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        display: &[u8],
        kind: Kind,
        depth: u32,
        empty: bool,
    ) -> Result<(), Fail> {
        if depth < self.mindepth {
            return Ok(());
        }
        if self.prog.is_empty() {
            if !self.has_action {
                return self.print(ctx, display, false);
            }
            return Ok(());
        }
        self.stats.eval_calls = self.stats.eval_calls.saturating_add(1);
        self.eval_work.clear();
        self.eval_vals.clear();
        self.eval_actions.clear();
        let root = (self.prog.len() as u32).saturating_sub(1);
        self.eval_work.try_push(word(W_EVAL, root))?;
        loop {
            ctx.charge_work(1)?;
            let Some(matched) = self.eval_step(ctx, display, kind, empty)? else {
                continue;
            };
            if self.has_action {
                let mut at = 0;
                while at < self.eval_actions.len() {
                    let zero = self.eval_actions.get(at).map_or(false, |a| op_of(*a) == OP_PRINT0);
                    self.print(ctx, display, zero)?;
                    at += 1;
                }
                return Ok(());
            }
            if matched {
                self.print(ctx, display, false)?;
            }
            return Ok(());
        }
    }

    /// One work item of the pending expression evaluation (short-circuit, no recursion): the work
    /// stack, the value stack and the recorded actions live on the frame, so the state survives a
    /// yield between items. `Some(matched)` is the finished evaluation.
    #[inline(never)]
    fn eval_step(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        display: &[u8],
        kind: Kind,
        empty: bool,
    ) -> Result<Option<bool>, Fail> {
        let Some(item) = self.eval_work.pop() else {
            return Ok(Some(self.eval_vals.pop() == Some(1)));
        };
        let name = basename(display);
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
                                match self.globs.get(index as usize) {
                                    Some(glob) if index != NO_GLOB => glob_hit(ctx, glob, name)?,
                                    _ => false,
                                }
                            }
                            OP_TYPE => {
                                let want = aux_of(node);
                                u32::from(kind_code(kind)) == want && kind != Kind::Symlink
                            }
                            OP_EMPTY => empty,
                            _ => {
                                self.eval_actions.try_push(node)?;
                                true
                            }
                        };
                        self.eval_vals.try_push(u8::from(hit))?;
                    }
                }
            }
            W_NOT => {
                let value = self.eval_vals.pop().unwrap_or(0);
                self.eval_vals.try_push(u8::from(value == 0))?;
            }
            _ => {
                let value = self.eval_vals.pop().unwrap_or(0);
                let short = if op_of(item) == W_AND { value == 0 } else { value != 0 };
                if short {
                    self.eval_vals.try_push(u8::from(value != 0))?;
                } else {
                    self.eval_work.try_push(word(W_EVAL, aux_of(item).saturating_sub(1)))?;
                }
            }
        }
        Ok(None)
    }

    fn print(&mut self, ctx: &mut CmdCtx<'_>, display: &[u8], zero: bool) -> Result<(), Fail> {
        ctx.stdout(display)?;
        ctx.stdout(if zero { b"\0".as_slice() } else { b"\n".as_slice() })?;
        self.stats.results_found = self.stats.results_found.saturating_add(1);
        Ok(())
    }

    #[inline(never)]
    fn root_reply(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match reply {
            Ok(VfsReply::Info(stat)) => {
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
                self.root_size = stat.size;
                if stat.kind == Kind::Symlink {
                    // A dangling explicit symlink root is a missing operand, not a node: check
                    // followed existence here, keep the no-follow kind for the walk itself.
                    let access = VfsAccess::exists(ctx, self.root_res.as_slice())?;
                    self.probe = Some(access);
                    self.probe_tag = PT_ROOTCHK;
                    return Ok(());
                }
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
        if self.has_empty {
            self.stat_done = true;
            let kind = tag_kind(self.pending_tag);
            let empty = kind != Kind::Dir && self.root_size == 0;
            self.pending_tag = node_tag(0, kind, empty, false);
        }
        self.phase = PH_NODE;
        Ok(())
    }

    /// The followed-existence answer for a symlink root: a missing target ends this root (§5.1).
    fn root_check_reply(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match reply {
            Ok(VfsReply::Flag(true)) => self.root_ready(ctx),
            Ok(_) => self.root_missing(ctx, Code::NotFound),
            Err(code) => self.root_missing(ctx, code),
        }
    }

    fn root_missing(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        self.root_diag(ctx, code)?;
        self.pending = None;
        self.phase = PH_ROOT;
        Ok(())
    }

    fn stat_reply(&mut self, _ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        self.stats.stat_calls = self.stats.stat_calls.saturating_add(1);
        self.stat_done = true;
        if let (Ok(VfsReply::Info(stat)), true) = (reply, self.pending.is_some()) {
            let empty = stat.kind != Kind::Dir && stat.size == 0;
            let depth = tag_depth(self.pending_tag);
            self.pending_tag = node_tag(depth, stat.kind, empty, false);
        }
        self.phase = PH_NODE;
        Ok(())
    }

    #[inline(never)]
    fn read_reply(&mut self, _ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        self.read_done = true;
        self.entries.clear();
        if let Ok(VfsReply::Entries(entries)) = reply {
            self.stats.readdir_calls = self.stats.readdir_calls.saturating_add(1);
            self.list = entries;
            self.list_i = 0;
            self.phase = PH_COPY;
            return Ok(());
        }
        self.phase = PH_NODE;
        Ok(())
    }

    /// Copies the host listing into the frame's own budget, one entry per yield check, charging
    /// each name for its copy and its ordering pass (the `ls` host-listing meter).
    #[inline(never)]
    fn step_copy(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            let Some(entry) = self.list.get(self.list_i) else {
                self.list.clear();
                self.list_i = 0;
                let empty = self.entries.is_empty();
                if self.pending.is_some() {
                    let tag = self.pending_tag;
                    let (depth, kind) = (tag_depth(tag), tag_kind(tag));
                    self.pending_tag = node_tag(depth, kind, empty, tag_post(tag));
                }
                self.sort = Sort::new(self.entries.len());
                self.phase = PH_SORT;
                return Ok(None);
            };
            let (len, kind) = (entry.0.len(), entry.1);
            let passes = u64::from(self.list.len().max(1).ilog2()) + 1;
            ctx.charge_work((1 + len as u64) * passes)?;
            let owned = bytes_in(entry.0.as_slice(), ctx.live_budget())?;
            self.entries.try_push((owned, kind))?;
            self.list_i += 1;
        }
    }

    /// Orders the copied listing one heapsort step per yield check, charging each step.
    #[inline(never)]
    fn step_sort(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if ctx.should_yield() {
                return Ok(Some(CmdPoll::Yield));
            }
            ctx.charge_work(1)?;
            let owned = &mut *self.owned;
            if sort_step(owned.entries.as_mut_slice(), &mut self.sort) {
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
    Ok(ops.try_push(OPS_AND)?)
}

/// One `-name`/`-iname` match against the budgeted glob engine, charging its work units.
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

/// Evaluates the prefix program of one entry with an explicit work stack (short-circuit, no
/// recursion) and records the explicit actions it ran, in evaluation order.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn eval_prog(
    prog: &[u32],
    globs: &[CompiledGlob],
    ctx: &mut CmdCtx<'_>,
    display: &[u8],
    kind: Kind,
    empty: bool,
    actions: &mut KVec<u32>,
) -> Result<bool, Fail> {
    let b = ctx.live_budget().clone();
    let mut work = KVec::<u32>::new_in(&b);
    let mut vals = KVec::<u8>::new_in(&b);
    work.try_push(word(W_EVAL, (prog.len() as u32).saturating_sub(1)))?;
    let name = basename(display);
    while let Some(item) = work.pop() {
        match op_of(item) {
            W_EVAL => {
                let at = aux_of(item) as usize;
                let Some(&node) = prog.get(at) else {
                    return Ok(false);
                };
                match op_of(node) {
                    OP_NOT => {
                        work.try_push(word(W_NOT, 0))?;
                        work.try_push(word(W_EVAL, aux_of(node)))?;
                    }
                    OP_AND | OP_OR => {
                        let code = if op_of(node) == OP_AND { W_AND } else { W_OR };
                        work.try_push(word(code, at as u32))?;
                        work.try_push(word(W_EVAL, aux_of(node)))?;
                    }
                    op => {
                        let hit = match op {
                            OP_NAME | OP_INAME => {
                                let index = aux_of(node);
                                match globs.get(index as usize) {
                                    Some(glob) if index != NO_GLOB => glob_hit(ctx, glob, name)?,
                                    _ => false,
                                }
                            }
                            OP_TYPE => {
                                let want = aux_of(node);
                                u32::from(kind_code(kind)) == want && kind != Kind::Symlink
                            }
                            OP_EMPTY => empty,
                            _ => {
                                actions.try_push(node)?;
                                true
                            }
                        };
                        vals.try_push(u8::from(hit))?;
                    }
                }
            }
            W_NOT => {
                let value = vals.pop().unwrap_or(0);
                vals.try_push(u8::from(value == 0))?;
            }
            _ => {
                let value = vals.pop().unwrap_or(0);
                let short = if op_of(item) == W_AND { value == 0 } else { value != 0 };
                if short {
                    vals.try_push(u8::from(value != 0))?;
                } else {
                    work.try_push(word(W_EVAL, aux_of(item).saturating_sub(1)))?;
                }
            }
        }
    }
    Ok(vals.pop() == Some(1))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, HELP);
    }
    let mut frame = Find::new(ctx)?;
    // Every startup exit releases the frame by hand: it sits in `ManuallyDrop`, so dropping it
    // here would skip the buffers and their budget handles entirely.
    match frame.prepare(ctx, args.as_slice()) {
        Ok(true) => {
            frame.release();
            Ok(CmdPoll::Done(1))
        }
        Ok(false) => finish_frame(ctx, frame),
        Err(e) => {
            frame.release();
            Err(e)
        }
    }
}

impl Find {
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
        let poll = self.drive(ctx, outcome);
        match &poll {
            Ok(CmdPoll::Done(_)) => self.release(),
            Err(_) => self.release(),
            Ok(_) => {}
        }
        poll
    }

    /// A cancelled or dropped fibre never resumes this frame again, so the hook frees the owned
    /// bag, including the access in flight, before the fibre discards it.
    fn release(&mut self) {
        Find::release(self);
    }
}

impl Find {
    /// The phase machine of one `find` run; `resume` wraps it to release the buffers on every
    /// terminal path.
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
                    PT_ROOTCHK => self.root_check_reply(ctx, reply)?,
                    _ => self.read_reply(ctx, reply)?,
                }
                continue;
            }
            match self.phase {
                PH_ROOT => {
                    let Some(raw) = self.roots.pop() else {
                        return Ok(CmdPoll::Done(self.status));
                    };
                    self.begin_root(raw.as_slice())?;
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
                PH_COPY => {
                    if let Some(poll) = self.step_copy(ctx)? {
                        return Ok(poll);
                    }
                }
                PH_SORT => {
                    if let Some(poll) = self.step_sort(ctx)? {
                        return Ok(poll);
                    }
                }
                PH_PUSH => {
                    if let Some(poll) = self.step_push(ctx)? {
                        return Ok(poll);
                    }
                }
                PH_NODE => self.step_node(ctx)?,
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
                        self.pop_node(ctx, display, tag)?;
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
        aux_of, basename, child_display, cmp_names, depth_value, display_of, node_tag, op_of, sort_step, Sort, tag_depth,
        tag_empty, tag_kind, tag_post, word, word_of, OP_NAME, T_OR,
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
            match fiber.run(200_000) {
                Step::Done(r) => break r,
                Step::OutOfFuel => {}
                Step::Host { .. } => return Err(String::from("unexpected host call")),
            }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        fiber.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
        fiber.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
        Ok((result.exit, out, err))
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
            if cmp_names(a.0.as_slice(), b.0.as_slice()) == Ordering::Greater {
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
        use core::mem::ManuallyDrop;
        crate::mem::testing::reset(CEIL);
        let live = Budget::root(LimitId(99), 1 << 30).map_err(|e| msg("live", e))?;
        let base = live.used();
        let bag = |b: &Budget| Owned {
            prog: KVec::new_in(b),
            globs: KVec::new_in(b),
            roots: KVec::new_in(b),
            stack: KVec::new_in(b),
            stack_tags: KVec::new_in(b),
            levels: KVec::new_in(b),
            entries: KVec::new_in(b),
            list: KVec::new_in(b),
            eval_work: KVec::new_in(b),
            eval_vals: KVec::new_in(b),
            eval_actions: KVec::new_in(b),
            probe: None,
            pending: None,
            root_raw: KBytes::new_in(b),
            root_disp: KBytes::new_in(b),
            root_res: KBytes::new_in(b),
        };
        let mut frame = Find {
            owned: ManuallyDrop::new(bag(&live)),
            probe_tag: 0,
            pending_tag: 0,
            maxdepth: 0,
            mindepth: 0,
            phase: 0,
            status: 0,
            start_ns: 0,
            root_size: 0,
            list_i: 0,
            sort: Sort::new(0),
            stat_done: false,
            read_done: false,
            post: false,
            has_empty: false,
            has_action: false,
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
        frame.release();
        eq(live.used(), base, "release returns every live charge")?;
        for h in [frame.prog.budget(), frame.roots.budget(), frame.entries.budget(), frame.root_raw.budget()] {
            eq(h.limit(), LimitId::HEADROOM, "handle back on the transfer account")?;
        }
        Ok(())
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
        let (_, _, globals) = run("find . -maxdepth x -name")?;
        eq(globals, Vec::from(&b"find: invalid argument `x' to `-maxdepth'\n"[..]), "global pre-pass wins")?;
        let (code, out, file) = run("find nope dir; echo \"m=$?\"")?;
        eq((code, out), (0, Vec::from(&b"dir\ndir/c.txt\ndir/sub\ndir/sub/z\nm=1\n"[..])), "missing root keeps walking")?;
        eq(file, Vec::from(&b"find: nope: No such file or directory\n"[..]), "missing root diagnostic")?;
        let (code, out, dangling) = run("ln -s missing broken; find broken a; echo \"s=$?\"")?;
        eq((code, out), (0, Vec::from(&b"a\ns=1\n"[..])), "dangling symlink root keeps walking")?;
        eq(dangling, Vec::from(&b"find: broken: No such file or directory\n"[..]), "dangling root diagnostic")
    }
}
