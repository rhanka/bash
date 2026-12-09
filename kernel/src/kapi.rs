//! Kapi spike directory. Closed ids, arena constants, service stubs.
//! All functions are iterative, return codes, no panic; no raw-memory code here (the arena
//! holder is in mem/karena.rs).


pub const BUILD_ID: u32 = 0xB1_5EED_01;
pub const FAMILY_DEV: u8 = 0;
pub const FAMILY_RE: u8 = 1;
pub const FAMILY_FS: u8 = 2;
pub const FAMILY_TP: u8 = 3;
pub const FAMILY_COUNT: u8 = 4;

pub fn family_name(id: u8) -> Option<&'static str> {
    match id {
        FAMILY_DEV => Some("dev"),
        FAMILY_RE => Some("re"),
        FAMILY_FS => Some("fs"),
        FAMILY_TP => Some("tp"),
        _ => None,
    }
}
/// One family's slot: 8 KiB inside the reserved family region (`mem::karena`), in family-id order.
/// The region base is a link-layout fact of the core build, read at runtime, never a constant here:
/// the family build tool asks the built core for it (`k_family_region_base`) and links each family
/// with that slot as its global base.
pub fn family_slot(id: u8) -> Option<u32> {
    if id >= FAMILY_COUNT {
        return None;
    }
    Some(
        crate::mem::karena::family_region_base()
            .wrapping_add(id as usize * SLOT_SIZE as usize) as u32,
    )
}
pub const ARENA_BASE: u32 = 0x0011_2000;
pub const ARENA_TOTAL: u32 = 32 * 1024;
pub const SLOT_SIZE: u32 = 8 * 1024;
pub const STACK_SIZE: u32 = 2 * 1024;
pub const GUARD_PATTERN: u32 = 0xBA5E_BABE;
pub const STACK_BOUND: u32 = 2048;
pub const GUARD_GAP: u32 = 2048;

pub fn command_family(name: &[u8]) -> Option<u8> {
    match name {
        b"analyzeSites" | b"coverage" => Some(FAMILY_DEV),
        b"grep" | b"egrep" | b"fgrep" | b"rg" | b"sed" | b"awk" => Some(FAMILY_RE),
        b"cat" | b"ls" | b"mkdir" | b"rm" | b"cp" | b"mv" => Some(FAMILY_FS),
        b"tp-ping" => Some(FAMILY_TP),
        _ => None,
    }
}
pub fn stack_slot(id: u8) -> Option<u32> {
    family_slot(id).map(|s| s.wrapping_add(SLOT_SIZE).wrapping_sub(STACK_SIZE))
}
pub fn guard_ok(id: u8, got: u32) -> bool {
    if family_slot(id).is_none() { return false; }
    got == GUARD_PATTERN
}
pub const ALLOW_LIST: &[&str] = &[
    "alloc", "free", "out", "inp", "vfs", "work",
    "ytest", "env", "err", "opt", "num", "re", "walk",
];
// Family dispatch (spike B1): `k_family_runs` is the spike's oracle export, the count of commands a
// family ran in this instance. Zero until dispatch exists; see `kdispatch`.
#[no_mangle]
pub extern "C" fn k_family_runs() -> u32 { crate::kdispatch::family_runs() }
// Family dispatch (spike B1): where this core build reserved the family slots. The family build
// tool (`tools/spike-b1-build.mjs`) instantiates the built core, calls this, and links each family
// with `--global-base` at its slot inside the region.
#[no_mangle]
pub extern "C" fn k_family_region_base() -> u32 { crate::mem::karena::family_region_base() as u32 }
// The k.* bump arena lives in mem/karena.rs (its interior mutability needs raw access).
pub use crate::mem::karena::{arena_base, arena_len, arena_lin, arena_read, arena_write, ARENA_LEN};
use crate::mem::karena::{bump, ARENA_ALIGN};
#[no_mangle]
pub extern "C" fn k_alloc(len: u32, align: u32, budget: u32) -> u32 {
    if len == 0 || align == 0 || budget == 0 { return 0; }
    if len > 1_048_576 { return 0; }
    if !align.is_power_of_two() || align as usize > ARENA_ALIGN { return 0; }
    bump(len, align)
}
#[no_mangle]
pub extern "C" fn k_free(ptr: u32, len: u32, align: u32) -> u32 { let _ = (ptr, len, align); 0 }
#[no_mangle]
pub extern "C" fn k_out(fd: u32, ptr: u32, len: u32) -> u32 { crate::mem::karena::family_out(fd, ptr, len) }
#[no_mangle]
pub extern "C" fn k_inp(ptr: u32, len: u32, budget: u32) -> u32 { let _ = (ptr, len, budget); 0 }
#[no_mangle]
pub extern "C" fn k_vfs(op: u32, ptr: u32, len: u32) -> u32 { let _ = (op, ptr, len); 0 }
#[no_mangle]
pub extern "C" fn k_work(units: u32, ptr: u32, len: u32) -> u32 { let _ = (units, ptr, len); 0 }
#[no_mangle]
pub extern "C" fn k_ytest(ptr: u32, len: u32, budget: u32) -> u32 { let _ = (ptr, len, budget); 1 }
#[no_mangle]
pub extern "C" fn k_env(key_ptr: u32, key_len: u32, val_ptr: u32) -> u32 { let _ = (key_ptr, key_len, val_ptr); 0 }
#[no_mangle]
pub extern "C" fn k_err(code: u32, ptr: u32, len: u32) -> u32 { let _ = (code, ptr, len); code }
#[no_mangle]
pub extern "C" fn k_opt(argc: u32, argv_ptr: u32, argv_len: u32) -> u32 { let _ = (argc, argv_ptr, argv_len); 0 }
#[no_mangle]
pub extern "C" fn k_num(op: u32, ptr: u32, len: u32) -> u32 { let _ = (op, ptr, len); 0 }
#[no_mangle]
pub extern "C" fn k_re(op: u32, ptr: u32, len: u32) -> u32 { let _ = (op, ptr, len); 0 }
#[no_mangle]
pub extern "C" fn k_walk(root_ptr: u32, root_len: u32, cb: u32) -> u32 { let _ = (root_ptr, root_len, cb); 0 }
pub fn build_ok(id: u32) -> bool { id == BUILD_ID }
pub fn id_ok(id: u8) -> bool { family_name(id).is_some() }
#[cfg(test)]
mod tests;
