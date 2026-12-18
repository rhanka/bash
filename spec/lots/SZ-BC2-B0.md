# SZ-BC2 B0 — Command parity baseline

B is `d81c9bf5d32a09cb46e7d600703f6adaf8181ca9`, the merge of #309 on main.
B pins parity and the body inventory for [SZ-BC2](SZ-BC2.md) §§1, 2.1 and 6.1.
M is the PR base `5be88cc2e97b86437a658a31b333a0b4714c986c` after #217 and #317.
Use M for the §5 ledger and the no-growth check. Run `git log --first-parent --format='%H %s' d81c9bf5d..5be88cc2e`.
B0 changes documentation only. The registry target is met. Behavioural coverage remains partial.

## Command registry

The 82 generated `COMMAND_NAMES` match the registry and default shell. Only `curl`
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

Linux x86-64, Node 22.24.0 (zlib 1.4-02826db), Rust 1.96.0, `wasm32-wasip2`,
wasm-tools 1.263.0, wit-bindgen 0.63.0, Binaryen 132 (`--no-inline=* -Oz`),
jco-transpile 0.24.0 and TypeScript 7.0.2. All gzip columns use this Node
version. CI tracks Node 22 (`git grep node-version .github/workflows`).
A zlib update could change the results. GNU gzip 1.14 gives 877,160 bytes
on B and 882,060 on M.

Run the pinned §1.2 build below in Bash on B, M and the merged branch with shared targets
and `LANE` set to the worktree. Run the registry and body checks on B.

```sh
git show c9c73fa195ef6ed0f5893732fc801ba0279885af:spec/lots/SZ-BC2.md > tmp/lot.md
sed -n '/^### 1\.2 /,/^## 2\./p' tmp/lot.md > tmp/inventory.md
sed -n '/^export SENTROPIC_TOOLS_DIR=/,/^NODE$/p' tmp/inventory.md | bash -e
node -p '[process.platform,process.arch,process.version,process.versions.zlib]'; gzip --version
cat rust-toolchain.toml tools/{pins,components,package,package-lock}.json spec/lots/SZ.md
sha256sum dist/js/{browser.js,shared.js,core/ext.js,kernel/{commands.js,kernel.core.wasm}} dist/kernel.core.wasm tmp/{size-named/kernel.core,twin}.wasm
```

| Browser graph | Raw B | Gzip B | Cap B | Raw M | G0 at M | C0 at M | SZ goal |
|---|---:|---:|---:|---:|---:|---:|---:|
| Eager JS | 56,798 | 23,637 | 30,157 | 56,798 | 23,637 | 30,157 | 20,000 |
| Lazy JS | 22,596 | 9,585 | 10,042 | 22,596 | 9,585 | 10,042 | 9,000 |
| JS graph | 79,394 | 33,222 | 40,199 | 79,394 | 33,222 | 40,199 | 29,000 |
| Loader core | 2,158,904 | 880,181 | 921,303 | 2,170,430 | 885,042 | 926,679 | 67,500 |
| Shipped JS + core | 2,238,298 | 913,403 | — | 2,249,824 | 918,264 | — | — |
| P_cold | 2,215,702 | 903,818 | 951,460 | 2,227,228 | 908,679 | 956,836 | 87,500 |
| P_total | 2,238,298 | 992,903 | 1,041,002 | 2,249,824 | 997,764 | 1,046,378 | 176,000 |

Shipped = JS graph + core. P_total adds 74,500 for 13 unbuilt families
and 5,000 reserve. The projection exceeds the SZ goal on both builds.
B counts are R1 49/49, R3 40/61, R4 3,593/3,599 including tests,
R5 0/6, R6 20/21 and R10 262/266.
Core growth raises core, cold and total by 4,861 bytes each from B to M
(`node -p '885042-880181'`). M and the merged branch produce the same loader, with SHA-256
`ec9d51426f51005ae6382e49530fd336d598643149328c935500cd48de8ff808`.

| File on B | SHA-256 |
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

At B, all 4,419 named twin bodies match the loader by index and length.
The 61 anonymous bodies stay in Other. The named file is 3,692,248 bytes
including custom sections. Its 4,547 bodies sum to 2,253,239 bytes.
The loader has 4,480 bodies and 183,840 other bytes including 166,468 of
data with header. Isolated gzip concatenates loader bodies in file order
by outer path and excludes framing and data. It is nonadditive.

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

Keep the twin in index order for every call to `show`. Sort a copy for the
top functions. Nested areas overlap. Sum the two disjoint mem rows.

```sh
sed -n '/^import {readFileSync as read}/,/^for (const w of \[N,T\])/p' tmp/inventory.md |
  sed 's/w\.functions\.sort/[...w.functions].sort/' > tmp/areas.js
cat >> tmp/areas.js <<'NODE'
for (const path of ['cmd_jq','cmd_jq::jq_core::eval','cmd_jq::jq_core::query',
  '(?:cmd_yq|parts::y_\\w+)','(?:cmd_tar|parts::tar_\\w+)','(?:cmd_curl|parts::curl_\\w+)']) {
  const re = new RegExp('^<?sentropic_bash_kernel::cmd::'+path+'::')
  show(path,f=>re.test(f.name))
}
NODE
node --input-type=module < tmp/areas.js
node -p '[72637+34331,59341+21989,2158904-1975064,54235-36285]'
```

| Area | Named | Optimized |
|---|---:|---:|
| `fiber::vm` | 343,372 | 307,980 |
| `fiber::vm::compgen` | 41,449 | 36,775 |
| `fiber::{expand,param,arith,array,brace,split}` | 108,210 | 97,177 |
| `fiber::syntax` | 107,224 | 95,080 |
| `fiber::sh2` | 0 | 0 |
| `mem::{map,vec}` | 106,968 | 81,330 |
| `cmd::cmd_jq` | 130,546 | 116,965 |
| `cmd::cmd_jq::jq_core::eval` | 59,945 | 54,235 |
| `cmd::cmd_jq::jq_core::query` | 35,124 | 31,624 |
| `cmd::{cmd_yq,parts::y_*}` | 79,142 | 70,598 |
| `cmd::{cmd_tar,parts::tar_*}` | 64,469 | 58,207 |
| `cmd::{cmd_curl,parts::curl_*}` | 39,068 | 35,491 |
| `cmd::{cmd_rg,parts::rg_*}` | 72,236 | 65,979 |
| `cmd::cmd_awk` | 71,255 | 62,127 |
| `cmd::cmd_awk::core::eval` | 41,200 | 36,285 |
| `cmd::{cmd_sed,sed_core}` | 55,849 | 49,970 |
| `cmd::sed_core::exec` | 14,565 | 12,968 |
| `cmd::support` | 43,370 | 38,329 |
| `cmd::cmd_find` | 27,736 | 24,822 |
| `cmd::cmd_grep` | 25,269 | 22,697 |

The jq CLI and `parts::y_run` use one `jq_core::Eval`. Count it once.
Its optimized eval path exceeds awk by 17,950 bytes. Shared codecs and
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

## Raise ledger at M

`git rev-parse d81c9bf5d:size-budget.json 5be88cc2e:size-budget.json` gives
`42c351d0bcded61874646fff8e7d4b2304330ff3` and `a3cab07b1a3217a378057b71a242be7b8e7eb823`.
B has 68 decisions for 507,648 B. #217 adds 5,376 B of core allowance.
All 69 decisions at M are distinct and consumed in `raiseHistory` order.
H sums raises per leaf. C0 is the active cap. G0 is measured gzip-9 at M.

| Leaf | Entries | C0 | H | G0 | Available | If lowered, outstanding | C0 − H |
|---|---:|---:|---:|---:|---:|---:|---:|
| eager | 24 | 30,157 | 7,680 | 23,637 | 6,520 | 1,160 | 22,477 |
| lazy | 2 | 10,042 | 512 | 9,585 | 457 | 55 | 9,530 |
| core | 43 | 926,679 | 504,832 | 885,042 | 41,637 | 463,195 | 421,847 |

B0 keeps M's caps and both arrays intact. Actual retirement and file savings
are zero. All 513,024 B remain outstanding. Lowering each leaf to G0 would
retire 48,614 B, leaving 464,410 B. The last column below models that change,
applying `min(H, C0 − G0)` newest first per leaf. Parents earn no credit.
At full repayment the graph, cold and total caps would be 32,007, 444,324
and 533,354 B. Remeasure before lowering caps if main or CI Node changes.

Run on M and the merged branch, then on B for the earlier totals.
Compare with `git diff 5be88cc2e HEAD -- size-budget.json .track` on the branch.

```sh
node --input-type=module - <<'NODE'
import {evalBudget,loadBudget} from './tools/size-gate.mjs'
const b = loadBudget('size-budget.json'), ids = b.raise.map(r=>r.decision)
if (new Set(ids).size!==ids.length || JSON.stringify(ids)!==JSON.stringify(b.raiseHistory))
  throw Error('history mismatch')
const {rows,failures} = evalBudget(b,'.')
if (failures.length) throw Error(failures)
const sum = a => a.reduce((n,r)=>n+r.bytes,0), credit = {}, target = {}
console.log(ids.length, sum(b.raise))
for (const {id,cap,gz} of rows) {
  const a = b.raise.filter(r=>r.node===id)
  if (!a.length) continue
  credit[id] = Math.min(sum(a),cap-gz)
  target[id] = cap-sum(a)
  console.log(id,a.length,cap,sum(a),gz,credit[id],sum(a)-credit[id],target[id])
}
const graph = rows.filter(r=>['core','js-graph'].includes(r.id))
for (const k of ['raw','gz']) console.log('shipped',k,graph.reduce((n,r)=>n+r[k],0))
const cut = Object.values(credit).reduce((x,y)=>x+y)
console.log(cut,sum(b.raise)-cut)
const js = target.eager+target.lazy
const cap = id => rows.find(r=>r.id===id).cap
console.log(js,target.eager+target.core,js+target.core+cap('families')+cap('reserve'))
for (const row of b.raise.toReversed().map(({decision,node,bytes})=>{
  const paid = Math.min(bytes,credit[node])
  credit[node] -= paid
  return [decision,node,bytes,bytes-paid]
}).reverse()) console.log(...row)
NODE
```

| Decision id | Leaf | Raised B | Remaining B if lowered |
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
| 01MA4PK8XQRCG4Q06RQ5VD1P4V | core | 122880 | 86619 |
| 01MA4GVGWST2T2DTZC2FGQJKWV | eager | 512 | 0 |
| 01MA4GVH1KETX1X3J537S1YFZX | lazy | 256 | 0 |
| 01MA4ZTBHM5DVY5VK0PHYB26FJ | core | 5376 | 0 |
