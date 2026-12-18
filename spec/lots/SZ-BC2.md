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
Repeat this inventory on the first parity-complete main, denoted **B**. Measure all four once linked.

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
This local size run uses one tree for a snapshot. CI compares separate base and PR builds.

```sh
export SENTROPIC_TOOLS_DIR=/home/antoinefa/src/bash/tmp/tools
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

### 3.2 Bounded progress and restart

Use SZ-BC §4.5 for the experiment. Keep fuel distinct from cumulative work on the fiber.
A quantum spends at most 16 ticks. One dispatch plus at most fifteen 256-byte blocks
bounds bulk work. Compilation advances at most eight tokens and 2 KiB per quantum.
Keep quote, UTF-16 position, pending here-doc, patch and lexer cursors on explicit stacks.
Preflight, normalization, validation, long tokens and unwind also yield. Check syntax
caps in `fiber/syntax.rs` and profile limits in `limits.rs`, including nested depths.
Discard C0's fixed 1 MiB source and work caps.

1. Before work check remaining hard budget and slice credit. For the study reserve
   16 ticks per quantum, commit actual work once and set the slice end to entry work
   plus `16 × fuel` with saturation. Overflow of a hard counter is a limit. Zero credit
   yields without effects. `more` saves progress at the same PC, `next` advances it.
2. A host quantum saves phase, destination and fresh epoch, charges one tick, leaves
   the PC in place and applies no counted effect. A pending run returns the same request.
   Check epoch and reply kind before mutation. A new quantum consumes the reply once.
   Park chained requests on exhaustion. Never redo a write, command start or completed prefix.
3. Test output, string, allocation, command and iteration limits before effects. On refusal
   use `end_fail`, preserving prior output, limit name, status and exit 126 for hard limits.
   Cancellation, drop and every error release pending `CmdFrame` buffers once, unwind
   scope and descriptors, sweep process FDs and invalidate replies.
4. Existing Rust polls enter only with credit, precheck each `charge_work` and stop at
   the first positive `should_yield`. Instrument the one crossing step `s_last` per run.
   Bound study work by `16 × fuel + s_last`, with zero extra for new handlers. Verify native
   work independently by SZ-BC §4.5 on 64 KiB and 16 MiB shapes for **every** registered
   command. Replace the historical 14-name calibration list. Split unbounded steps before
   shipping. No automatic Q12 exception or limit-profile change. Preserve B's observable
   hard-limit boundaries in production, including the last 1–15 units, using exact
   precharges where conservative reservation would reject legal work.
