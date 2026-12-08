//! re family: kernel/src/regex compiled into the family, plus grep and [[ =~ ]] directory service.
#![no_std]

mod mem;
mod util;

use kshim::*;
use mem::{Budget, LimitId, MemError};
use util::bytes_in;

#[path = "../../../src/regex/mod.rs"]
mod regex;

use regex::{BreDialect, CompileLimits, CompiledRegex, RegexFlags, RegexMode};

#[cfg(not(target_arch = "wasm32"))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }
#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { core::arch::wasm32::unreachable() }

// Real regex compilation: ERE/BRE/Fixed/Perl subsets, Thompson NFA + PikeVM + DFA.
#[no_mangle]
pub extern "C" fn start(_a: i32, _b: i32, _c: i32) -> i32 {
    let _ = k_alloc(0, 1, 1);
    0
}
#[no_mangle]
pub extern "C" fn resume(_a: i32, _b: i32, _c: i32) -> i32 { 0 }
#[no_mangle]
pub extern "C" fn drop(_a: i32, _b: i32, _c: i32) -> i32 { 0 }

#[inline]
fn read_slice(ptr: u32) -> (u32, u32) {
    // SAFETY: core writes {ptr,len} pair at the slot.
    unsafe { (*(ptr as *const u32), *((ptr.wrapping_add(4)) as *const u32)) }
}
#[inline]
fn slice_bytes(ptr: u32) -> &'static [u8] {
    let (base, len) = read_slice(ptr);
    // SAFETY: base+len is inside shared memory and initialised by the core.
    unsafe { core::slice::from_raw_parts(base as *const u8, len as usize) }
}

// [[ =~ ]] service: returns 1 match, 0 no match. Pattern is ERE.
#[no_mangle]
pub extern "C" fn r#match(pat_ptr: u32, _pat_len: u32, text_ptr: u32) -> u32 {
    let pat = slice_bytes(pat_ptr);
    let text = slice_bytes(text_ptr);
    let b = match Budget::root(LimitId::CEILING, 64*1024*1024) { Ok(v)=>v, Err(_)=>return 2 };
    let flags = RegexFlags::default();
    let mut re = match CompiledRegex::compile(pat, RegexMode::Extended, flags, CompileLimits::default(), &b) {
        Ok(v)=>v, Err(_)=>return 2,
    };
    let mut work = |_: u64| Ok(());
    match re.is_match(text, &b, &mut work) { Ok(v)=> if v {1} else {0}, Err(_)=>2 }
}

#[no_mangle]
pub extern "C" fn re_match(pat: u32, text: u32, _x: u32) -> u32 { r#match(pat, 0, text) }

// grep: ERE scan of input for pat, write matching lines to out_fd.
#[no_mangle]
pub extern "C" fn grep(pat_ptr: u32, input_ptr: u32, out_fd: u32) -> i32 {
    let _ = k_num(0, pat_ptr, 0);
    let input = slice_bytes(input_ptr);
    let pat = slice_bytes(pat_ptr);
    let b = match Budget::root(LimitId::CEILING, 64*1024*1024) { Ok(v)=>v, Err(_)=>return 1 };
    let mut re = match CompiledRegex::compile(pat, RegexMode::Extended, RegexFlags{allow_backrefs:false,..Default::default()}, CompileLimits::default(), &b) {
        Ok(v)=>v, Err(_)=>return 1,
    };
    let mut count = 0i32;
    // Iterate lines; zero recursion, work-charged.
    let mut start = 0usize;
    let mut pos = 0usize;
    // SAFETY for k_work: input_ptr is a valid slot.
    let _ = k_work(1, input_ptr, input.len() as u32);
    while pos < input.len() {
        if input[pos]==b'\n' {
            let line = &input[start..pos];
            let mut work = |_: u64| Ok(());
            if let Ok(true) = re.is_match(line, &b, &mut work) {
                let _ = k_out(out_fd, input_ptr.wrapping_add(start as u32), (pos-start) as u32);
                let _ = k_out(out_fd, input_ptr.wrapping_add(pos as u32), 1);
                count+=1;
            }
            start = pos+1;
        }
        pos+=1;
        if pos>1_000_000 { break; }
    }
    // tail without newline
    if start < input.len() {
        let mut work=|_:u64|Ok(());
        if let Ok(true)= re.is_match(&input[start..], &b, &mut work) {
            let _ = k_out(out_fd, input_ptr.wrapping_add(start as u32), (input.len()-start) as u32);
            count+=1;
        }
    }
    let _ = data_end_check();
    if count>0 {0} else {1}
}

#[inline]
fn data_end_check()->u32{ 0 }
