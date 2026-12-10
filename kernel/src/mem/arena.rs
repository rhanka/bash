//! The family heap: the block source of `mem` when the kernel is compiled as a family (`feature =
//! "family"`, spec SZ section 9.2 spike B1).
//!
//! A family shares the core's linear memory and has no global allocator, so its blocks come from
//! `k.alloc`, which bumps inside the core arena and never hands a byte back. The heap built on it is
//! monotone for the same reason: a block starts out whole (its segment's free-list entry points past
//! it), so a large request is never cut, and only a block reported by `free_bytes` is reused.
//!
//! The three entry points ([`alloc_bytes`], [`free_bytes`], [`copy_block`]) are what `budget`, `vec`,
//! `chunks`, `map`, `boxed` and `rc` call; the core heap is never reached from a family.

use core::cell::Cell;

mod descriptor;

pub use descriptor::Arena;

/// The alignment every returned block satisfies.
pub const ALIGN: usize = descriptor::ALIGN;

// The `k.alloc` service of the core (`kernel/families/kshim/src/region.rs` binds the family side).
#[link(wasm_import_module = "k")]
extern "C" {
    #[link_name = "alloc"]
    fn k_alloc(len: u32, align: u32, budget: u32) -> u32;
}

/// The family's whole heap state: one descriptor, created on first use inside the family's own memory
/// (a wasm instance is single-threaded, so a `Cell` needs no atomic).
static HEAP: Heap = Heap(Cell::new(None));

struct Heap(Cell<Option<Arena>>);

// SAFETY: a family instance is single-threaded: wasm has no threads here, so the `static` is only ever
// reached from the one instruction stream the core calls into. `Heap` makes no other promise.
unsafe impl Sync for Heap {}

impl Heap {
    /// Runs `f` with the descriptor, creating it on first use.
    fn with<R>(&self, f: impl FnOnce(&mut Arena) -> R) -> Option<R> {
        let mut arena = match self.0.take() {
            Some(a) => a,
            None => Arena::new()?,
        };
        let out = f(&mut arena);
        self.0.set(Some(arena));
        Some(out)
    }
}

/// A block of `len` bytes covering the core arena, or 0 when it does not fit. The core checks its
/// arguments and returns an address inside the memory both sides share.
fn take(len: u32, align: u32) -> u32 {
    // SAFETY: plain integers; the core export checks them and returns an address of at least `len`
    // bytes in the shared memory, or 0.
    unsafe { k_alloc(len, align, 1) }
}

/// A block of `len` bytes whose address is aligned for at least `align`, or a null pointer when the
/// core arena is exhausted. `align` is at most `ALIGN` for every container, so the block is returned
/// as taken.
pub fn alloc_bytes(len: usize, align: usize) -> *mut u8 {
    if len == 0 || align > ALIGN {
        return core::ptr::null_mut();
    }
    HEAP.with(|a| a.alloc(len)).unwrap_or(core::ptr::null_mut())
}

/// Returns `[ptr, ptr + len)` to the heap. Best effort, never fails.
pub fn free_bytes(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let _ = HEAP.with(|a| a.free(ptr, len));
}

/// A block of `new` bytes holding the first `old` bytes of `src`, or a null pointer when it does not
/// fit. The source stays live: the core arena never hands a block back.
pub fn copy_block(src: *mut u8, old: usize, new: usize) -> *mut u8 {
    let dst = alloc_bytes(new, ALIGN);
    if dst.is_null() {
        return dst;
    }
    let n = if old < new { old } else { new };
    if n != 0 && !src.is_null() {
        // SAFETY: `dst` is a fresh block of at least `new` bytes and `src` a live block of at least `n`
        // bytes; they are distinct because `dst` was just taken from the heap.
        unsafe { core::ptr::copy_nonoverlapping(src, dst, n) }
    }
    dst
}
