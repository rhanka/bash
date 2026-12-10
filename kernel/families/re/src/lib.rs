//! The `re` family: the kernel's `grep`, compiled from the kernel sources into a module of its own.
//!
//! Nothing here is a copy of a kernel file. `build.rs` stages the kernel modules this crate links
//! (`kernel/src/mem` with the `family` feature, `kernel/src/util`, `kernel/src/regex`) as `#[path]` modules,
//! and `crate::region` is the shim's `k.*` bindings, so the engine that matches a line is the core's engine
//! and the memory it uses comes from the core arena instead of a global allocator the family does not have.
//!
//! A run is one call: the host writes a tuple and the input of the run in the arena the two modules share,
//! calls `start` with the tuple's address, and reads `counter` to know how many runs this instance completed
//! (the dispatch oracle of the spike).
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
// The kernel modules the family links are whole: a command uses part of `util` and of the engine, and the
// unused rest is the kernel's surface, not dead code to prune.
#![allow(dead_code, unused_imports)]

// The kernel's memory module, compiled for a family: the blocks come from the core arena instead of a global
// allocator the family does not have (`kernel/src/mem/arena.rs`). Its `family` build also carries the
// module's panic handler and its refusing global allocator, so this crate declares neither.
extern crate sentropic_bash_kernel;

mod argv;
mod bytes;
mod grep;
mod heap;
mod input;
mod layout;
mod matcher;
mod out;
// The link of the kernel sources (`build.rs`): `crate::mem` is the kernel's memory module compiled with the
// `family` feature, `crate::regex` and `crate::util` are the kernel's files, `crate::region` is the `k.*`
// bindings of the shim.
include!(concat!(env!("OUT_DIR"), "/stage.rs"));

use core::cell::Cell;

use argv::Mode;
use mem::{Budget, LimitId};

/// The highest number of bytes of one run's input: what the host may copy in a single call.
const INPUT_CAP: u64 = 64 * 1024 * 1024;

/// The number of `grep` runs this instance completed: the dispatch oracle of the spike.
static RUNS: Live = Live(Cell::new(0));
/// Non-zero while a run is in progress: a family never re-enters itself.
static LIVE: Live = Live(Cell::new(0));

/// A counter of the instance. A wasm instance is single-threaded, so a `Cell` needs no atomic.
struct Live(Cell<u32>);

// SAFETY: the family instance is single-threaded (wasm, no shared memory): the counters are only reached from
// the one instruction stream the core calls into. `Live` makes no other promise.
unsafe impl Sync for Live {}

impl Live {
    fn get(&self) -> u32 {
        self.0.get()
    }
    fn set(&self, value: u32) {
        self.0.set(value)
    }
}

/// Runs one command. `tuple` addresses the run tuple the host wrote (`layout::Run`); the family reads it,
/// searches the input it names, and returns `grep`'s exit status.
fn family_grep(tuple: u32) -> i32 {
    if LIVE.get() != 0 {
        internal();
        return grep::E_USAGE;
    }
    LIVE.set(1);
    let status = run(tuple);
    LIVE.set(0);
    RUNS.set(RUNS.get().wrapping_add(1));
    status
}

fn run(tuple: u32) -> i32 {
    let Some(tuple) = layout::read(tuple) else {
        internal();
        return grep::E_USAGE;
    };
    if region::FAMILY_RE != tuple.slot {
        internal();
        return grep::E_USAGE;
    }
    let Ok(b) = Budget::root(LimitId::CEILING, INPUT_CAP) else {
        internal();
        return grep::E_USAGE;
    };
    let Some(argv) = layout::argument_views(&tuple, &b) else {
        internal();
        return grep::E_USAGE;
    };
    let Ok(args) = argv::parse(&argv, Mode::Basic, &b) else {
        internal();
        return grep::E_USAGE;
    };
    let Some(input) = input::Input::new(tuple.input, tuple.input_len, &b) else {
        internal();
        return grep::E_USAGE;
    };
    let name = (tuple.name_len > 0).then(|| layout::arena(tuple.name, tuple.name_len)).flatten();
    grep::run(&args, input, name, &b)
}

/// Reports an internal error (a tuple the family cannot read) and returns its code.
fn internal() -> i32 {
    let _ = region::k_err(grep::E_USAGE as u32);
    grep::E_USAGE
}

/// The number of runs this instance completed: the dispatch oracle of the spike.
#[no_mangle]
pub extern "C" fn counter(_a: i32, _b: i32, _c: i32) -> i32 {
    RUNS.get() as i32
}

/// Runs one command: `a` addresses the run tuple. `start` is what the core dispatches to.
#[no_mangle]
pub extern "C" fn start(a: i32, _b: i32, _c: i32) -> i32 {
    family_grep(a as u32)
}

/// A run never suspends: a family call returns its status, so `resume` is `start` and is never reached
/// twice for the same run.
#[no_mangle]
pub extern "C" fn resume(a: i32, _b: i32, _c: i32) -> i32 {
    family_grep(a as u32)
}

/// Releases the instance's state. The arena belongs to the core and the run holds nothing across calls, so
/// this only clears the liveness flag.
#[no_mangle]
pub extern "C" fn drop(_a: i32, _b: i32, _c: i32) -> i32 {
    LIVE.set(0);
    0
}
