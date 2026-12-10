//! The `k.*` services a family calls, bound to the core's own wasm exports (wasm to wasm, no JS in between).
//!
//! Only the services a family actually imports appear here: an import nothing calls is still an import the
//! core must resolve, and the spike's allow-list only binds the names a family declares.

#[link(wasm_import_module = "k")]
extern "C" {
    #[link_name = "alloc"]
    fn alloc(len: u32, align: u32, budget: u32) -> u32;
    #[link_name = "out"]
    fn out(fd: u32, ptr: u32, len: u32) -> u32;
    #[link_name = "work"]
    fn work(units: u32, ptr: u32, len: u32) -> u32;
    #[link_name = "err"]
    fn err(code: u32, ptr: u32, len: u32) -> u32;
}

/// A block of `len` bytes inside the core arena, aligned for `align`, or 0 when it does not fit.
pub fn k_alloc(len: u32, align: u32, budget: u32) -> u32 {
    // SAFETY: plain integers; the core export checks them and returns an address inside the memory both
    // modules share, or 0.
    unsafe { alloc(len, align, budget) }
}

/// Writes `[ptr, ptr + len)` to the file descriptor `fd`; the result is the number of bytes written.
pub fn k_out(fd: u32, ptr: u32, len: u32) -> u32 {
    // SAFETY: the pointer comes from a live slice of the shared memory and `len` is that slice's length.
    unsafe { out(fd, ptr, len) }
}

/// Charges `units` to the running command's work budget.
pub fn k_work(units: u32) -> u32 {
    // SAFETY: plain integers; the core charges them to the running command.
    unsafe { work(units, 0, 0) }
}

/// Reports kernel error `code`; the core folds it into the command's status.
pub fn k_err(code: u32) -> u32 {
    // SAFETY: plain integers; the core records the code.
    unsafe { err(code, 0, 0) }
}

/// The slot of the `re` family, as the kernel numbers it (`kernel/src/kapi.rs`, `FAMILY_RE`): the run tuple
/// carries it, and a tuple that names another slot is refused.
pub const FAMILY_RE: u32 = 1;
