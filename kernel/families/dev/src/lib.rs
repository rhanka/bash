//! dev family: trivial, no command. Serves analyzeSites/coverage tables.
#![no_std]

use kshim::*;

#[no_mangle]
pub extern "C" fn start(_a: i32, _b: i32, _c: i32) -> i32 {
    // Real k.* call to prove the link: alloc 0 is a no-op in the stub.
    let _ = k_alloc(0, 1, 1);
    0
}
#[no_mangle]
pub extern "C" fn resume(_a: i32, _b: i32, _c: i32) -> i32 { 0 }
#[no_mangle]
pub extern "C" fn drop(_a: i32, _b: i32, _c: i32) -> i32 { 0 }

// Trivial analysis table walk, iterative, no recursion, bounded.
#[no_mangle]
pub extern "C" fn analyze_sites(ptr: u32, len: u32, _x: u32) -> u32 {
    let mut i = 0;
    let mut count = 0u32;
    while i < len {
        let v = read_byte(ptr, i);
        if v == b'/' { count = count.wrapping_add(1); }
        i += 1;
    }
    count
}

#[inline]
fn read_byte(base: u32, off: u32) -> u8 {
    // SAFETY: shared linear memory address is valid by the fixed-slot contract.
    unsafe { *(base.wrapping_add(off) as *const u8) }
}

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { core::arch::wasm32::unreachable() }
#[cfg(not(target_arch = "wasm32"))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }
