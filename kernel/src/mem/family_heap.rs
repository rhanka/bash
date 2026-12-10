// The global allocator of a family build: there is none.
//
// `alloc` is declared by `kernel/src/mem/mod.rs` for the whole kernel, so the family build links the crate
// without ever calling it: every block a family uses comes from `kernel/src/mem/arena.rs` (`k.alloc` inside
// the core arena). `alloc` still requires an allocator wherever it is linked, and the kernel's real one is
// the core's (`feature` off), so this one refuses every request: a family that reached `alloc` fails instead
// of writing over the memory it shares with the core. The module that compiles the kernel as a family
// provides the matching allocation-error hook (`kernel/families/re/src/heap.rs`).
//
// This file is compiled only for the kernel crate built as a family (`family` on). The family module's own
// instantiation of `mem` sets `family_module` and brings its own allocator (`kernel/families/re/src/heap.rs`),
// so the two never meet in one crate.

use core::alloc::{GlobalAlloc, Layout};

/// Refuses everything: unusable by construction, so a family stays on its arena.
struct FamilyHeap;

// SAFETY: every method returns a null pointer or does nothing, and touches no memory. That is a valid, if
// useless, `GlobalAlloc`; nothing in a family calls it.
unsafe impl GlobalAlloc for FamilyHeap {
    unsafe fn alloc(&self, _layout: Layout) -> *mut u8 {
        core::ptr::null_mut()
    }
    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {}
}

#[global_allocator]
static FAMILY_HEAP: FamilyHeap = FamilyHeap;
