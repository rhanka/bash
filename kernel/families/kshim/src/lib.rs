//! Allocator shim: the `k.*` bindings a family calls.
//!
//! Two surfaces over the same core exports. The crate root carries the wide `k_*` wrappers
//! (three `u32` arguments each, forwarded unchanged) that `dev`, `fs` and `tp` reach through
//! `use kshim::*`. The [`region`] module carries the narrowed bindings `re` links: `re` never
//! links this crate for them, its `build.rs` stages `region.rs` by `#[path]` as `crate::region`,
//! so `region`'s signatures (`k_work(units)`, `k_err(code)`) are `re`'s and must not be widened
//! to match the root. Both bind the same `k.*` imports; the linker merges each pair by name.
#![no_std]

pub mod region;

#[link(wasm_import_module = "k")]
extern "C" {
    #[link_name = "alloc"] fn alloc(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "free"] fn free(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "out"] fn out(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "inp"] fn inp(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "vfs"] fn vfs(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "work"] fn work(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "ytest"] fn ytest(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "env"] fn env(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "err"] fn err(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "opt"] fn opt(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "num"] fn num(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "re"] fn re(a: u32, b: u32, c: u32) -> u32;
    #[link_name = "walk"] fn walk(a: u32, b: u32, c: u32) -> u32;
}

#[inline] pub fn k_alloc(l: u32, a: u32, b: u32) -> u32 { unsafe { alloc(l, a, b) } }
#[inline] pub fn k_free(p: u32, l: u32, a: u32) -> u32 { unsafe { free(p, l, a) } }
#[inline] pub fn k_out(fd: u32, p: u32, l: u32) -> u32 { unsafe { out(fd, p, l) } }
#[inline] pub fn k_inp(p: u32, l: u32, b: u32) -> u32 { unsafe { inp(p, l, b) } }
#[inline] pub fn k_vfs(op: u32, p: u32, l: u32) -> u32 { unsafe { vfs(op, p, l) } }
#[inline] pub fn k_work(u: u32, p: u32, l: u32) -> u32 { unsafe { work(u, p, l) } }
#[inline] pub fn k_ytest(p: u32, l: u32, b: u32) -> u32 { unsafe { ytest(p, l, b) } }
#[inline] pub fn k_env(kp: u32, kl: u32, vp: u32) -> u32 { unsafe { env(kp, kl, vp) } }
#[inline] pub fn k_err(c: u32, p: u32, l: u32) -> u32 { unsafe { err(c, p, l) } }
#[inline] pub fn k_opt(ac: u32, ap: u32, al: u32) -> u32 { unsafe { opt(ac, ap, al) } }
#[inline] pub fn k_num(op: u32, p: u32, l: u32) -> u32 { unsafe { num(op, p, l) } }
#[inline] pub fn k_re(op: u32, p: u32, l: u32) -> u32 { unsafe { re(op, p, l) } }
#[inline] pub fn k_walk(rp: u32, rl: u32, cb: u32) -> u32 { unsafe { walk(rp, rl, cb) } }
