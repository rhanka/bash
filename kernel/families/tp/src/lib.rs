//! tp family (test-only, never shipped): calls re as a library and every k.*.
#![no_std]

use kshim::*;

#[link(wasm_import_module = "re")]
extern "C" { #[link_name = "match"] fn match_fn(pat: u32, pat_len: u32, text: u32) -> u32; }

#[no_mangle]
pub extern "C" fn start(a: i32, b: i32, c: i32) -> i32 {
    let _ = a; let _ = b; let _ = c;
    // Drive every k.* at least once so tp covers the allow-list gate.
    let _ = k_alloc(0, 1, 1);
    let _ = k_free(0, 0, 0);
    let _ = k_out(1, 0, 0);
    let _ = k_inp(0, 0, 1);
    let _ = k_vfs(0, 0, 0);
    let _ = k_work(1, 0, 0);
    let _ = k_ytest(0, 0, 1);
    let _ = k_env(0, 0, 0);
    let _ = k_err(0, 0, 0);
    let _ = k_opt(0, 0, 0);
    let _ = k_num(0, 0, 0);
    let _ = k_re(0, 0, 0);
    let _ = k_walk(0, 0, 0);
    // Call re as a library (the re family also exports match_fn).
    let r = unsafe { match_fn(0, 0, 0) };
    let _ = r;
    0
}
#[no_mangle]
pub extern "C" fn resume(_a: i32, _b: i32, _c: i32) -> i32 { 0 }
#[no_mangle]
pub extern "C" fn drop(_a: i32, _b: i32, _c: i32) -> i32 { 0 }

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { core::arch::wasm32::unreachable() }
#[cfg(not(target_arch = "wasm32"))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }
