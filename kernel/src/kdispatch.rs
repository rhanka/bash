//! Family dispatch (spike B1): the kernel-side surface a loaded family needs, and its oracle.
//!
//! The host instantiates a family against THIS instance's memory and `k.*` exports, grows this
//! instance's exported function table, stores the family's entry there, and hands the kernel the
//! index through [`family_take`]. For `grep`, [`run_re`] points the shared run tuple at the
//! argument and input blocks already in memory (staging whole only file inputs and multi-chunk
//! stdin), writes the run tuple both sides share (`LAYOUT` below, the same id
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
    // Stage every input before any call: a decline after output started would print half a grep
    // twice. The argv words name each argument's existing kernel block directly (the blocks live
    // in this command's `args` for the calls' duration and shared memory lets the family read them
    // in place), so no flat argv copy is made; file inputs are staged whole into kernel buffers,
    // and a one-chunk stdin is borrowed in place instead of copied (see below).
    let b = ctx.live_budget().clone();
    let mut words: KVec<u32> = KVec::new_in(&b);
    if words.try_reserve(args.len() * 2).is_err() {
        return None;
    }
    for arg in args {
        if words.try_push(arg.as_slice().as_ptr() as u32).is_err() || words.try_push(arg.len() as u32).is_err() {
            return None;
        }
    }
    let (operands, consume_stdin) = scan_operands(args, &b)?;
    let operand_is_stdin = |oi: u32| args.get(oi as usize).map_or(false, |a| a.as_slice() == b"-");
    // Every file input staged before the first call: staged[i] holds operand i's bytes (empty for
    // stdin, whose staged pointer below serves every `-` and the no-operand case alike).
    let mut staged: KVec<KBytes> = KVec::new_in(&b);
    staged.try_reserve(operands.len()).ok()?;
    let mut stdin_copy: Option<KBytes> = None;
    let needs_stdin = operands.is_empty() || operands.iter().any(|&oi| operand_is_stdin(oi));
    let (stdin_ptr, stdin_len): (u32, u32) = if !needs_stdin {
        (0, 0)
    } else {
        let stdin = ctx.stdin();
        if stdin.chunk_count() == 1 {
            // One chunk is already one contiguous block of shared memory: lend its address to the
            // family instead of copying the whole input. The block is not touched until the calls
            // below are done (and `stdin` is cleared only after them).
            match stdin.chunks().next() {
                Some(first) => (first.as_ptr() as u32, first.len() as u32),
                None => (0, 0),
            }
        } else if stdin.is_empty() {
            (0, 0)
        } else {
            if stdin.len() > INPUT_CAP {
                return None;
            }
            let mut copy = KBytes::new_in(&b);
            if copy.try_reserve_exact(usize::try_from(stdin.len()).ok()?).is_err() {
                return None;
            }
            for chunk in stdin.chunks() {
                if copy.try_extend_from_slice(chunk).is_err() {
                    return None;
                }
            }
            let at = (copy.as_slice().as_ptr() as u32, copy.len() as u32);
            stdin_copy = Some(copy);
            at
        }
    };
    for &oi in operands.iter() {
        let operand = args.get(oi as usize).expect("operand index from scan_operands");
        if operand.as_slice() == b"-" {
            staged.try_push(KBytes::new_in(&b)).ok()?;
        } else {
            staged.try_push(read_whole(ctx, operand.as_slice())?).ok()?;
        }
    }
    let stdin_uses: u64 = if operands.is_empty() {
        1
    } else {
        operands.iter().filter(|&&oi| operand_is_stdin(oi)).count() as u64
    };
    let total: u64 = staged.iter().map(|i| i.len() as u64).sum::<u64>() + stdin_len as u64 * stdin_uses;
    if total > INPUT_CAP {
        return None;
    }
    ctx.charge_work(total.max(1)).ok()?;
    // The run tuple lives on the stack for the calls' duration: it is 36 bytes of shared memory the
    // family reads during each call, so no heap block is allocated (or freed) per command.
    let mut tuple = [0u32; 9];
    tuple[0] = LAYOUT;
    tuple[1] = kapi::FAMILY_RE as u32;
    tuple[2] = args.len() as u32;
    tuple[3] = words.as_slice().as_ptr() as u32;
    tuple[4] = (args.len() * 8) as u32;
    // The family's output (`k.out`) belongs to this command: install the sink for the calls below.
    crate::mem::karena::set_out_sink(ctx as *mut CmdCtx<'_> as usize);
    let (mut matched, mut failed) = (false, false);
    let n_calls = if operands.is_empty() { 1 } else { operands.len() };
    for n in 0..n_calls {
        let from_stdin = operands.is_empty()
            || operands.get(n).map_or(false, |&oi| operand_is_stdin(oi));
        let (input_ptr, input_len) = if from_stdin {
            (stdin_ptr, stdin_len)
        } else {
            let input = staged.get(n).expect("staged operand bytes");
            (input.as_slice().as_ptr() as u32, input.len() as u32)
        };
        tuple[5] = input_ptr;
        tuple[6] = input_len;
        // With several file operands the family runs once per file and cannot know which name this
        // call's input carries: name it (words 7/8), or leave both zero for argv-derived naming.
        let (name_ptr, name_len) = if !from_stdin && operands.len() > 1 {
            let oi = operands.get(n).copied().expect("operand of this call");
            let operand = args.get(oi as usize).expect("operand index from scan_operands");
            (operand.as_slice().as_ptr() as u32, operand.len() as u32)
        } else {
            (0, 0)
        };
        tuple[7] = name_ptr;
        tuple[8] = name_len;
        RUNS.fetch_add(1, Ordering::Relaxed);
        let status = crate::mem::call_family(idx, tuple.as_ptr() as i32, 0, 0);
        match status {
            0 => matched = true,
            2 => failed = true,
            _ => {}
        }
    }
    crate::mem::karena::set_out_sink(0);
    if consume_stdin || operands.is_empty() {
        ctx.stdin().clear();
    }
    let code = if failed {
        2
    } else if matched {
        0
    } else {
        1
    };
    Some(Ok(CmdPoll::Done(code)))
}

/// The file operands of a grep command line (the pattern operand excluded), by a small scan that
/// mirrors what the family itself parses: clusters and glued or separate option arguments, `--` to
/// end the options, `-e` naming the pattern. A pattern file (`-f`/`--file`) declines: the family
/// does not read one. The result holds each operand's index into `args` (never a copy of its bytes:
/// the argument blocks are already in shared memory), plus whether any operand is `-`.
fn scan_operands(args: &[KBytes], b: &crate::mem::Budget) -> Option<(KVec<u32>, bool)> {
    let mut operands = KVec::new_in(b);
    let (mut ended, mut pattern_named, mut pattern_seen, mut consume_stdin) = (false, false, false, false);
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_slice();
        if !ended && arg == b"--" {
            ended = true;
            i += 1;
            continue;
        }
        if !ended && arg.len() > 1 && arg[0] == b'-' && arg != b"-" {
            if arg == b"-f" || arg == b"--file" || arg.starts_with(b"-f") || arg.starts_with(b"--file=") {
                return None;
            }
            if arg == b"-e" || arg == b"--regexp" {
                pattern_named = true;
                i += 2;
                continue;
            }
            if arg == b"-m" || arg == b"--max-count" {
                i += 2;
                continue;
            }
            if arg.len() > 2 && arg[0] == b'-' && arg[1] == b'e' {
                pattern_named = true;
            }
            i += 1;
            continue;
        }
        if !pattern_named && !pattern_seen {
            pattern_seen = true;
            i += 1;
            continue;
        }
        if arg == b"-" {
            consume_stdin = true;
        }
        if operands.try_push(i as u32).is_err() {
            return None;
        }
        i += 1;
    }
    Some((operands, consume_stdin))
}

/// The whole content of `path` (resolved against the command's cwd), or `None` when the VFS cannot
/// stage it whole, which declines the command to the monolith (its own error, its own diagnostic).
fn read_whole(ctx: &mut CmdCtx<'_>, path: &[u8]) -> Option<KBytes> {
    let resolved = resolve(ctx.live_budget(), ctx.cwd(), path);
    let info = match ctx.vfs().op(Op::Stat(&resolved)) {
        Ok(Ok_::Info(stat)) if stat.kind == crate::fs::Kind::File => stat,
        _ => return None,
    };
    if info.size > INPUT_CAP {
        return None;
    }
    let b = ctx.live_budget().clone();
    let mut data = KBytes::new_in(&b);
    // The stat already named the whole size: one exact allocation instead of doubling growth in
    // the read loop below.
    if data.try_reserve_exact(usize::try_from(info.size).ok()?).is_err() {
        return None;
    }
    let mut offset = 0u64;
    while offset < info.size {
        let want = ((info.size - offset).min(READ_CHUNK as u64)) as u32;
        match ctx.vfs().op(Op::ReadFile { path: &resolved, offset, len: want }) {
            Ok(Ok_::Data(chunk)) if !chunk.is_empty() => {
                offset += chunk.len() as u64;
                data.try_extend_from_slice(chunk.as_slice()).ok()?;
            }
            _ => return None,
        }
    }
    Some(data)
}

/// `path` made absolute against `cwd` and normalized (`.` and `..` folded): the root for an
/// absolute path, the cwd for a relative one. Splitting on `/` after the join folds the separators
/// the join itself adds, so `cwd/operand` needs no special case.
fn resolve(b: &crate::mem::Budget, cwd: &[u8], path: &[u8]) -> KBytes {
    let mut joined = KBytes::new_in(b);
    let joined_cap = if path.starts_with(b"/") { path.len() } else { cwd.len() + 1 + path.len() };
    let _ = joined.try_reserve(joined_cap);
    if !path.starts_with(b"/") {
        let _ = joined.try_extend_from_slice(cwd);
        if !cwd.ends_with(b"/") {
            let _ = joined.try_push(b'/');
        }
    }
    let _ = joined.try_extend_from_slice(path);
    // Normalize straight into `out`, remembering each kept segment's length (leading `/` included)
    // so `..` truncates the last one: no per-segment allocation and no second join pass.
    let mut out = KBytes::new_in(b);
    let _ = out.try_reserve(joined.len());
    let mut segs: KVec<u32> = KVec::new_in(b);
    for seg in joined.as_slice().split(|&c| c == b'/') {
        if seg.is_empty() || seg == b"." {
            continue;
        }
        if seg == b".." {
            if let Some(len) = segs.pop() {
                out.truncate(out.len().saturating_sub(len as usize));
            }
            continue;
        }
        let at = out.len();
        let _ = out.try_push(b'/');
        if out.try_extend_from_slice(seg).is_err() || segs.try_push((out.len() - at) as u32).is_err() {
            return KBytes::new_in(b);
        }
    }
    if out.is_empty() {
        let _ = out.try_push(b'/');
    }
    out
}
