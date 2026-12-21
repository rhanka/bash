# Lot SZ-BC2 — Bytecode after command parity

**Decision of 18 December 2026.** Finish the 82 default commands and opt-in `curl` first.
Then shrink the shell, followed by measured trials on command evaluators. Keep just-bash
3.6.0 as the behaviour authority. This order replaces the command pause in [SZ §10](SZ.md).
The VM format and slice budgets below are proposals. There is no implementation verdict.

Start with shell control flow and words. They account for much of the largest module and
provide the dispatch loop that later trials can reuse. Keep byte scanning and data formats
in Rust. A second language earns a place in the loop only by removing more code than its
compiler, operations and adapters add. The half-size target remains **unproven**.

## 1. Measured starting point

Local release (L), `a3c745b509e9`, Node 22.22.1, Rust 1.96.0, Binaryen 132. The generated
registry has **79** standard names. `jq`, `yq` and `tar` are absent and `curl` has no registered
entry. `cmd/mod.rs` gates `jq_core` on tests and `kernel/build.rs` gates `y_*` until registration.
The size decisions in `git show --stat fcc2e4115f` cover curl and jq. They change
only Track files. Check registration separately with
`git grep -nE 'name: "(jq|yq|tar|curl)"|kind: CommandKind::Network' -- kernel/src/cmd`.
Repeat the inventory on the first parity-complete main, denoted **B**. Measure all four once linked.

| Browser accounting, bytes | Raw | Node gzip-9 | Current cap | SZ §2 goal |
|---|---:|---:|---:|---:|
| Eager JS | 60,278 | 23,222 | 29,645 | 20,000 |
| Lazy JS | 23,924 | 9,517 | 9,786 | 9,000 |
| JS graph | 84,202 | 32,739 | 39,431 | 29,000 |
| Loader core | 1,898,292 | 769,845 | 798,423 | 67,500 |
| Shipped graph, JS + core | 1,982,494 | 802,584 | — | — |
| `P_cold`, eager + core | 1,958,570 | 793,067 | 828,068 | 87,500 |
| Gate `P_total` | 1,982,494 | 882,084 | 917,354 | 176,000 |

The core alone is 2.18× the 353,000 B reference browser package. Shipped files sum to
2.27×. The gate also carries 74,500 B for 13 unbuilt families and the 5,000 B reserve,
giving 2.50×. The commands already live in the monolith. Those allowances are bookkeeping,
never bytes saved by moving code. The current projection reads `fail`, report-only before G2.
Closing the shipped gap takes 626,584 B today. The gate needs 706,084 B total and
705,567 B cold. Even a 171,000 B shell saving (SZ-BC Z1) leaves 535,084 B on the total gate.

### 1.1 Where the bytes are

Each body is charged once to its outer demangled Rust path, including qualified methods.
Columns are bytes. **Named** is the size judge's pre-optimization build (3,350,899 B with
custom sections). **Optimized** uses loader body lengths matched by index to a names-kept
twin. **Isolated** compresses that group's loader bodies in file order. It loses cross-group
compression and excludes data and framing. Never add this column or claim it as a saving.

| Module | Named | Optimized | Isolated gzip-9 |
|---|---:|---:|---:|
| `fiber` | 736,768 | 659,546 | 268,874 |
| `cmd` | 736,203 | 655,045 | 271,042 |
| Other paths, exports and anonymous bodies | 133,644 | 112,403 | 41,811 |
| `mem` | 126,844 | 92,015 | 24,069 |
| `regex` | 45,288 | 39,671 | 17,206 |
| `fs` | 39,959 | 35,210 | 14,838 |
| `format` | 39,558 | 33,860 | 14,790 |
| `glob` | 37,619 | 33,533 | 14,208 |
| `glue` | 34,612 | 30,878 | 13,214 |
| `num` | 24,282 | 21,013 | 9,743 |
| `shell` | 6,422 | 5,562 | 2,639 |
| `util` | 10,393 | 4,789 | 1,927 |
| `inflate` | 5,277 | 4,788 | 2,473 |
| `hash` | 4,954 | 4,023 | 1,708 |
| `base64` | 3,188 | 2,648 | 1,312 |
| `limits` | 701 | 557 | 389 |
| **Function bodies** | **1,985,712** | **1,735,541** | — |

All 3,869 named twin bodies match the loader in index and length. The 58 anonymous
bodies stay together in Other. Names and addresses can change across builds, so this is
attribution by symbol, without a claim of binary identity or exclusive reachability.
Of the remaining 162,751 loader bytes, 146,860 are the data section including its header.
Keep literal pools, error text, tables and section overhead in every whole-file comparison.

| Nested areas, overlapping their parents | Named | Optimized | Decision |
|---|---:|---:|---|
| `fiber::vm` | 364,495 | 328,310 | Replace explicit control and continuation code first |
| `fiber::{expand,param,arith,array,brace,split}` | 114,452 | 103,470 | Emit word operations |
| `fiber::syntax` | 109,795 | 97,403 | Emit directly, share analysis |
| `mem::{map,vec}` | 103,995 | 74,084 | Measure fewer typed callers |
| `cmd_rg` + `parts::rg_*` | 73,265 | 66,992 | Keep native walking and matching |
| `cmd_awk` | 73,442 | 64,017 | First evaluator trial, 37,050 optimized in `core::eval` |
| `cmd_sed` + `sed_core` | 58,179 | 52,295 | Only 13,807 optimized in `sed_core::exec` |
| `fiber::vm::compgen` | 43,378 | 38,765 | Reuse shell lookup and option tables |
| `cmd::support` | 41,495 | 36,755 | Keep one copy of input, flags and line helpers |
| `cmd_find` / `cmd_grep` | 29,702 / 27,010 | 26,672 / 24,356 | Keep traversal and search kernels |

`fiber` and `cmd` cover 75.7% of optimized bodies. The largest named functions are
`step_one_frame` (38,579), `try_shell_builtin` (22,312), `eval_arith_core` (20,649)
and `run_frames` (17,776). The 328,310 B of VM code includes builtins and I/O that must
survive the switch. A new opcode removes bytes only when the old path leaves the build.

### 1.2 Reproduce the inventory

Run at the clone root with the shared `dist/target` and `tmp/size-target` links installed.
Set `LANE` to the worktree path. This local size run uses one tree for a snapshot.
CI compares separate base and PR builds.

```sh
export SENTROPIC_TOOLS_DIR=/home/antoinefa/src/bash/tmp/tools
export TMPDIR="$LANE/tmp" npm_config_cache="$LANE/tmp/npmcache"
export CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
while pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; do sleep 20; done
nice -n 19 node tools/build.mjs
gzip -9c dist/js/kernel/kernel.core.wasm | wc -c
node --input-type=module -e 'import {COMMAND_NAMES as c} from "./dist/js/kernel/commands.js"; console.log(c.length,c)'
while pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; do sleep 20; done
nice -n 19 node tools/size-gate.mjs --base-root . --pr-root .
while pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; do sleep 20; done
nice -n 19 node --input-type=module - <<'NODE'
import {components,run,toolBin} from './tools/lib.mjs'
run(toolBin('wasm-tools'),['strip','tmp/size-named/kernel.core.wasm','-o','tmp/symbols.wasm'])
run(toolBin('binaryen'),[...components().kernel.wasmOpt.args,'-g','tmp/symbols.wasm','-o','tmp/twin.wasm'])
NODE
```

GNU gzip 1.14 gives **770,115 B** for the loader. Use Node's per-file `measureFile` for
the budget. Keep the loader distinct from `dist/kernel.core.wasm` before unbundling.
The judge reports R1 48/49, R3 44/61, **R4 3,593/3,599** including tests, R5 0/6,
R6 21/21 and R10 230/266. The default build links no `fiber::sh2` body.

```sh
node --input-type=module - <<'NODE'
import {readFileSync as read} from 'node:fs'
import {gzipSync} from 'node:zlib'
import {parseWasm} from './tools/wasm-sections.mjs'
const s = read('dist/js/kernel/kernel.core.wasm')
const [N,T,S] = [read('tmp/size-named/kernel.core.wasm'),read('tmp/twin.wasm'),s].map(parseWasm)
const by = f => f.name.match(/^<?sentropic_bash_kernel::(\w+)/)?.[1] ?? 'other'
const a = T.functions, z = S.functions
if (a.length !== z.length || a.some((f,i) => f.index !== z[i].index ||
    (f.rawName && f.bodySize !== z[i].bodySize))) throw Error('unmatched twin')
const sum = fs => fs.reduce((t,f) => t+f.bodySize,0)
function show(id, keep) {
  const rows = z.filter((_,i) => keep(a[i]))
  const bodies = Buffer.concat(rows.map(f => s.subarray(f.bodyStart,f.bodyEnd)))
  console.log(id, sum(N.functions.filter(keep)), bodies.length, bodies.length && gzipSync(bodies,{level:9}).length)
}
for (const w of [N,T,S]) console.log(w.fileSize,w.functions.length,sum(w.functions),w.sections)
console.log('named',a.filter(f=>f.rawName).length)
for (const id of new Set(a.map(by))) show(id, f => by(f) === id)
for (const path of ['fiber::vm','fiber::syntax','fiber::vm::compgen',
 'fiber::(?:expand|param|arith|array|brace|split)','cmd::cmd_awk','cmd::cmd_awk::core::eval',
 'cmd::(?:cmd_sed|sed_core)','cmd::sed_core::exec','cmd::(?:cmd_rg|parts::rg_\\w+)',
 'cmd::support','cmd::cmd_find','cmd::cmd_grep','mem::map','mem::vec','fiber::sh2']) {
  const re = new RegExp('^<?sentropic_bash_kernel::'+path+'::')
  show(path, f => re.test(f.name))
}
for (const w of [N,T]) console.log(w.functions.sort((x,y)=>y.bodySize-x.bodySize).slice(0,15).map(f=>[f.name,f.bodySize]))
NODE
```

## 2. Evidence to carry forward

Inspect `git diff 34531ea91d..0ffed7a6b4 -- BRANCH.md kernel/src/fiber{.rs,/sh2.rs,/syntax.rs}`
for PR #95. Its emitter patches absolute branches in a byte stream, and `Vm::run` can
stop between instructions. But `exec_inner` drops the VM, `capture` recurses, `OP_PIPE0`
does nothing, input redirect is ignored, `for` duplicates its body and an `elif` exit
can jump to zero. The retention flag in `Fiber::spawn` never selects it for real scripts.

Use [SZ-BC §§2.2–2.4](SZ-BC.md) for the unit correction. The quoted **25,100 B** is
an optimistic **raw** extrapolation from partial arms credited with whole functions.
**101,000 B** is SZ's new interpreter raw allocation. At the historical 0.41 assumption
they correspond to about 10,300 and 41,410 B gzip. Neither measures today's shell.
The pre-rework B build added 8,931 B gzip beside the old VM. It measured retention only.

Build on the feature-gated `kernel/src/fiber/sh2.rs` and `proto/bc/` now on main (BC-0/1).
Keep their preflight regressions. `git show e825185700:proto/bc/reports/bc-4a.md` describes
a separate resumable prototype. Reuse its tested pieces after calibration. Its selector
still rejects execution, and long substitutions, arena marks and the real driver need work.

### 2.1 Local controls on the same release

The old retention check KR exceeded 1% (6,381 B vs 5,623.67 B, SZ-BC §7.2).
Rerunning the first-party measurement from `7044f114bc` here gives `K0u` 769,779 B
without retention and `K0r` 776,685 B with 3,015 roots. **6,906 B ≤ 7,698.45 B**.
The absolute overhead grew along with the denominator. The identity and case pins held,
with 40 A cases on each of the default and two uncut modules (120/120 runs).
This local observation leaves the historical stop and the CI verdict unchanged.

Run once in a fresh clone after §1.2, with the spike commit available.

```bash
d=tmp/kr
mkdir -p "$d"
git archive 7044f114bc proto/bc/tools/{retention-control,reduce,wasm-body,wasm-write}.mjs \
  proto/bc/corpus/eligible-a.json | tar -x -C "$d"
for f in dist tools proto/bc/corpus/hand proto/bc/tools/{run,case}.mjs; do ln -s "$PWD/$f" "$d/$f"; done
while pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; do sleep 20; done
nice -n 19 node "$d/proto/bc/tools/retention-control.mjs" --named "$PWD/tmp/size-named/kernel.core.wasm"
node proto/bc/tools/run.mjs replay cur
node --input-type=module - <<'NODE'
import {frozen,tally} from './proto/bc/tools/frozen.mjs'
const r = await frozen()
console.log(r.ids.length,tally(r.results),r.missing,r.results.filter(x=>x.status!=='pass'))
NODE
```

The hand corpus reproduced 242/242 current expectations twice. The independent frozen
comparison found all 120 ids, **93 exact, 25 differing, 2 engine-defect snapshots**
(`l5/70-div-readonly-root` and `l5/73-div-eval-depth`). These are distinct comparisons.
Freeze the per-id and per-step results on B, including suite-local exclusions in
`test/parity/l5.test.mjs` and direct assertions for the divergent behaviours. Classify
every difference against `DIVERGENCES.md` and the snapshot before selecting a stage.
Retire stale exclusions separately. Do not rewrite expectations to bless the new engine.

## 3. Execution contract

### 3.1 One interpreter in the shipped build

Keep `Fiber` as the owner and `run(fuel)`, `resume(epoch, outcome)` and the WIT contract
unchanged. Replace the path `prepare → Ast::parse → start_vm → run_frames` in steps.
Compile one source unit into chunks, retaining offsets for diagnostics, function
printing, aliases, trace, coverage and `analyzeSites`. Before executing any chunk, finish
the syntax checks that `prepare` performs on the whole unit. A late parse error must
leave no earlier write. Keep the experiment's statement-boundary rejection only in
partial builds. Apply the same compiler to `eval`, `source`, traps and child scripts.

- Use C0's one-byte opcode and checked little-endian u32 operands initially. Keep
  constants as spans in immutable source or one pool. Patch labels to chunk-local
  instruction offsets. Emit one loop body, an iterator cursor and a backward branch.
  Preserve empty quoted arguments, fragment boundaries and flags through field splitting.
- The private emitter owns all writes. Check opcode, arity, operand extent, pool spans,
  domain, branch boundaries, stack heights at joins and return targets before use.
  Validate internal chunks as they close, including back edges. Reject invalid state
  through the existing error boundary. Malformed user input gets a normal diagnostic.
  No external bytecode, new imports, capability, runtime dependency or public selector.
- A frame stores chunk id, PC, value base, return destination, scope/FD undo marks and
  any in-progress cursor. Use checked indices into existing `mem` containers. Borrow
  immutable values by id. Promote escaping function chunks, variables and captured
  output before reclaiming command, iteration or record storage. No Rust recursion,
  pointer casts or unmetered allocation. Unsafe remains confined to `mem` and `glue`.
- Branches inspect shell exit status. A command pushes a continuation before dispatch.
  A substitution saves scope, captures stdout and trims trailing newlines on return.
  Pipelines run sequentially with isolated state and buffered `KChunks`. Apply redirects
  left to right, restoring leases and offsets on unwind. Preserve shared sinks, pipeline
  status, conditional `errexit`, trap order and loop jumps across calls.
- Route registered commands through `CommandSpec::start` and `CmdFrame::resume` with
  `CmdCtx`. `Done` commits status once, `Yield` preserves the frame, `Host` parks the
  request and `Request` parks the parent for nested argv with `Forward` or `Empty` stdin.
  Restore it with one `CommandExit`. Keep lookup, custom overrides, PATH, timeouts,
  grants, VFS and opt-in networking on their existing paths. Never reparse expanded argv.

Use these transitions as the first emitter and decoder tests. The names describe
operations, with numeric assignments private to the build.

| Operation | Inputs and result | Cursor on suspension |
|---|---|---|
| Literal or variable | Source span or name id, append to current field retaining quote mode | Byte offset within fragment |
| End word | Split eligible spans, glob as configured, append zero or more argv entries | Field and match indexes |
| Branch on status | Checked instruction target, preserve last status | Same PC until the test is charged |
| Iterate | List slot and exit target, assign next element or jump | Next unconsumed element |
| Redirect | FD and target slot, push undo record before mutation | Resolution, open or install phase |
| Invoke | Argv base and count, return one status | Started command id and reply slot |
| Evaluate child | Chunk id and destination, save parent and enter child | Child frame and output position |
| Return | Deliver status or captured value after bounded cleanup | Remaining cleanup marks |

### 3.2 Bounded progress and restart

Use SZ-BC §4.5 for the experiment. Keep fuel distinct from cumulative work on the fiber.
A quantum spends at most 16 ticks. One dispatch plus at most fifteen 256-byte blocks
bounds bulk work. Compilation advances at most eight tokens and 2 KiB per quantum.
Keep quote, UTF-16 position, pending here-doc, patch and lexer cursors on explicit stacks.
Preflight, normalization, validation, long tokens and unwind also yield. Check syntax
caps in `fiber/syntax.rs` and profile limits in `limits.rs`, including nested depths.
Replace C0's fixed source and work caps. Preserve `prepare` checks for source bytes,
UTF-16 units, normalization and the 1,000,000-unit parser ceiling on L.

1. Before work check remaining hard budget and slice credit. For the study reserve
   16 ticks per quantum, commit actual work once and set the slice end to entry work
   plus `16 × fuel` with saturation. Overflow of a hard counter is a limit. Zero credit
   yields without effects. `more` saves progress at the same PC, `next` advances it.
2. A host quantum saves phase, destination and fresh epoch, charges one tick, leaves
   the PC in place and applies no counted effect. The study repeats the pending request
   per SZ-BC §4.5. Production preserves `Fiber::advance_slice` on B. On L another `run`
   while pending returns `OutOfFuel` and leaves the epoch valid. Check epoch and reply
   kind before mutation. A new quantum consumes the reply once. Resume cannot refresh
   fuel. Park chained requests on exhaustion. Never redo a write or command start.
3. Test output, string, allocation, command and iteration limits before effects. On refusal
   use `end_fail`, preserving prior output, limit name, status and exit 126 for hard limits.
   Follow `Fiber::finish` for early termination versus normal scope unwind, including
   the initial environment overlay and final coverage ordering. Release `CmdFrame`
   buffers once, sweep process FDs and invalidate replies on cancellation, error or drop.
4. Existing Rust polls enter only with credit, precheck each `charge_work` and stop at
   the first positive `should_yield`. Instrument the one crossing step `s_last` per run.
   Bound study work by `16 × fuel + s_last`, with zero extra for new handlers. Verify native
   work independently by SZ-BC §4.5 on 64 KiB and 16 MiB shapes for **every** registered
   command. Replace the historical 14-name calibration list. Split unbounded steps before
   shipping. No automatic Q12 exception or limit-profile change. Preserve B's observable
   hard-limit boundaries in production, including the last 1–15 units, using exact
   precharges where conservative reservation would reject legal work.

## 4. Checks on each slice

Each implementation row in §§6–7 is one reviewable change or an explicit series of independent changes.
The cap is additions **plus** deletions across code, fixtures, tests and documentation.
Use `git diff --numstat BASE...HEAD`. Maximum 1,000 per PR, 150 per commit. Split on the
listed seams before work exceeds a cap. Repeat gates on the actual merge base. Each report
gives SHAs, tool pins, case ids, feature set, module hashes, deltas, CI links and stop reason.

### 4.1 Size and correctness

- **Default.** Build both releases on one runner. Run the base's `tools/size-gate.mjs`
  with `--base-root BASE --pr-root PR`. Require zero growth in Node gzip-9 per shipped
  leaf, cold and total, even inside remaining caps. Require no growth in named body sum
  or any counted rule for the default core. During experiments require byte-identical
  default loader and JS. Check a second clean CI build for reproducibility.
- **Candidate.** Compile the named feature twin too. Report the §1 map, all section
  changes, top 15 functions, bytes per non-test line and a review note above 14 B/line.
  Apply SZ R1–R13. No new flagged VM function, no new R4 site including tests, no count
  above the base ceilings. Prefer `Result` and `Option` even in tests. Use a single
  sorted command registry, packed strings and existing flag parsing. Keep values above
  16 B by reference or id and stack frames within 2 KiB. Measure release files with
  all needed imports, literals and tables. Exclude test dispatch and instrumentation.
- **Equivalence.** Run release tests of changed Rust modules and the affected Node
  parity suites. Exercise both engines on our cumulative cases at fuel 1, 7, 4,096
  and unbounded. Compare status, diagnostics, byte streams, env, cwd, VFS diff, host
  calls and observable trace order. Check tick invariance across slicings within the
  candidate. Exercise cancellation, stale and duplicate replies, fuel zero, every limit
  at N−1, N and N+1, huge tokens, empty fields and malformed chunks. Include EVOL D4.
- **Authority.** Use test cases and black-box snapshots only. Record new behaviours
  via `node tools/parity-record.mjs --adapter "$ADAPTER" --cases "$CASES" --out "$CASES"`
  with the pinned 3.6.0 adapter and new case directory. Preserve B's exclusions by id
  and justification. A new unexplained mismatch blocks progress. Partial studies must
  reject out-of-stage statements before effects with status 2 and `sh2: unsupported`.
  Require full parity CI, fuzz and adversarial replay before each default switch.
  Include `node --test --test-concurrency=1 test/l1b-kernel.test.mjs test/l2-limits.test.mjs test/l2-slices.test.mjs`.
  Extend the direct epoch test with `run → host-call → run → out-of-fuel → resume → done`
  on one custom command. Test the same boundary at a chained request and on cancel.

### 4.2 Speed

The reported startup advantage of about 5× is unverified on L. Preserve SZ §8.3 in
CI on **every** default build and each runnable replacement on its supported rows.
Divide the candidate end-to-end median by just-bash 3.6.0 on the same runner. Require
both ceilings below, plus the base regression check. No timing of a stub, mixed path,
wrong output or silently skipped workload. Pin the selected engine with a test probe.

| Row | Workload | Ratio at most | Absolute at most |
|---|---|---:|---:|
| M1 | Fresh import, constructor and first `echo hi` | 0.21 | 25 ms |
| M2 | Warm `new Bash()`, repeat with two families once available | 0.54 | 0.20 ms |
| M3a | Reused shell, `echo hi` | 0.20 | 0.070 ms |
| M3b | 1,000 loops, F and W separately | 0.20 | 1.5 ms |
| M5 | Median RSS after first exec less median empty ESM RSS | 0.28 | 10,000,000 B |
| M4 | `grep -c`, `sed`, `awk`, `sort` on 10,000 lines respectively | 0.18 / 0.11 / 0.13 / 0.43 | 2 / 8 / 8 / 4 ms |

F uses a literal `for` list of 1,000 words with body `true`. W uses `i=0` and a `while`
loop with `[[ $i != 1000 ]]` and `i=$((i+1))`, from D on the study build. Run both on
B. Keep M1c at 3 ms and 0.50 × max(reference, 6 ms), browser probes and existing
workload and linearity checks. Run M4 on the real commands now that they ship.

At L, `bench/workloads.mjs` and `bench/run.mjs` lack the M3b and M5 gates.
Land the missing judges first. Preserve the pinned M1/M2/M3a method. Interleave
engines in separate processes on one CI job. Use 30 fresh processes per seed for
cold and RSS, three seeds, 20 warm-ups and at least 1,000 samples over at least 2 s
for warm microbenchmarks. Require finite base median and p95. Bound median increase
by max(10% of base, floor) using `bench/speed-gate.mjs` floors of 0.5 ms, 0.02 ms
for sub-ms metrics and 1,000,000 B for memory. Require reference in [0.60, 1.25]
times its runner record. Freeze missing records on CI before enforcement. Missing
required rows block release. Retry void runs up to three times per SZ §8.3. Pin any
existing breach to its first reading plus the floor and close it before switching.

For the study add SZ-BC §§5.6–5.7 and 6.3 exactly, including equal export counts,
I/O and host requests, rotated rounds and median of three CI jobs. Gate V1–V2 on
kernel-only M3a and M3b ≤1.00× current on the same commit. Require V3 slopes L1–L4
≤1.10, V4 grep ≤1.05, V5 start, construction and RSS ≤1.00 on matched pruning,
V6 heap and uncharged gap controls, and V9 end-to-end. Repeat on the complete
replacement at switch. A preliminary stop and an open row confer no release pass.

## 5. Paying back parity raises

At L the 65 distinct entries in `size-budget.json` are all consumed. Count each once.

```sh
node - <<'NODE'
const b = require('./size-budget.json')
console.log(b.raise.length,b.raiseHistory.length,new Set(b.raiseHistory).size,
  b.raise.every((r,i)=>r.decision===b.raiseHistory[i]))
for(const {id,cap} of b.nodes){
  const rows=b.raise.filter(r=>r.node===id)
  const amount=rows.reduce((n,r)=>n+r.bytes,0)
  if(rows.length) console.log(id,rows.length,cap,amount,cap-amount,rows.at(-1))
}
NODE
```

| Leaf | Entries | Raised B | Unused cap B | Cap less raises B | Further measured cut needed B |
|---|---:|---:|---:|---:|---:|
| Core | 41 | 376,576 | 28,578 | 421,847 | 347,998 |
| Eager | 23 | 7,168 | 6,423 | 22,477 | 745 |
| Lazy | 1 | 256 | 269 | 9,530 | 0 |

1. Freeze this ledger again at B with every decision, leaf, bytes, cap `C0` and
   measured gzip `G0`. Reconcile ids against `raiseHistory`. Preserve both arrays.
   The proposed repayment target subtracts all consumed raises including those
   before the final parity wave. It does not reconstruct a historical file size.
2. Lower unused caps to reproducible CI values first. Then ratchet each smaller
   leaf in the saving PR, even where the judge only reports a missed ratchet.
   For total raises `H` retire `min(H, C0 − current cap)`, newest entry first on
   that leaf, carrying any partial balance by id. At L the first core entry to
   retire is `01MA3E3TAY29TG4HZV9PKA8V20` (256 B). Publish `G0 − current gzip`
   separately. Releasing headroom saves zero file bytes.
3. Recompute `js-graph = eager + lazy`, `p-cold = eager + core` and
   `p-total = js-graph + core + families + reserve`. Count no parent credit.
   After exactly 384,000 B of cap repayment at L those three caps would be
   32,007, 444,324 and 533,354 B. Keep raw identities, family allowances and
   reserve intact. Never transfer debt between leaves or reuse a consumed id.
4. No planned raise. A real exception requires a new base owner decision for
   that node and exact bytes recorded in Track, measured growth and matching cap, `raise` and
   `raiseHistory` updates together under `checkRaise`. Add the liability to
   the ledger. An approved raise also increases the reference cap for that leaf by
   the same bytes, keeping its repayment target fixed. Remeasure on a new base.

## 6. Shell migration

### 6.1 Establish B and decide feasibility

Merge the parity lots first. The entry check is **82 default names plus separately
enabled curl**, the reference name diff, command suites, browser graph, sandbox and
documented divergences. Test curl denied and granted with a deterministic fixture.
Reconcile the generated registry with the older 69-name allocation list. Publish
the missing mappings without treating the allocated shares as measured. Keep the
protected judges on main separate from experimental features on `spike/sz-bc`.

| Order | Lines | Deliverable and release condition in addition to §4 |
|---|---:|---|
| B0 | 450 | Pin parity SHA, registry, toolchain, snapshots, divergence ids and §1 inventory. Freeze §5 ledger and lower verified slack. Zero product change |
| B1 | 700 | Add M3b F/W and M5 probes and oracle tests to `bench/`. Test invalid results, zero work, denominator and RSS controls. Default unchanged |
| B2 | 700 | Complete M4 and wire required rows into CI. Test omitted metric, wrong engine, breach and void. Record same-runner baselines |
| B3 | 250 | Owner review per SZ §8.1, freeze records and judges in base before any candidate. Require §4.2 on B or record and isolate repairs |

Keep revision 8 of [SZ-BC §§5–7](SZ-BC.md) for the study. The main-branch
`proto/bc/reports/thresholds.json` still describes revision 7. Before spending,
the conductor records the KR stop, restart decision, Q5/Q7 scope and reviewed
thresholds. Preserve previous results. Reuse BC-0/1. Import BC-2a and BC-2b
separately (593 and 684 lines reported). Check signed immediates, duplicate names,
cut ids above 255 and actual fuel. Count authored commits by `git show --numstat`
as well as the PR diff. Both counts must fit. Keep the original revision 8 ceilings
for new work (8,250 lines through BC-10 and another 1,850 for P).

The following rows refine that sequence. Each id within a row is a separate slice
with its own line ceiling in order. Apply default identity and §4 throughout. Recheck
all earlier stages at each checkpoint. Rerun when the pinned base changes.

| SZ-BC id | Lines | Seam and condition to proceed |
|---|---:|---|
| 2r / 2f / 2c | 300 / 450 / 400 | Pair uncut controls on 40 pinned cases, repair runner and closure, then calibrate current VM only. Require KR then KA |
| 4a input, two parts | 900 / 900 | After KA only, separate the `e825185700` compiler cursors from driver state. Retain the original 1,583-line cost. Check both feature configurations at each cut |
| 4d / 4r / 4b | 450 / 600 / 750 | Select real `echo` and suspended mounted `cat` through facade, bound preflight and long words, then connect command polls, variables and `grep`. Prove §3.2 across the pinned registry |
| 5a | 650 | A lists, conditionals, runtime loops, scalar words, pipes and positionals. Verify patched `elif`, splitting and pipe stdin. KS |
| 5 | 600 | B substitutions, redirects, defaults, add/subtract, equality and echo flags. Close SZ-BC §4.7 N1–N13 in scope. Repeat KS and check B-stage growth |
| 3 / 3h | 450 / 500 | Pin timing and heap judges separately. KB on V1 and V2 F, then paired allocator controls and live-limit bisection on MEM1–3 |
| 6a / 6 | 750 / 750 | C redirects on compounds, here-docs and nesting, then functions, groups, subshells, case and loop jumps. KC and fit tag |
| 7a / 7b | 600 / 600 | Split D behind `sh2-d` into arithmetic, then tests and parameter operators. Test short circuit, zero division and missing names. Check all fit hashes |
| 10 | 400 | Freeze after decision on optional P (§7.3). Run three jobs, fresh seed and SZ-BC §6 verdict separately per complete track |

For each stage n, measure current `C[n]`, replacement with all new code `N[n]`
and reachability-trimmed `N*[n]`. Instrument and union coverage on eligible cases
at all four fuels, three times each. Apply the SZ-BC §5.2 closure and pin limits. Verify
retained identities and multiplicities, validate and replay **after** optimization.
Use whole-file gzip of the first two, `c_n` and `n_n`. Report the third separately.
Never ship the reducer, retention table, probe or a module containing study cuts.

- KR requires `|K0r − K0u| ≤ 1% of K0`. At KA repeat KR and require each old
  increment ≥6,000 B, `c_full = gzip(K0r) > c_D` and `c_D − c_A ≥ 0.20 × (c_full − c_A)`.
  Take a stub deviation over 15% from 212,600 B to the owner for review of Z1.
- KS requires `n_A ≤ c_A` and `n_A < c_full − 171,000`. Require `n_A < n_B ≤ c_B`
  and `U_B > 171,000`. KB stops above 1.30 on either early kernel ratio. KC requires
  `n_C > n_B` and `U_C ≥ 171,000`. Use unrounded bounds from SZ-BC §7.3.
- Freeze all nine A–C files by SHA-256 before D. Rebuild and compare at freeze.
  Any mismatch voids the hold-out. Run 2,000 generated cases per stage, the
  SZ-BC §4.9 adversarial set including 10,000 byte strings and 2,000 fresh-seed scripts.
  Proceed to production only after owner disposition of a valid interpreter `go`.
  Require EV1–8, V1–6, V9, Z1 (confirmed or conservative `SAVE_pess ≥ 171,000`)
  and Z2 (growth ratio ≤0.25 and `c_A ≥ n_A`). Record stops under SZ-BC §7.4.

### 6.2 Replace the complete shell

Port accepted pieces in order behind a build-time switch, with the current engine
as the default until S9. Use the internal kernel option as in `test/kt.mjs` for
A/B tests. Compile a candidate with one entry path. A feature build that retains
the old VM for a helper must list the dependency and earns no saving. No runtime
fallback, published feature toggle or bulk merge of the spike.

For S0–S8 require identical shipped artefacts and §4 speed on default and eligible
candidate rows. Budget new interpreter code and data using SZ §2.2 as planning
limits of 26,000 raw B for front end, 30,000 for words and 45,000 for dispatch,
redirections and builtins. Track cumulative optimized bodies and attributed data
against each on every PR. Include surviving helpers and copied tables. Unassigned
bytes remain visible in the whole file. Review overruns against the actual switch
delta before adding scope. S9 uses the measured release delta as its byte gate.

Keep one owner for the driver. Maintain a list of direct users of `Vm.cur`,
`Program`, `Frame` and `FuncBody`. Compile shared services under both configurations,
select engine-specific representations with `cfg` at the module boundary and gate
legacy-only callers with their types. A source move counts both sides. A slice that
cannot fit stops at the previous tested seam for a split and a revised estimate.

| Slice | Max lines each | Boundary and proof |
|---|---:|---|
| S0 | 600 | Isolate `Fiber::prepare` and run/resume selection. Keep `Vm` fields for I/O, pipes, FD masks and replies available to existing services. Compare empty script, parse error, host epoch |
| S1a / S1b | 850 / 850 | Port checked encoding, patching and validator, then dispatch, poll adapter, work and cleanup. Force truncated operands, bad return, budget overflow and cancellation |
| S2a / S2b / S2c | 900 each | Port A, B, C control flow in order. Test pipeline errors, function redirections, nested substitution and branch exits. Carry the stage suites forward |
| S3a / S3b | 850 each | Port D arithmetic and conditions, then parameters. Add remaining operators and `=~` through existing regex. Check precedence and short-circuit effects |
| S4a / S4b / S4c | 900 each | Complete lexing and quoting, then compounds and here-docs, then source spans and diagnostics. Test NUL, surrogate handling and late failures before writes |
| S5a / S5b / S5c | 900 each | Complete arrays and attribute scopes, then IFS, braces and globbing, then command and process substitutions. Verify empty fields, glob limits and FD cleanup |
| S6a / S6b / S6c | 900 each | Finish shared FD scheduling, then nested argv, custom commands and timeout, then traps, `errexit` and scope restoration. Force a yield at each pending effect |
| S7a / S7b / S7c | 900 each | Port shell builtin dispatch, alias and function lifetime, then completion and history. Check declaration output, recursion and alias coverage order. Reuse native builtin services |
| S8a / S8b | 800 each | Feed `fiber/sites.rs` from the same compiler instead of `Ast::parse_analysis`. Compare `analyzeSites`, trace and coverage. Then remove last candidate-only AST references and prove full parity |
| S9 | 400 | Switch module selection once. Measure real new-only loader against same-commit old-only and PR base. Require ≥171,000 B net core gzip cut against both, named sum down, §4 all rows and §5 ratchet |
| S10[n] | 900 each | Remove disconnected old handlers, syntax and feature hooks by item, tests ported first. Require zero shipped growth, unchanged behaviour and no obsolete engine in the named map |

Before S9 inventory every grammar production, command and D4 path against a passing
candidate case. No remaining stage rejection. Check the named build for obsolete
`run_frames`, `step_one_frame` and AST parser roots. Large files require multiple
deletions. For example `wc -l kernel/src/fiber/{vm.rs,syntax/{parser,lexer,word}.rs}`
gives 4,743, 3,036, 2,102 and 1,983 lines at L. Disconnect at the module boundary,
then delete unreachable items in batches. Never claim the S9 saving again at S10.

## 7. Commands after the shell switch

### 7.1 Scope and cost test

Start with `awk`, then the common `jq`/`yq` query evaluator, then a small `sed`
trial. Rerank on B and after S9 by measured evaluator bodies, with native-only
helpers separated. At L the `awk` evaluator alone has 2.68 times the optimized
body bytes of `sed_core::exec`. The linked cost of the query engine is unknown.
A test-only build cannot rank it.

Share **one concrete dispatch loop**. Give each chunk a domain and each frame
a checked index into that invocation's own state. Share instruction decoding,
jumps, calls, return, iteration, yield and unwind. Limit each domain to its own
operations and the shared control subset. Validate the target domain on calls.
A shell field, awk scalar and JSON value keep their representations and coercions.
Avoid a generic interpreter per value type, boxing every field or a second decoder.
Reject a cross-domain operand before looking up a value or capability.

At the command boundary keep the native argument, stream and output frame.
In the candidate, park it when a script is ready and hand a chunk and result
slot to the fiber through a private poll outcome. A completed chunk wakes the
parked frame once with its value, signal or error. No recursive poll into the VM.
Never hold a `CmdCtx` borrow across a yield. Charge each operation once to the
exec and enforce the existing local iteration, depth and element limits as well.
Keep string growth, record acquisition and fan-out resumable by cursor. Release
record temporaries without freeing aggregates or queued output.

**Proposed admission rule per evaluator.** Carry all §4 gates. Every precursor
must leave the default binary unchanged. Test standalone new-only and native-only
variants from one SHA, differing only at this command. Charge the first consumer
all new shared machinery. Require a net **≥1,500 B** Node gzip reduction on the
complete loader and lower named body sum at the switch. This minimum is a proposed
return for taking on another evaluator, separate from SZ-BC's program denominator.
Apply §5 to the measured delta against main. Confirm that both query commands
share one evaluator on B. Replace it once and count its saving once. If they
diverge, split the experiment and require independent evidence for each.

In addition to M4, compare kernel time at 10,000 records and slope from 1,000
to 10,000 to the same-commit native path. Require both ≤1.10× and end-to-end
≤1.10× native on identical outputs, with SZ-BC §5.6 slope controls. Report the
ratio to just-bash for each, including JSON field selection, fan-out and YAML
round trip. Keep the B workloads pinned, including short invocations to expose
compile cost. No new reference cap is assumed for queries. Apply V6-style peak
and live-gap controls to long records and large result sets. Stop an uneconomic
trial and retain native execution. Reprice the next trial without the rejected code.

### 7.2 Independent trials

Start each trial from the last accepted default. Use one PR per id in the table.
A switch is conditional on the entire command surface. Keep the emitter private.
If a temporary lowering from AST to instructions duplicates storage, measure it
and replace it with direct emission before admission.

| Order | Max lines each | Seam and cases |
|---|---:|---|
| E0 | 500 | Pin native bytes, names, workloads, output and meter boundaries. Include `test/parity/l13*`, `l14a*` and `l15*`. Verify actual execution after registration |
| A1 | 700 | Add the private handoff with awk only. Feed `State::run_blocks`, `step_record` and `resume_record`. Test BEGIN, record and END yields |
| A2 / A3 | 850 each | Lower `Ctrl` rules, loops and jumps from `cmd/awk/eval.rs`, then `Task` expressions, field and array writes. Compare `pump_inner` and `eval_loop` on mutation, coercion and short circuit |
| A4 / A5 | 800 / 350 | Finish signals, functions, record ranges, `nextfile`, exit and iteration errors. Keep regex, fields and number conversion native. Replace the old pumps and ratchet only after admission |
| J1 / J2 | 750 each | Lower `jq_core::query::Node` selectors, pipe and comma, then bind, branch and iterator resumptions. Keep `Values`, parser diagnostics and `Meter`. Test empty and multi-result streams |
| J3 / J4 | 850 each | Replace `Eval::begin/poll` control for products, collect and updates supported on B, then break, try and `QueryFail::Raise`. Check output order, catch values, depth, element limits and cancellation |
| J5 / J6 | 800 / 350 | Point both commands at one query path. Keep `y_*` adapters and JSON, YAML, XML, TOML, INI and CSV codecs native. Test round trips, diagnostics and in-place writes. Switch the pair once |
| D1 / D2 | 700 each | `sed_core::exec::run` already advances `Machine.pc` over `Program.cmds`. Trial compact labels and group branches, then cycle and test jumps. Keep addresses, range state, pattern, hold space, regex and VFS native |
| D3 | 350 | Switch sed only after `NeedLine`, `D`, `N`, substitution flag, append queue, deferred writes, in-place mode and per-line iteration reset pass |
| E1[n] | 900 each | After each trial remove unused arms and old code in disconnected batches. Prove the old pump absent on acceptance, experimental glue absent on rejection. Zero growth and §4 |

Keep `rg`, `grep`, `find`, byte scans, sort, regex, glob, codecs, hashes, arithmetic
primitives, VFS and capability checks native. The large `rg` row covers traversal
and matching. A new dispatcher would leave those costs in place. Reuse `cmd/support`,
L8b kernels and the existing flag tables. Keep curl on its opt-in network path.

### 7.3 Optional static programs

This is a separate experiment from compiling user scripts. If P is selected in
§6.1, run BC-8a (950 lines) on the frozen C loop after the fit, then BC-8b (900)
before BC-10. Compile only under the P features. Generate the image deterministically
and cover every shared instruction with the probe. Compare native, probe, add and
remove builds for `wc` and `cut` on one coverage map per SZ-BC §§4.8 and 5.3.
Require the six-file identity, `F_P ≤ 5,000 B`, `w_cut ≥ 1,500 B`,
`0 < m_cut / w_cut ≤ 0.35`, V7 and V8 slopes ≤1.10, V9 and a program `go`.

After S9 apply §7.1 admission to the pair including its image. Port the shared
routine support in a separate 900-line precursor with identical default output.
Before generalizing, require SZ-BC §6.5 and two owner-selected hold-outs in other
families (PH1 / PH2, 900 lines each, PH3 control and report, 600). Require each
ratio ≤0.50 and the combined ratio including added shared costs ≤0.35, expanded
fixed cost ≤5,000 B and speed checks on both. Otherwise retain Rust outside the
proven set. Allow 850 lines per command and 350 lines per switch with §4
checks. Switch the pilot pair together so the first release pays the fixed cost. Keep every image in the graph, charging duplicated bytes in full.

## 8. Risks, exit and recovery

| Risk | Early signal and response |
|---|---|
| Decoding costs more than walking the AST | Compare M3a and both M3b forms. Profile dispatch counts separately. Fuse only frequent pairs that preserve charge and yield boundaries, then rerun size and speed |
| Compiler retains source and expanded data twice | MEM1–3 or M5 grows. Inspect retained chunks and release marks. Preserve escaped values and recheck hard-limit equivalence |
| Lost wakeup or duplicate write | Inject exhaustion before and after each request, reply and unwind. Compare ordered effect logs using deterministic mounts |
| Build appears smaller through missing paths | Compare registry, ABI, rooted identities, emitted coverage and frozen outputs. Reject size evidence on any missing path |
| Sharing expands domain-specific tables | Compare cumulative loader deltas and the named map after each switch. Drop the trial if the net gate fails |

- **On failure** keep the last passing default. Preserve the failing case and
  trace before repair. A changed judge, invalid fit, new base or unexplained
  output voids dependent evidence. Rebuild from the last valid checkpoint.
  After a shipped regression restore the previous verified distribution and
  fix forward. A source rollback above a ratcheted cap needs the exact §5
  decision. Never publish a fallback interpreter to mask failures.
- **After S9** a saving of exactly 171,000 B at L would leave a 598,845 B core
  and 176,998 B of measured cuts still needed just to repay core raises. Repeat
  the map after every evaluator. At the cap repayment targets the core still
  exceeds 67,500 by 354,347 B, eager exceeds 20,000 by 2,477 and lazy exceeds
  9,000 by 530. Total distance is still **357,354 B**. No assumed yield from
  unlinked queries, interpreter extrapolation or moving bytes to another file.
- **Residual work** proceeds by measured return. Revisit SZ-A caller shims,
  formatting and panic paths, packed tables, shared flag parsing and JS loader
  duplication separately (one helper and its callers per PR, ≤900 lines, §4
  and strict net decrease in the affected leaf). Keep G3 requirements visible
  including R1/R3/R5 zero, R4 ≤10 listed, R6 ≤6,000 B per function with at most
  three expiring exceptions and R10 ≤53. The shell switch alone cannot close them.
- **Packaging** requires a separate SZ §9.2 G-B1 decision before any family
  moves. Count duplicated engines, imports and manifests. Measure first use
  and both browser paths. Never count a cold-only shift as a total saving.
  If measured reductions cannot close the gap, publish the remaining bytes
  by module and return to the owner for a revised architecture or target.
- **Done** requires the full parity registry and approved divergences, zero
  remaining raise balances, enforceable projection, actual core ≤67,500 B,
  `P_cold ≤ 87,500 B` and `P_total ≤ 176,000 B` with the reserve, named rules,
  sandbox, memory and §4 speed gates on the same release. Until then report
  component savings, outstanding balances and open rows separately.

### Known report divergences under bc2

Report-only divergences on malformed or edge inputs (no `admitAgentScript` flip relative to shipped analysis, tracked from PR #383 round 4):

| Probe | Shipped report | `bc2` report | Oracle (just-bash 3.6.0) |
|---|---|---|---|
| `function (( 1 + 2 ))` (also `time `, `! `, `pwd; `, `a=1 `, `a=(1) `) | `complete:false, reason:"syntax", sites:[]` | `complete:true, reason:null, sites:[]` | exit 2, `Expected function name` |
| `(( 1+2 )) 2>&1 time pwd` (also `[[ a == b ]]`, `{ pwd; }`, trailing `time`) | `complete:true, sites:[pwd determinate]` | `complete:false, reason:"opaque", sites:[time indeterminate]` | exit 0, stdout `/home/user\n` |
| `a[0]=(1 2) echo hi` | `opaque`, span `0..18` + `echo hi` | `opaque`, span `0..10` + `echo hi` | exit 1, `cannot assign list to array member` |
| `a=(1\|2)\|cat` | `complete:true, sites:[cat]` | `complete:false, reason:"syntax", sites:[]` | exit 2, `unexpected token '|'` |
| `a=(1\|2)(pwd)` | `complete:false, reason:"syntax", sites:[]` | `complete:true, sites:[pwd]` | exit 2, `unexpected token '|'` |
| `echo $(( 16#16#f ))` | `opaque`, `echo` + opaque `5..19` | `complete:true`, `echo` dynamic | exit 1, `invalid arithmetic operator` |
