//! Allocator shim: the `k.*` bindings a family calls.
//!
//! A family links this crate but never calls it: its sources reach the core through `crate::region`,
//! which `kernel/families/<family>/build.rs` resolves to this module. The kernel tree it compiles is the
//! core's own (`kernel/src/mem`, `kernel/src/regex`, `kernel/src/util`), staged by `#[path]`: there is no
//! copy of the kernel here, and `mem` differs only by the `family` cargo feature.
#![no_std]

pub mod region;
