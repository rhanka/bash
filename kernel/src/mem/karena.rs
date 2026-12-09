//! B1 spike (BR78-EX1): the k.* bump arena. Families share the core's linear memory and
//! receive raw i32 addresses, so the holder needs interior mutability over raw bytes; that
//! unsafety lives here, under mem/, with the other allocator internals.

use core::cell::{Cell, UnsafeCell};

// Bump arena for k_alloc spike: core-side allocation backing for families.
// Families share linear memory; returned pointers are inside this arena.
// The arena and its bump offset live in a `static` holder (never a `static mut`): the
// bytes are written through the holder's `UnsafeCell` and read back by families through
// their linear-memory pointers, as the wasm FFI contract requires.
pub const ARENA_LEN: usize = 64 * 1024;
pub const ARENA_ALIGN: usize = 16;
struct KArena {
    // Written by `k_alloc` and `arena_write` only, each after a bounds check.
    bytes: UnsafeCell<[u8; ARENA_LEN]>,
    // The bump offset: a plain `Cell`, no pointer arithmetic, no unsafety of its own.
    off: Cell<usize>,
}
impl KArena {
    const fn new() -> Self {
        Self { bytes: UnsafeCell::new([0; ARENA_LEN]), off: Cell::new(0) }
    }
}
#[repr(align(16))]
struct KArenaHolder(KArena);
// SAFETY: the kernel runs one shell execution at a time in one linear memory (spec L1a-1
// section 4): `k_alloc` and `arena_write` only ever run inside that single execution,
// so the holder is never accessed concurrently.
unsafe impl Sync for KArenaHolder {}
static KARENA: KArenaHolder = KArenaHolder(KArena::new());

// The family slot region (spike B1, spec SZ 4.2): 32 KiB reserved in the core's own data, between
// its other statics and its heap, holding one 8 KiB slot per family. A family's statics and stack
// live in its slot (`--global-base` at family link time, from `family_region_base` below), so they
// can never meet a core heap block; the core heap begins above the region. Only the core build
// reserves it: a family's staged copy of this module would waste its own slot on it.
#[cfg(not(feature = "family"))]
#[repr(align(8192))]
struct FamilyRegion(UnsafeCell<[u8; 32 * 1024]>);

// SAFETY: same single-execution argument as `KArenaHolder` above; the region bytes are written only
// by the family whose slot they are, called from that one execution.
#[cfg(not(feature = "family"))]
unsafe impl Sync for FamilyRegion {}

#[cfg(not(feature = "family"))]
static FAMILY_REGION: FamilyRegion = FamilyRegion(UnsafeCell::new([0; 32 * 1024]));

/// The base address of the family slot region, 8 KiB aligned. Zero in a family build, whose staged
/// copy reserves nothing (the core's region is the only one).
pub fn family_region_base() -> usize {
    #[cfg(feature = "family")]
    {
        0
    }
    #[cfg(not(feature = "family"))]
    {
        FAMILY_REGION.0.get() as usize
    }
}

/// The arena's address as the kernel sees it, which is also the bump origin.
pub fn arena_base() -> usize {
    KARENA.0.bytes.get() as usize
}

/// The same address as families see it. They receive an `i32` linear-memory address, so
/// a host wider than 32 bits keeps the low 32 bits. `None` when the holder sits above
/// 4 GiB, in which case no family pointer could name it.
pub fn arena_lin() -> Option<usize> {
    let base = arena_base();
    if base > u32::MAX as usize { None } else { Some(base as u64 as u32 as usize) }
}

/// The arena length, so callers never re-derive it.
pub fn arena_len() -> usize { ARENA_LEN }

/// The bump offset a family pointer stands for: `None` outside the arena.
fn arena_off(ptr: u32) -> Option<usize> {
    let start = (ptr as usize).checked_sub(arena_lin()?)?;
    if start <= ARENA_LEN { Some(start) } else { None }
}

/// Copies `src` into the arena at `ptr`, the write a family's pointer stands for.
/// False when `[ptr, ptr+src.len())` leaves the arena, in which case nothing is written.
pub fn arena_write(ptr: u32, src: &[u8]) -> bool {
    let start = match arena_off(ptr) {
        Some(s) if src.len() <= ARENA_LEN - s => s,
        _ => return false,
    };
    // SAFETY: single-threaded over this holder (see the `Sync` note) and the range
    // `[start, start + src.len())` was checked inside the arena above; no other
    // reference to those bytes is live in this call.
    unsafe {
        let bytes = KARENA.0.bytes.get() as *mut u8;
        core::ptr::copy_nonoverlapping(src.as_ptr(), bytes.add(start), src.len());
    }
    true
}

/// The bytes at `ptr` for `len`, so a caller reads the arena the way a family does
/// instead of comparing raw addresses. `None` when `[ptr, ptr+len)` leaves the arena.
pub fn arena_read(ptr: u32, len: usize) -> Option<&'static [u8]> {
    let start = arena_off(ptr)?;
    if len > ARENA_LEN - start { return None; }
    // SAFETY: single-threaded over this holder, the range was checked inside the arena,
    // and the reference is read-only over a static that outlives the call.
    let arena = unsafe { &*KARENA.0.bytes.get() };
    Some(&arena[start..start + len])
}


/// Bumps the arena by `len` bytes at `align` (a power of two at most ARENA_ALIGN), returning
/// the family-visible address, or 0 when it does not fit.
pub fn bump(len: u32, align: u32) -> u32 {
    let base = match arena_lin() {
        Some(b) => b,
        None => return 0,
    };
    let off = KARENA.0.off.get();
    let aligned = match base.checked_add(off).and_then(|v| v.checked_add(align as usize - 1)) {
        Some(v) => v & !(align as usize - 1),
        None => return 0,
    };
    let end = match aligned.checked_sub(base).and_then(|d| d.checked_add(len as usize)) {
        Some(v) => v,
        None => return 0,
    };
    if end > ARENA_LEN { return 0; }
    KARENA.0.off.set(end);
    aligned as u32
}

/// The command context a family call writes to (`kdispatch` installs it around the call), as a raw
/// address because the family reaches it only through the `k.out` entry below. Zero outside a call.
static OUT_SINK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Installs `sink` (a `CmdCtx` address) for the family `k.out` service, or clears it with 0.
pub fn set_out_sink(sink: usize) {
    OUT_SINK.store(sink, core::sync::atomic::Ordering::Relaxed);
}

/// The `k.out` service: writes `[ptr, ptr+len)` of the shared memory to the calling command's
/// stdout (fd 1) or stderr (fd 2), returning the byte count written (0 on refusal, which the family
/// reads as its own output error). Outside a family call there is no command to write to and the
/// historical stub answer (pretend-written) is kept.
pub fn family_out(fd: u32, ptr: u32, len: u32) -> u32 {
    // A family's staged copy of this module has no `cmd` module and never serves `k.out` (it calls
    // the core's): keep the stub answer there.
    #[cfg(feature = "family")]
    {
        let _ = (fd, ptr);
        len
    }
    #[cfg(not(feature = "family"))]
    {
        let sink = OUT_SINK.load(core::sync::atomic::Ordering::Relaxed);
        if sink == 0 {
            return len;
        }
        if fd != 1 && fd != 2 {
            return 0;
        }
        // SAFETY: `ptr`/`len` name a live block of the shared memory the calling family just wrote
        // (its output buffer), and `sink` is the `CmdCtx` on the stack of the `run_re` call that
        // dispatched this family call, still live for the call's duration. Read only here.
        let bytes = unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) };
        // SAFETY: same `sink` liveness as above; `CmdCtx::stdout`/`stderr` are the ordinary
        // command output paths (budget-charged through the fiber).
        let ctx = unsafe { &mut *(sink as *mut crate::cmd::CmdCtx<'_>) };
        let written = if fd == 1 { ctx.stdout(bytes) } else { ctx.stderr(bytes) };
        match written {
            Ok(()) => len,
            Err(_) => 0,
        }
    }
}
