# SZ-BC2 B0 — Command parity baseline

B is `d81c9bf5d32a09cb46e7d600703f6adaf8181ca9`, the merge of #309 on main.
This freezes the default release for [SZ-BC2](https://github.com/rhanka/bash/blob/c9c73fa195ef6ed0f5893732fc801ba0279885af/spec/lots/SZ-BC2.md)
§§1, 2.1, 5 and 6.1. The registry target is met. Behavioural coverage remains partial.
B0 changes only documentation and gzip ceilings. No experimental features are enabled.

## Command registry

The 82 generated `COMMAND_NAMES` match `test/registry/index.mjs` and the sorted
default `new Bash().getCommandNames()`. Only `curl` joins with an explicit fetch
handler. The denied and granted paths are covered by `test/l16b-s9.test.mjs`
and the 16 loopback cases in `test/parity/l16b-s9.test.mjs`.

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
The 69 family allocations cover 68 defaults and curl. The 14 unallocated
defaults map to `kernel/src/cmd/` as follows. Their shares remain unmeasured.

| Source stem | Names |
|---|---|
| stateful | alias, history, unalias |
| bash | bash, sh |
| status | false, true |
| Same as name | clear, echo, help, pwd, time, timeout, touch |

## Snapshot and divergence pins

Git object ids at B pin paths, contents, case ids and suite-local exceptions.
Use `git rev-parse B:path` with the full SHA above to compare any input.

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
`l9a2-s1/nested-review-r3-lexer`. All carry divergence tags. Keep these open.
The 100 documented ids are V1–6, V8–38, V41–51, V53–70 and V73–106.
The shared file has 34 case keys and 65 divergence keys including V39 and V40
without current table rows. Preserve the pinned reasons and local overrides.

### Frozen replay on B

`node proto/bc/tools/run.mjs replay cur` passed 242/242 hand cases twice.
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
The full current results, including defects, have canonical SHA-256
`7eb0cd3679461013e373c2cb794110e6254e2879379cea0c45bbc0c79a792b21`.

```sh
node --input-type=module - <<'NODE'
import {adapter, frozen, replayIds, tally} from './proto/bc/tools/frozen.mjs'
import {loadCases} from './harness/parity/validate.mjs'
import {runCase} from './harness/parity/run.mjs'
import {hashValue} from './harness/parity/canonical.mjs'
const r = await frozen(), ad = adapter(), results = {}
console.log(tally(r.results), r.missing)
const entries = new Map(loadCases('test/cases').cases.map(e => [e.id,e.obj]))
for (const id of replayIds()) results[id] = await runCase(ad, entries.get(id))
console.log(hashValue(results))
NODE
```
