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
