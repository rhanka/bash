# SZ-BC2 B0 — Command parity baseline

B is `d81c9bf5d32a09cb46e7d600703f6adaf8181ca9`, the merge of #309 on main.
This freezes the default release for [SZ-BC2](https://github.com/rhanka/bash/blob/c9c73fa195ef6ed0f5893732fc801ba0279885af/spec/lots/SZ-BC2.md)
§§1, 2.1, 5 and 6.1. The registry target is met. Behavioural coverage remains partial.
B0 changes only documentation and gzip ceilings. No experimental features are enabled.

## Command registry

The 82 generated names match the registry and default shell. Only `curl`
joins with an explicit fetch handler. Check both paths and 16 loopback
cases with `node --test test/{,parity/}l16b-s9.test.mjs` in Bash after building B.

```
alias awk base64 basename bash cat chmod clear column comm cp cut date diff
dirname du echo egrep env expand expr false fgrep file find fold grep gunzip
gzip head help history hostname join jq ln ls md5sum mkdir mktemp mv nl od
paste printenv printf pwd readlink rev rg rm rmdir sed seq sh sha1sum sha256sum
sleep sort split stat strings tac tail tar tee time timeout touch tr tree true
unalias unexpand uniq wc which whoami xargs yes yq zcat
```

The 85 names in step 0 of `l6b3-s2/91-help-path` (just-bash 3.6.0) differ only
by `html-to-markdown`, `sqlite3` and `xan`, excluded by V2. No extra defaults.
The 69 family slots cover 68 defaults and curl. Of 14 unallocated defaults,
`kernel/src/cmd/stateful.rs` handles alias, history and unalias, `bash.rs` handles
bash and sh, and `status.rs` handles false and true. The other files use the
command names clear, echo, help, pwd, time, timeout and touch. Shares remain unmeasured.

## Snapshot and divergence pins

Git object ids at B pin paths, contents, case ids and suite-local exceptions.
Run `git log -1 --format="%H %s" d81c9bf5d` and `git rev-parse d81c9bf5d:path` for each path.

| Path | Git object |
|---|---|
| `test/registry` | `b35d902cd2419e815c0232a257d4f36ef95048aa` |
| `test/cases` | `22e13350569758bf45285708c9b97624e4df00eb` |
| `test/snapshots` | `041980560b6889c157c4977600037f720b9474c7` |
| `test/parity` | `0a2e8d21b561dae318536116e61a4a058ff41d14` |
| `test/parity/exclusions.json` | `c89ea1f8ce8b187afd2c6cfeed3741dcf380b9bd` |
| `DIVERGENCES.md` | `a31e27755f1a310f2f1247a9081377c8268a22d4` |
| `proto/bc/corpus` | `51629ae6010a50210098828e346da37f79989c6a` |
| `proto/bc/corpus/replay.txt` | `2a42921564710fd4ee6be43fa7195efea471ac0c` |

`loadCases("test/cases")` finds 1,633 valid cases. Read each `snapRel` with
`.snap.json` under that tree or `test/snapshots` for la1 and l10a. Of 1,616
just-bash 3.6.0 snapshots, 1,613 record 8,292 steps and three record engine
defects (L5 70 and 73, L6a 45). The 17 mock fixtures are separate.

All ids match. Twelve `caseHash` values differ from the current case hash.
These are L6a 39, 45, 46, 49, 50, 71, L6b1 `div-alias-print`, `div-getopts-opterr`,
`div-let-divzero`, `div-let-readonly`, `div-sandbox-caps-alias` and
`l9a2-s1/nested-review-r3-lexer`. Each stored hash matches an earlier case
with identical execution inputs. Only the divergence id and, for three cases,
the title changed. The table uses the case order above.

| Lot | Revision matching the stored hash | Old → current divergence ids |
|---|---|---|
| L6a | 875b0e2292 (first five), dc24153c54 | V46→V77, V48→V79, V51→V82, V53→V84, V52→V83, V64→V77 |
| L6b1 | 15b9156aa4, 86c2d8cfc4, b3b14e3e19 (both let cases), 15b9156aa4 | V64→V74, V33→V50, V32→V49, V31→V48, V66→V76 |
| L9a2 | 639bd6f2ff | V66→V73 |

For each revision and id, check `git diff REV d81c9bf5d -- test/cases/ID.case.json` and compare the stored hash with
`git show REV:test/cases/ID.case.json | node --input-type=module -e 'import {hashValue} from "./harness/parity/canonical.mjs"; import {readFileSync} from "node:fs"; console.log(hashValue(JSON.parse(readFileSync(0))))'`.

The 100 documented ids are V1–6, V8–38, V41–51, V53–70 and V73–106.
The shared file has 34 case keys and 65 divergence keys including V39 and V40
without current table rows. Preserve the pinned reasons and local overrides.

### Frozen replay on B

`node proto/bc/tools/run.mjs replay cur` passed 242/242 hand cases.
`frozen()` from `proto/bc/tools/frozen.mjs` found all 120 independent ids.
93 match, 25 differ and two lack reference results. Of 179 comparable steps,
157 match. Below are all exceptions by unique L5 prefix. Step indexes start at
zero. FS and coverage apply to the case. Every unlisted field and step matches
in the 118 comparable cases. A star marks a suite-local case override.

| L5 id | Exclusion or related row | Differences from snapshot |
|---|---|---|
| 06 | not-covered | 0 stdout lacks `loc=rebound` even with env and sort linked |
| 28 | V21 | 0 env, stdout |
| 29, 41, 79 | V22 | FS |
| 30, 78 | V20 | 0 stdout, FS |
| 32 | V23 | 0 stderr, stdout |
| 33, 69a | V17 | 0 stdout, FS |
| 40 | V77 | 3 stderr, FS, coverage |
| 47* | V17 | 0 stdout |
| 52 | V77 | 4 and 5 stdout |
| 62* | V22 | FS |
| 68a | V24 | 0 stdout |
| 68b | V25 | 0 stdout, coverage |
| 69b | V18 | 0 stdout, FS |
| 70 | V27 | Reference defect at 0. B adapter rejects `readOnlyRoot` at setup |
| 71 | V16 | 0 stdout, coverage |
| 72* | V29 | 0 env, stderr, stdout, coverage |
| 72b* | V30 | 0 env, exitCode, stderr, coverage |
| 73* | V28 | Reference defect at 0. B exits 126 |
| 74 | V19 | 0 stderr, stdout, FS |
| 75* | upstream-defect (V10) | 0 env, exitCode, stderr, stdout, coverage |
| 81 | V26 | 0 env, exitCode, stderr, stdout, coverage |
| 84 | V77 | 1 stdout, coverage |
| 85* | V29 | 0 stderr, stdout, coverage |

Direct checks in `test/parity/l5.test.mjs` cover 33, 47, 62, 69a/b, 71,
72, 72b, 73, 74, 78, 79 and 85. See `test/l5-security.test.mjs` for V27.
After building B as below, reproduce the registry, fixture counts, replay and canonical SHA-256
`7eb0cd3679461013e373c2cb794110e6254e2879379cea0c45bbc0c79a792b21`.

```sh
git grep -nE 'V[0-9]+|l5/[0-9]+' -- test/parity/l5.test.mjs test/l5-security.test.mjs
node --input-type=module - <<'NODE'
import {readFileSync as read} from 'node:fs'
import {Bash} from './host/index.js'
import {standardNames} from './test/registry/index.mjs'
import {COMMAND_NAMES as c} from './dist/js/kernel/commands.js'
import {adapter, frozen, replayIds, tally} from './proto/bc/tools/frozen.mjs'
import {loadCases} from './harness/parity/validate.mjs'
import {runCase} from './harness/parity/run.mjs'
import {hashValue} from './harness/parity/canonical.mjs'
const json = p => JSON.parse(read(p)), log = console.log
const families = json('size-budget.json').families, names = families.flatMap(f=>f.names)
for (const a of [c,standardNames,...[{}, {fetch:async()=>{}}].map(o=>new Bash(o).getCommandNames())])
  log(a.length,[...a].sort().join(' '))
log(families.length,names.length,names.filter(n=>!c.includes(n)),c.filter(n=>!names.includes(n)))
const help = json('test/cases/l6b3-s2/91-help-path.snap.json').steps[0].stdout
const ref = [...help.matchAll(/^    (.+)$/gm)].flatMap(m=>m[1].split(', '))
log(ref.length,ref.filter(n=>!c.includes(n)),c.filter(n=>!ref.includes(n)))
const ids = read('DIVERGENCES.md','utf8').match(/^\| V\d+ \|/gm)
log(ids.length,ids)
for (const x of Object.values(json('test/parity/exclusions.json'))) log(Object.keys(x).length,Object.keys(x))
const {cases,invalid} = loadCases('test/cases'), snapshots = new Map()
for (const e of cases) {
  const dir = ['la1','l10a'].includes(e.lot) ? 'snapshots' : 'cases'
  const s = json('test/'+dir+'/'+e.snapRel+'.snap.json')
  if (s.case!==e.id || s.caseHash!==e.hash || s.status!=='recorded') log(e.id,s.case,s.caseHash,s.status)
  snapshots.set(e.id,s)
}
log(cases.length,invalid)
for (const [key,a] of Object.entries(Object.groupBy([...snapshots.values()],s=>[s.engine.name,s.engine.version,s.status])))
  log(key,a.length,a.reduce((n,s)=>n+(s.steps?.length??0),0))
const r = await frozen(), ad = adapter(), results = {}, matches = []
log(r.ids.length,tally(r.results),r.missing,r.results.filter(x=>x.status!=='pass'))
for (const id of replayIds()) {
  const a = results[id] = await runCase(ad,cases.find(e=>e.id===id).obj)
  if (!snapshots.get(id).steps) log(id,JSON.stringify(a))
  snapshots.get(id).steps?.forEach((s,i)=>matches.push(hashValue(s)===hashValue(a.result.steps[i])))
}
log(hashValue(results),matches.length,matches.filter(Boolean).length)
NODE
```

## Release inventory in bytes

Use Linux x86-64, Node 22.24.0 (zlib 1.4-02826db), Rust 1.96.0,
`wasm32-wasip2`, wasm-tools 1.263.0, wit-bindgen 0.63.0, Binaryen 132,
jco-transpile 0.24.0 and TypeScript 7.0.2. B pins `rust-toolchain.toml`,
`tools/{pins,components}.json` and `tools/package-lock.json`. The default
kernel uses `--no-inline=* -Oz` with the component feature flags.

Both [#309](https://github.com/rhanka/bash/actions/runs/50330638429/job/155257050044)
and [B](https://github.com/rhanka/bash/actions/runs/50337570236/job/155281270634)
report the same gzip values. Local Node 22.24.0 reproduces them. On identical
files Node 22.22.1 (zlib 1.3.1) gives eager 23,479, lazy 9,563 and core 875,998.
GNU gzip 1.14 gives 877,160 for the loader. Only CI Node gzip-9 per file sets G0.

Run in the clone with the shared target links from §1.2 and `LANE` set to
the worktree. Use B's budget for C0. Compare separate builds with B's judges
and `--base-root` pointing to the saved base for the change check.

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
```

| Browser graph | Raw | G0 | C0 | SZ goal |
|---|---:|---:|---:|---:|
| Eager JS | 56,798 | 23,637 | 30,157 | 20,000 |
| Lazy JS | 22,596 | 9,585 | 10,042 | 9,000 |
| JS graph | 79,394 | 33,222 | 40,199 | 29,000 |
| Loader core | 2,158,904 | 880,181 | 921,303 | 67,500 |
| Shipped JS + core | 2,238,298 | 913,403 | — | — |
| P_cold | 2,215,702 | 903,818 | 951,460 | 87,500 |
| P_total | 2,238,298 | 992,903 | 1,041,002 | 176,000 |

Eager sums browser.js (768) and shared.js (22,869). P_total includes 74,500
for 13 unbuilt families and 5,000 reserve. The projection fails at 2.81×
353,000 (report-only before G2). Total and cold exceed target by 816,903
and 816,318. The shipped graph alone exceeds 176,000 by 737,403.
Counts against ceilings are R1 49/49, R3 40/61, R4 3,593/3,599 including tests,
R5 0/6, R6 20/21 and R10 262/266.

| File | SHA-256 |
|---|---|
| dist/js/browser.js | `48e1c14e5cbc5ef57cd3d86826d988e964e59d5e0d1563344d64e5627d076d4c` |
| dist/js/shared.js | `ecb8c6a22bcf543e49b800ac0f0bc71bab4651dc885f5742e7b47cde57043264` |
| dist/js/core/ext.js | `f63c4f73e86b4089a2db72e8be8d3793045a62d74cf8026f48704ef991bdba98` |
| dist/js/kernel/commands.js | `7ae3ad8530bca9873e2982681eedb545dae46e3d91b20bc7c1bab86496802d27` |
| dist/js/kernel/kernel.core.wasm | `7bdf13d3171e7b682263cf69915c469ff06019d9960364c815ca1e1092b9d210` |
| dist/kernel.core.wasm before unbundling | `e4d6b2a634b49a7306fac80c924cf0d2555717eeb70d9e7676e24391643b8e68` |
| tmp/size-named/kernel.core.wasm | `0b436c14db7b7f572ddba768612b201f1bea368c0dc207de49050df9b1a0dfa3` |
| tmp/twin.wasm | `4ce621d244b55e8676b4a24c5b5c34178ed49f9354b6fb42188d94026b84214e` |

### Body attribution

Run the linked §1.2 strip, `-g` twin and `parseWasm` snippets on B. Group by
outer path. All 4,419 named twin bodies match loader index and length. The
61 anonymous lengths differ individually and stay in Other. The named build
has 4,547 bodies in 3,692,248 bytes. The loader has 4,480 bodies and 183,840
other bytes including 166,468 of data with header. Isolated gzip concatenates
loader bodies in file order and excludes framing and data. It is nonadditive.

| Module | Named | Optimized | Isolated gzip-9 |
|---|---:|---:|---:|
| cmd | 1,039,005 | 925,585 | 384,597 |
| fiber | 706,558 | 629,740 | 256,231 |
| Other paths, exports and anonymous | 139,612 | 116,817 | 43,778 |
| mem | 129,996 | 99,410 | 26,342 |
| regex | 41,459 | 36,185 | 15,379 |
| fs | 39,383 | 34,604 | 14,493 |
| format | 38,322 | 32,810 | 14,685 |
| glob | 34,109 | 30,142 | 12,996 |
| glue | 33,339 | 29,637 | 12,674 |
| num | 22,173 | 18,920 | 8,789 |
| shell | 6,582 | 5,634 | 2,641 |
| inflate | 4,847 | 4,408 | 2,329 |
| util | 9,424 | 4,318 | 1,789 |
| hash | 4,954 | 4,023 | 1,739 |
| base64 | 2,775 | 2,274 | 1,226 |
| limits | 701 | 557 | 398 |
| **Bodies** | **2,253,239** | **1,975,064** | — |

Use the §1.2 path filter with the following additional command prefixes.
A suffix `*` matches the rest of a module name. Nested rows overlap.

| Area | Named | Optimized |
|---|---:|---:|
| `fiber::vm` | 343,372 | 307,980 |
| `fiber::vm::compgen` | 41,449 | 36,775 |
| `fiber::{expand,param,arith,array,brace,split}` | 108,210 | 97,177 |
| `fiber::syntax` | 107,224 | 95,080 |
| `fiber::sh2` | 0 | 0 |
| `mem::{map,vec}` | 106,968 | 81,330 |
| `cmd::cmd_jq` | 130,546 | 99,495 |
| `cmd::cmd_jq::jq_core::eval` | 59,945 | 38,080 |
| `cmd::cmd_jq::jq_core::query` | 35,124 | 28,738 |
| `cmd::{cmd_yq,parts::y_*}` | 79,142 | 48,433 |
| `cmd::{cmd_tar,parts::tar_*}` | 64,469 | 18,587 |
| `cmd::{cmd_curl,parts::curl_*}` | 39,068 | 9,249 |
| `cmd::{cmd_rg,parts::rg_*}` | 72,236 | 65,979 |
| `cmd::cmd_awk` | 71,255 | 62,127 |
| `cmd::cmd_awk::core::eval` | 41,200 | 36,285 |
| `cmd::{cmd_sed,sed_core}` | 55,849 | 49,970 |
| `cmd::sed_core::exec` | 14,565 | 12,968 |
| `cmd::support` | 43,370 | 38,329 |
| `cmd::cmd_find` | 27,736 | 24,822 |
| `cmd::cmd_grep` | 25,269 | 22,697 |

The jq CLI and `parts::y_run` use one `jq_core::Eval`. Count it once.
Its optimized eval path exceeds awk by 1,795 bytes. Shared codecs and
inlining prevent interpreting these rows as removable costs. At B the
`y_xt` and `y_ic` dispatchers are absent. XML, TOML, INI and CSV have
partial native coverage without full yq shell replay.

The same 15 functions lead both builds, shown in named size order.

| Function (abbreviated) | Named | Optimized |
|---|---:|---:|
| `ParseCtx::step_one_frame` | 37,654 | 34,361 |
| `try_shell_builtin` | 21,992 | 19,649 |
| `eval_arith_core` | 18,768 | 17,080 |
| `Vfs::op` | 16,734 | 15,029 |
| `resume_printf` | 15,971 | 13,885 |
| `__analyze_sites` | 14,178 | 12,642 |
| `param::apply_op` | 13,970 | 12,803 |
| `step_redirs` | 12,373 | 11,454 |
| `step_cold_ctrl` | 11,921 | 10,898 |
| `GrepFrame::resume` | 11,205 | 10,240 |
| `Fiber::advance` | 9,778 | 8,843 |
| `step_nested` | 9,612 | 8,845 |
| `step_conditional` | 9,236 | 8,433 |
| `SliceFrame::resume` | 8,861 | 7,944 |
| `cmd_tr::resume` | 8,249 | 7,438 |

## Frozen raise ledger and B0 repayment

B's `size-budget.json` is blob `42c351d0bcded61874646fff8e7d4b2304330ff3`.
All 68 decisions are distinct, consumed and in `raiseHistory` order.
Both arrays stay intact. For each leaf, C0 is the original cap, H sums
consumed raises and G0 is the measured CI gzip size and new cap. Retire
`min(H, C0 − cap)` from the last entry back on that leaf, carrying partial
balances. The target C0 − H is a repayment threshold.

| Leaf | Entries | C0 | H | G0 | Retired | Outstanding | C0 − H |
|---|---:|---:|---:|---:|---:|---:|---:|
| core | 42 | 921,303 | 499,456 | 880,181 | 41,122 | 458,334 | 421,847 |
| eager | 24 | 30,157 | 7,680 | 23,637 | 6,520 | 1,160 | 22,477 |
| lazy | 2 | 10,042 | 512 | 9,585 | 457 | 55 | 9,530 |

B0 retires 48,099 of 507,648 bytes. Outstanding debt is 459,549.
File savings `G0 − current gzip` are zero on each leaf. Derived caps earn
no credit. JS graph = eager + lazy = 33,222. Cold = eager + core = 903,818.
Total = JS graph + core + 74,500 + 5,000 = 992,903. At full repayment
these caps would be 32,007, 444,324 and 533,354. Raw caps remain unchanged.

Reproduce from B0 with the original budget read from B and the current caps
read from the checkout. The table follows the original array order.

```sh
git show d81c9bf5d32a09cb46e7d600703f6adaf8181ca9:size-budget.json > tmp/b0.json
node - <<'NODE'
const b = require('./tmp/b0.json'), now = require('./size-budget.json')
const ids = b.raise.map(r => r.decision)
if (new Set(ids).size !== ids.length || JSON.stringify(ids) !== JSON.stringify(b.raiseHistory))
  throw Error('history mismatch')
const left = b.nodes.map(({id,cap}) => [id,cap-now.nodes.find(n=>n.id===id).cap])
const credit = Object.fromEntries(left)
const rows = b.raise.slice().reverse().map(({decision,node,bytes}) => {
  const paid = Math.min(bytes, credit[node])
  credit[node] -= paid
  return [decision,node,bytes,bytes-paid]
})
for (const row of rows.reverse()) console.log(...row)
NODE
```

| Decision id | Leaf | Raised B | Remaining B |
|---|---|---:|---:|
| 01M9HVTNWMRWCJFN9V2MMRQQM7 | core | 45568 | 45568 |
| 01M9HNFDAFR35VQNE9D594S929 | eager | 256 | 256 |
| 01M9KD2MS17XNW329JZ8MVF1NW | core | 64000 | 64000 |
| 01M9KD2N1A105625JZ43PWDXK2 | eager | 512 | 512 |
| 01M9M25K8Z1GM62EEJR9K5RVJM | core | 8192 | 8192 |
| 01M9M7EXDETWV5R62G8W4QAJMF | core | 6144 | 6144 |
| 01M9N67Q3ABRD4BGSQZ0ZV0SB1 | core | 2560 | 2560 |
| 01M9NE8XJY571XEWHP890EFKFH | core | 4096 | 4096 |
| 01M9PSPNN7ZDWMSJD7R5QDP2VV | core | 14336 | 14336 |
| 01M9PSPP2HTKYZRJFPGWAWD28Z | eager | 256 | 256 |
| 01M9NE8ZMEMYXJ4A9C142PR4E5 | core | 4096 | 4096 |
| 01M9RJMDDT33G3WWD9TJ5GGYQC | core | 6144 | 6144 |
| 01M9RGDQN6FS2K9WMNK13NAPAB | core | 12288 | 12288 |
| 01M9RJMER8ZSST9N2TS265FPG3 | core | 4096 | 4096 |
| 01M9RJMJB1BGZ0SSDN2G04MGHM | core | 4096 | 4096 |
| 01M9RJMJPFGQ7725RTV8H1WMZD | eager | 256 | 136 |
| 01M9TTQG3TC2Z5HASRZQBY14P8 | core | 256 | 256 |
| 01M9TE3ZEYW8J3XMGM7JB8P7RM | core | 8192 | 8192 |
| 01M9VHJRHTWYMJ5PQ613DXM8JF | core | 8192 | 8192 |
| 01M9VPF6RGP02ZN93Y3J6HXCPF | core | 12288 | 12288 |
| 01M9VPF67XEGMFG89EH6H979HX | core | 12288 | 12288 |
| 01M9VPF6GJK2M65EF5WJ198V26 | eager | 256 | 0 |
| 01M9VPF7033WWBQFBGB4GAJZXV | core | 30720 | 30720 |
| 01M9VPF77S2C8M6G9WZ3R28JCH | eager | 256 | 0 |
| 01M9WD2Q7BRVJ0NT6J62AEJ9SB | core | 1024 | 1024 |
| 01M9WN8TAZEWED5Y37R3S2JV2Y | core | 5120 | 5120 |
| 01M9WN8TK3FFFNQ12RNXART0BP | eager | 256 | 0 |
| 01M9XNHHHE5CC5HE0CTF65SQ49 | core | 3072 | 3072 |
| 01M9XNHHVK9N2MXM0WV5GMWYN8 | eager | 256 | 0 |
| 01M9Y6FY7KXS87G7P3YA6G1FEZ | core | 3072 | 3072 |
| 01M9Y6FYFSR66S3XT2BRDGH0FG | eager | 256 | 0 |
| 01M9Y6FYRYSN4K2R83B6Z2YDN0 | core | 4608 | 4608 |
| 01M9ZC60E67VYX8XQDTVXMKH5E | core | 18432 | 18432 |
| 01M9ZC60M3VGD0SATW16SRZX8Z | eager | 256 | 0 |
| 01M9ZC60T8CZ2K5Y6WDYCNJY03 | lazy | 256 | 55 |
| 01M9Z9AV4P15X6EC58P6BW5T9E | core | 11264 | 11264 |
| 01M9Z9AV9R4CNNEHDHTCZDWE8X | eager | 256 | 0 |
| 01M9Z9AVF4H9Y3VZDYAQBZ4CV3 | core | 9728 | 9728 |
| 01MA0D80A81P370QN3KR5RWZ0W | core | 5120 | 5120 |
| 01MA08RENT2MTJ1PCZXFZ892PB | core | 512 | 512 |
| 01MA1YKS4RXHERQH8DMH7GW36Z | core | 512 | 512 |
| 01MA21WZM3BD2P7D3XP0B54GAC | core | 2560 | 2560 |
| 01MA21WZYYDJMNARZEYVN2DH2D | eager | 256 | 0 |
| 01MA21X08SW9NYS70KCAKA1Y87 | core | 2560 | 2560 |
| 01MA21X0K66JHGZFGKARW98K60 | eager | 256 | 0 |
| 01MA21X0XGCPM6P96F58QVVWGZ | core | 4096 | 4096 |
| 01MA21X1538Z3CYHWHEAR4SCWM | eager | 256 | 0 |
| 01MA2483S1NADTDMVSRXKEBQYV | core | 3584 | 3584 |
| 01MA2484AE782Y49CKKQ3VY3CJ | eager | 256 | 0 |
| 01MA2484RZHE1F3ENXK53TFY05 | core | 3584 | 3584 |
| 01MA2489ENBRYXFD6XVHD9E25C | eager | 256 | 0 |
| 01MA281HDD7XJDCNWKXCY7DFW2 | core | 7936 | 7936 |
| 01MA2835SQF4CPXBMN3Z5682D6 | eager | 256 | 0 |
| 01MA2837A9TXAE6SXEQX9RR19W | core | 1024 | 1024 |
| 01MA2839RAFF0Z4R1Y58HS3HRH | eager | 256 | 0 |
| 01MA21WYVRCXJN33NTMEMAVQ3N | core | 7680 | 7680 |
| 01MA21WZ9CGG30G90HRHBBHFMY | eager | 256 | 0 |
| 01MA2EGYZMW7BKM6DW9AS4HTVQ | core | 1280 | 1280 |
| 01MA2EH11PDD1PGHX7FWRVHZ2D | eager | 1024 | 0 |
| 01MA3E3PCRNG7HEW52R52BY3QZ | core | 11264 | 11264 |
| 01MA3E3QEP7DJY8TMBHJQ6VQ0P | eager | 512 | 0 |
| 01MA35DT2GDS4SGF48N7FK12Z5 | core | 20736 | 20736 |
| 01MA35DT7GNKRXTT725CFT00X0 | eager | 256 | 0 |
| 01MA3E3TAY29TG4HZV9PKA8V20 | core | 256 | 256 |
| 01MA3E3V541FYHNQSMV70X174N | eager | 256 | 0 |
| 01MA4PK8XQRCG4Q06RQ5VD1P4V | core | 122880 | 81758 |
| 01MA4GVGWST2T2DTZC2FGQJKWV | eager | 512 | 0 |
| 01MA4GVH1KETX1X3J537S1YFZX | lazy | 256 | 0 |
