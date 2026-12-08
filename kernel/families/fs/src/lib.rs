//! fs family: cat and ls -R derived from kernel/src/cmd/cat.rs and ls.rs (loop with cursor).
#![no_std]
use kshim::*;

#[no_mangle]
pub extern "C" fn start(_a: i32, _b: i32, _c: i32) -> i32 { let _ = k_alloc(0, 1, 1); 0 }
#[no_mangle]
pub extern "C" fn resume(_a: i32, _b: i32, _c: i32) -> i32 { 0 }
#[no_mangle]
pub extern "C" fn drop(_a: i32, _b: i32, _c: i32) -> i32 { 0 }

// cat: frame with args cursor, path, offset, failed; loop charged with k_work/ytest.
#[no_mangle]
pub extern "C" fn cat(fd_in: u32, ptr: u32, len: u32) -> i32 {
    // Mirrors Cat { args,index,path,offset,failed } from kernel/src/cmd/cat.rs.
    let mut index = 0u32;
    let _ = index;
    let mut offset: u64 = 0;
    let mut failed = false;
    let mut off = 0u32;
    // stdin empty branch
    if len == 0 {
        return 0;
    }
    while off < len {
        let chunk = if len - off > 4096 { 4096 } else { len - off };
        let _ = k_work(1, ptr.wrapping_add(off), chunk);
        let _ = k_vfs(0, ptr.wrapping_add(off), chunk);
        let _ = k_out(fd_in, ptr.wrapping_add(off), chunk);
        if chunk == 4096 { offset += 4096; } else { offset += chunk as u64; }
        off += chunk;
        if off >= len { break; }
        if k_ytest(ptr, len, 1)==0 && off>0 { /* yield not simulated */ }
    }
    if failed { 1 } else { 0 }
}

#[no_mangle]
pub extern "C" fn ls_walk(root_ptr: u32, root_len: u32, _x: u32) -> i32 {
    // ls -R via k_walk with core walker one level deep (kernel/src/cmd/ls.rs Listing).
    let cb = ls_walk as usize as u32;
    let _ = k_walk(root_ptr, root_len, cb);
    let _ = k_opt(0, root_ptr, root_len);
    let _ = k_env(root_ptr, root_len, 0);
    let _ = k_alloc(0, 1, 1);
    0
}

// Walker callback mirrors Listing::print: skip "." entries, print "name\n" via k_out, charge work.
#[no_mangle]
pub extern "C" fn on_entry(ptr: u32, len: u32, ctx: u32) -> u32 {
    // SAFETY: ptr/len are set by the core walker inside the arena.
    unsafe {
        let bytes = core::slice::from_raw_parts(ptr as *const u8, len as usize);
        if bytes.starts_with(b".") { return 0; }
    }
    let fd = if ctx==0 {1} else {ctx};
    let _ = k_out(fd, ptr, len);
    let _ = k_out(fd, ptr.wrapping_add(len), 1);
    let _ = k_work(1, ptr, len);
    let _ = k_err(0, ptr, len);
    let _ = k_inp(ptr, len, 1);
    0
}

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { core::arch::wasm32::unreachable() }
#[cfg(not(target_arch = "wasm32"))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }
