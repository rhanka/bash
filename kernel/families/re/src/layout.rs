//! The run tuple: what the host hands the family, and the arena bytes it points into.
//!
//! The family parses nothing about a run: the host writes one tuple of `u32` words in the kernel's arena and
//! passes its address. Word 0 is the layout id ([`LAYOUT`], which `kernel/src/kdispatch.rs` writes too) and
//! the fields follow in the order of [`Run`]. A tuple whose id is unknown, or whose block leaves the arena,
//! is refused, so a family and a core of different builds never read each other's memory as each other's
//! fields.

use crate::mem::{Budget, KVec};

/// The layout id of the run tuple, written by both sides.
pub const LAYOUT: u32 = 0x0000_B1_01;

/// The number of `u32` words of a run tuple: the id, the family slot, the argument count, the argument words
/// address, the argument words length, the input address, the input length.
pub const WORDS: usize = 9;

/// The fields of a run, in the order the host writes them after [`LAYOUT`]. The last two words name
/// the one input this call scans when the caller runs a multi-file command once per file: the name
/// to print in front of its lines (0 length keeps the argv-derived behaviour).
#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub slot: u32,
    pub argc: u32,
    pub argv: u32,
    pub argv_len: u32,
    pub input: u32,
    pub input_len: u32,
    pub name: u32,
    pub name_len: u32,
}

/// Reads the tuple at `ptr`. `None` when the block leaves the arena, when its id is not [`LAYOUT`], or when
/// the address wraps.
pub fn read(ptr: u32) -> Option<Run> {
    let bytes = arena(ptr, (WORDS * 4) as u32)?;
    let mut words = [0u32; WORDS];
    for (i, word) in words.iter_mut().enumerate() {
        let at = i * 4;
        let w = bytes.get(at..at + 4)?;
        *word = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
    }
    if words[0] != LAYOUT {
        return None;
    }
    Some(Run {
        slot: words[1],
        argc: words[2],
        argv: words[3],
        argv_len: words[4],
        input: words[5],
        input_len: words[6],
        name: words[7],
        name_len: words[8],
    })
}

/// `len` bytes at `ptr`, inside the arena the family and the core share. The slice lives as long as the
/// family instance, which lets the scan borrow an input for the length of the call without a copy.
pub fn arena(ptr: u32, len: u32) -> Option<&'static [u8]> {
    let start = ptr as usize;
    let len = len as usize;
    if len == 0 {
        return Some(b"");
    }
    let end = start.checked_add(len)?;
    if end > u32::MAX as usize {
        return None;
    }
    // SAFETY: the address comes from `k.alloc`, which only returns blocks inside the arena this instance
    // shares; `[start, end)` was checked not to wrap, and the arena never hands a block back, so the bytes
    // stay initialised and no other holder writes them during the call.
    Some(unsafe { core::slice::from_raw_parts(start as *const u8, len) })
}

/// The argument views of a run: each argument is a `u32` address, a `u32` length, then its bytes in the
/// arena. The views borrow the arena bytes directly (no per-argument copy): the parser copies only the
/// patterns and operands it keeps. `None` when a word leaves the block, an argument leaves the arena, or
/// the count disagrees.
pub fn argument_views(run: &Run, b: &Budget) -> Option<KVec<&'static [u8]>> {
    let bytes = arena(run.argv, run.argv_len)?;
    let mut out = KVec::new_in(b);
    out.try_reserve(run.argc as usize).ok()?;
    let mut at = 0usize;
    while at + 8 <= bytes.len() {
        let head = bytes.get(at..at + 4)?;
        let body = bytes.get(at + 4..at + 8)?;
        let addr = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let size = u32::from_le_bytes([body[0], body[1], body[2], body[3]]);
        let text = arena(addr, size)?;
        out.try_push(text).ok()?;
        at += 8;
    }
    (out.len() as u32 == run.argc).then_some(out)
}
