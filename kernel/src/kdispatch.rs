//! Family dispatch (spike B1): the kernel-side surface a loaded family needs, and its oracle.
//!
//! The host instantiates a family against THIS instance's memory and `k.*` exports, grows this
//! instance's exported function table, stores the family's entry there, and hands the kernel the
//! index through [`family_take`]. For `grep`, [`run_re`] stages the arguments and one input in
//! ordinary kernel buffers, writes the run tuple both sides share (`LAYOUT` below, the same id
//! `kernel/families/re/src/layout.rs` reads), and calls the recorded index through
//! `mem::call_family`. No index recorded, no family for the name, an input the kernel cannot stage
//! whole, or a command shape the family does not serve: `run_re` declines (`None`) and the monolith
//! grep runs exactly as before. [`family_runs`] counts every family call: the spike's oracle.

use core::sync::atomic::{AtomicU32, Ordering};

use crate::cmd::{CmdCtx, CmdPoll};
use crate::fiber::Fail;
use crate::fs::{Ok_, Op};
use crate::kapi;
use crate::mem::{KBytes, KVec};

/// The run-tuple layout id, written as word 0 of every tuple (see `kernel/families/re/src/layout.rs`).
const LAYOUT: u32 = 0x0000_B101;
/// The most input bytes one family call may read (the family's own cap, `INPUT_CAP`).
const INPUT_CAP: u64 = 64 * 1024 * 1024;
/// How many bytes one `ReadFile` asks the VFS for.
const READ_CHUNK: u32 = 1024 * 1024;

/// The table index the host recorded through [`family_take`], or 0 when no family serves this instance.
static INDEX: AtomicU32 = AtomicU32::new(0);
/// The number of family calls this instance made: the dispatch oracle.
static RUNS: AtomicU32 = AtomicU32::new(0);

/// The number of family calls this instance made. Zero until the host records a family and a
/// dispatched command calls it.
pub fn family_runs() -> u32 {
    RUNS.load(Ordering::Relaxed)
}

/// Records the function-table index `idx` the host stored the family's entry at. Index 0 is the
/// wasm null reference and is refused, as is any non-positive index: only a positive index the host
/// grew the table for can ever dispatch. Returns 1 when recorded, 0 when refused.
#[no_mangle]
pub extern "C" fn family_take(idx: i32) -> i32 {
    if idx <= 0 {
        return 0;
    }
    INDEX.store(idx as u32, Ordering::Relaxed);
    1
}

/// Runs the `re` family for one `grep` (the basic mode; `egrep`/`fgrep` stay on the monolith), or
/// returns `None` to decline, in which case the caller runs the monolith grep unchanged. The family
/// prints through `k.out` (this command's stdout) and answers with grep's exit status: 0 a line was
/// selected, 1 none was, 2 an error. With several file operands the family runs once per input and
/// the statuses aggregate the way grep's do (2 dominates, then 0).
pub(crate) fn run_re(ctx: &mut CmdCtx<'_>, args: &[KBytes], basic: bool) -> Option<Result<CmdPoll, Fail>> {
    if !basic {
        return None;
    }
    let idx = INDEX.load(Ordering::Relaxed);
    if idx == 0 || kapi::command_family(b"grep").is_none() {
        return None;
    }
    // Stage argv flat plus its (address, length) words, and every input, before any call: a decline
    // after output started would print half a grep twice. Staging copies live in kernel buffers for
    // the calls' duration, and the family reads them in place (shared memory, no copy in or out).
    let b = ctx.live_budget().clone();
    let mut flat = KBytes::new_in(&b);
    // Reserve the whole argv block up front: the words below name byte offsets in it, and a later
    // reallocation would move the block out from under the addresses already recorded.
    let argv_total: usize = args.iter().map(|a| a.len()).sum();
    if flat.try_reserve(argv_total).is_err() {
        return None;
    }
    let mut words: KVec<u32> = KVec::new_in(&b);
    for arg in args {
        let base = flat.as_slice().as_ptr() as u32;
        let at = base.wrapping_add(flat.len() as u32);
        if flat.try_extend_from_slice(arg.as_slice()).is_err() || words.try_push(at).is_err() || words.try_push(arg.len() as u32).is_err() {
            return None;
        }
    }
    let (operands, consume_stdin) = scan_operands(ctx, args)?;
    // Every input staged before the first call: staged[i] holds operand i's bytes (empty for stdin,
    // whose one copy below serves every `-` and the no-operand case alike).
    let mut staged: KVec<KBytes> = KVec::new_in(&b);
    let mut stdin_copy: Option<KBytes> = None;
    let needs_stdin = operands.is_empty() || operands.iter().any(|o| o.as_slice() == b"-");
    if needs_stdin {
        let mut copy = KBytes::new_in(&b);
        for chunk in ctx.stdin().chunks() {
            if copy.try_extend_from_slice(chunk).is_err() {
                return None;
            }
        }
        stdin_copy = Some(copy);
    }
    for operand in operands.iter() {
        if operand.as_slice() == b"-" {
            staged.try_push(KBytes::new_in(&b)).ok()?;
        } else {
            staged.try_push(read_whole(ctx, operand.as_slice())?).ok()?;
        }
    }
    let total: u64 = staged.iter().map(|i| i.len() as u64).sum::<u64>()
        + stdin_copy.as_ref().map_or(0, |s| s.len() as u64) * operands.iter().filter(|o| o.as_slice() == b"-").count().max(usize::from(operands.is_empty())) as u64;
    if total > INPUT_CAP {
        return None;
    }
    ctx.charge_work(total.max(1)).ok()?;
    let mut tuple: KVec<u32> = KVec::new_in(&b);
    for _ in 0..9 {
        tuple.try_push(0).ok()?;
    }
    // The family's output (`k.out`) belongs to this command: install the sink for the calls below.
    crate::mem::karena::set_out_sink(ctx as *mut CmdCtx<'_> as usize);
    let argv_ptr = words.as_slice().as_ptr() as u32;
    let argv_len = (args.len() * 8) as u32;
    let (mut matched, mut failed) = (false, false);
    let n_calls = if operands.is_empty() { 1 } else { operands.len() };
    for n in 0..n_calls {
        let from_stdin = operands.is_empty()
            || operands.get(n).map_or(false, |o| o.as_slice() == b"-");
        let input: &KBytes = if from_stdin {
            stdin_copy.as_ref().expect("staged stdin")
        } else {
            staged.get(n).expect("staged operand bytes")
        };
        tuple.as_mut_slice()[0] = LAYOUT;
        tuple.as_mut_slice()[1] = kapi::FAMILY_RE as u32;
        tuple.as_mut_slice()[2] = args.len() as u32;
        tuple.as_mut_slice()[3] = argv_ptr;
        tuple.as_mut_slice()[4] = argv_len;
        tuple.as_mut_slice()[5] = input.as_slice().as_ptr() as u32;
        tuple.as_mut_slice()[6] = input.len() as u32;
        // With several file operands the family runs once per file and cannot know which name this
        // call's input carries: name it (words 7/8), or leave both zero for argv-derived naming.
        let (name_ptr, name_len) = if !from_stdin && operands.len() > 1 {
            let operand = operands.get(n).expect("operand of this call");
            (operand.as_slice().as_ptr() as u32, operand.len() as u32)
        } else {
