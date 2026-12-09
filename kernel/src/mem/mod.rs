//! The memory module of the kernel: the one door to the heap (spec L1a-1).
//!
//! * Errors: [`MemError`], [`LimitId`], [`MemResult`].
//! * Instance ceiling: [`configure`], [`raise_ceiling`], [`usage`] on top of a global allocator wrapper.
//! * Budgets: [`Budget`], a nestable logical byte cap.
//! * Containers: [`KVec`], [`KBytes`], [`KString`], [`KBox`], [`KRc`], [`KMap`] (a B-tree), [`KInsertMap`]
//!   (insertion-ordered) and [`KChunks`] (chunked bytes), all fallible, with [`TryClone`]. Nothing here grows
//!   infallibly.
//! * Accounting: [`footprint`], [`headroom`], [`reserve_scope`].
//! * Transfer hook: [`cabi_realloc`], [`transfer_free`].
//!
//! The canonical-ABI heap types are internal to the Wasm bindings.
//!
//! ```compile_fail
//! use sentropic_bash_kernel::mem::abi::Vec;
//! ```
//!
//! The module is single-threaded by design: its types are neither `Send` nor `Sync`.
// The alloc crate is declared here, inside kernel/src/mem/, and reached by the submodules as `super::alloc`.
extern crate alloc;

/// The heap types the generated canonical-ABI traits are written in (`Vec`, `String`, the allocator
/// entry points). Only `kernel/src/glue/` reaches them, through this one door; everything else uses the
/// fallible containers of this module.
#[cfg(all(target_arch = "wasm32", not(feature = "mem-test-exports"), not(feature = "family")))]
pub(crate) mod abi {
    pub use super::alloc::alloc::{alloc, dealloc, Layout};
    pub use super::alloc::string::String;
    pub use super::alloc::vec;
    pub use super::alloc::vec::Vec;

    /// The binding export of `mem::cabi_realloc`. Keep its transfer charge attached to the block
    /// because generated bindings can adopt it into a `Vec` or free it directly after a lift.
    ///
    /// # Safety
    /// The arguments must satisfy `mem::cabi_realloc`'s contract.
    pub(crate) unsafe fn cabi_realloc(old: *mut u8, old_len: usize, align: usize, new_len: usize) -> *mut u8 {
        use super::heap::WasmHeap;
        if old_len != 0 {
            // SAFETY: `old` is a live transfer block. The transfer hook accounts for its resize or free.
            unsafe { WasmHeap::mark_transfer(old, false) };
        }
        // SAFETY: the arguments have the canonical ABI contract, forwarded unchanged.
        let ptr = unsafe { super::cabi_realloc(old, old_len, align, new_len) };
        if new_len != 0 {
            // SAFETY: the hook just allocated or resized this nonempty block and charged its size.
            unsafe { WasmHeap::mark_transfer(ptr, true) };
        }
        ptr
    }
}

// A family build compiles this same tree with the core heap replaced by the core arena
// (`arena`, spike B1): the ceiling, headroom, transfer hook and global allocator are core-only.
#[cfg(feature = "family")]
pub(crate) mod arena;
mod boxed;
pub(crate) mod karena;
mod budget;
#[cfg(not(feature = "family"))]
mod ceiling;
mod chunks;
mod clone;
mod error;
#[cfg(all(not(feature = "family"), any(target_arch = "wasm32", test)))]
mod heap;
#[cfg(not(feature = "family"))]
mod headroom;
mod insertmap;
mod map;
mod rc;
#[cfg(not(feature = "family"))]
mod reserve;
mod string;
#[cfg(all(feature = "mem-test-exports", target_arch = "wasm32", not(feature = "family")))]
mod testexports;
#[cfg(not(feature = "family"))]
mod transfer;
#[cfg(all(feature = "family", not(family_module)))]
mod family_heap;
mod vec;

pub use boxed::KBox;
pub use budget::Budget;
pub use chunks::KChunks;
#[cfg(not(feature = "family"))]
pub use ceiling::{configure, raise_ceiling, usage, ConfigError, Usage};
#[cfg(all(not(feature = "family"), target_arch = "wasm32"))]
pub(crate) use ceiling::is_pristine;
pub use clone::TryClone;
pub use error::{LimitId, MemError, MemResult};
#[cfg(not(feature = "family"))]
pub use headroom::{headroom, set_headroom};
#[cfg(feature = "family")]
/// A family opens no transfer window of its own (no canonical ABI): the headroom is never charged.
pub fn headroom() -> u64 {
    0
}
#[cfg(feature = "family")]
/// A family accepts any headroom request and sets none.
pub fn set_headroom(_largest: u64) -> MemResult<()> {
    Ok(())
}
pub use insertmap::KInsertMap;
pub use map::KMap;
pub use rc::KRc;
#[cfg(not(feature = "family"))]
pub use reserve::reserve_scope;
#[cfg(feature = "family")]
/// A family never restores a snapshot inside its own call, so no transfer reservation is open.
pub(crate) fn reserve_scope<R>(f: impl FnOnce() -> R) -> R {
    f()
}
#[cfg(all(not(feature = "family"), target_arch = "wasm32"))]
pub(crate) use reserve::is_open;
pub use string::KString;
#[cfg(not(feature = "family"))]
pub use transfer::{cabi_realloc, transfer_free};
pub use vec::{KBytes, KVec};

// The block entry points every container calls. On the core they are the `alloc` crate's own; in a
// family they are the arena's (`arena::alloc_bytes` / `copy_block`, freed blocks never handed back).
#[cfg(not(feature = "family"))]
pub(crate) use alloc::alloc::{alloc, dealloc, realloc, Layout};
#[cfg(feature = "family")]
pub(crate) use core::alloc::Layout;
#[cfg(feature = "family")]
pub(crate) fn alloc(layout: Layout) -> *mut u8 {
    arena::alloc_bytes(layout.size(), layout.align())
}
#[cfg(feature = "family")]
pub(crate) fn dealloc(ptr: *mut u8, layout: Layout) {
    // Return the block to the family heap's free list: without this every container block leaks
    // from the core arena's bump for the life of the family instance (the bench's warm loop runs
    // the family dozens of times on one instance).
    if !ptr.is_null() && layout.size() > 0 {
        arena::free_bytes(ptr, layout.size());
    }
}
#[cfg(feature = "family")]
pub(crate) fn realloc(ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
    if new == 0 {
        return core::ptr::null_mut();
    }
    let dst = arena::copy_block(ptr, layout.size(), new);
    if !dst.is_null() && !ptr.is_null() {
        // `realloc` frees the old block on the core heap; the copy above made the same promise
        // here, so the old block goes back to the free list with the rest.
        arena::free_bytes(ptr, layout.size());
    }
    dst
}

#[cfg(all(not(feature = "family"), target_arch = "wasm32"))]
type Inner = heap::WasmHeap;
#[cfg(all(not(feature = "family"), not(target_arch = "wasm32")))]
type Inner = std::alloc::System;

#[cfg(all(not(feature = "family"), target_arch = "wasm32"))]
const fn inner() -> Inner {
    heap::WasmHeap::new()
}
#[cfg(all(not(feature = "family"), not(target_arch = "wasm32")))]
const fn inner() -> Inner {
    std::alloc::System
}

#[cfg(not(feature = "family"))]
#[global_allocator]
static ALLOCATOR: ceiling::Ceiling<Inner> = ceiling::Ceiling(inner());

/// Test support, native target only: process-wide state cannot be reset by the public interface.
#[cfg(all(not(feature = "family"), not(target_arch = "wasm32")))]
#[doc(hidden)]
pub mod testing {
    /// Forgets the configuration (so `configure` is valid again) and sets the ceiling to `ceiling_bytes`.
    /// Does not touch the bytes in use; `high_water` restarts from the current `used`.
    pub fn reset(ceiling_bytes: u64) {
        super::ceiling::reset(ceiling_bytes);
    }
}

/// Grows linear memory by exactly `pages` for a snapshot restore, through the allocator that
/// owns growth. The restored image carries the heap metadata itself, so no free block is
/// inserted. Fails (growing nothing) when the final size would exceed the explicit 268,435,456 B
/// default cap or the engine refuses the growth. Restore-only: ordinary allocations never call it.
#[cfg(all(not(feature = "family"), target_arch = "wasm32"))]
pub(crate) fn restore_grow(pages: usize) -> bool {
    ALLOCATOR.0.restore_grow(pages)
}

/// Bytes of memory managed by the allocator (on the native target: equal to `usage().used`).
#[cfg(not(feature = "family"))]
pub fn footprint() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        ALLOCATOR.0.footprint()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        usage().used
    }
}

/// Highest footprint since start (on the native target: `usage().high_water`).
#[cfg(not(feature = "family"))]
pub fn footprint_high_water() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        ALLOCATOR.0.footprint_high_water()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        usage().high_water
    }
}

/// Calls the family entry the host stored at function-table index `idx` in this instance's exported
/// table. On wasm32 a function pointer IS its table index, so the index converts to the typed entry
/// below; other targets have no such table and refuse with a usage status.
///
/// # Safety
/// `idx` must be an index [`crate::kdispatch::family_take`] recorded: the host grows this instance's
/// table, stores a `(i32, i32, i32) -> i32` family entry there, and only then records the index, so
/// the entry is callable with this signature and no other index reaches here. The family shares this
/// memory and writes only through `k.*`; the three arguments are plain integers (a tuple address).
#[cfg(target_arch = "wasm32")]
pub(crate) fn call_family(idx: u32, a: i32, b: i32, c: i32) -> i32 {
    // SAFETY: `idx` was recorded by `family_take` (see above) and names a live `(i32, i32, i32) -> i32`
    // entry in this instance's table; on wasm32 the function pointer is that index.
    unsafe {
        let entry: extern "C" fn(i32, i32, i32) -> i32 =
            core::mem::transmute::<u32, extern "C" fn(i32, i32, i32) -> i32>(idx);
        entry(a, b, c)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn call_family(_idx: u32, _a: i32, _b: i32, _c: i32) -> i32 {
    2
}
