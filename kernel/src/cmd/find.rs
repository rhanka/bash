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

/// Tags of the one pending filesystem access.
const PT_ROOT: u8 = 0;
const PT_STAT: u8 = 1;
const PT_READ: u8 = 2;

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
