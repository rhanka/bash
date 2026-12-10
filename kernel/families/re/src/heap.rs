//! The allocation-error hook of a family build.
//!
//! `kernel/src/mem` declares `alloc` for the whole kernel, so a family build links that crate without ever
//! calling the allocator: every block it uses comes from `kernel/src/mem/arena.rs`, taken from the core arena
//! with `k.alloc`. The kernel installs the refusing allocator a family build needs (`kernel/src/mem/
//! family_heap.rs`, the one owner of `#[global_allocator]`); what `alloc` also asks for, and what only the
//! module that links it can answer, is the hook it calls when an allocation fails. A family has no message
//! channel open at that point, so it traps.

/// The allocation-error hook: a family fails loudly instead of writing over the memory it shares with the core.
#[no_mangle]
pub extern "C" fn __rust_alloc_error_handler(_size: usize, _align: usize) -> ! {
    core::arch::wasm32::unreachable()
}
