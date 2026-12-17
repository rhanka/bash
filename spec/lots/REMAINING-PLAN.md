# Remaining v1 commands — dispatch plan

## 1. Inventory at fa858bf725ed142bd670ed84943d0f1e19be2b98

Room 1 ran the pinned just-bash@3.6.0 adapter with original inputs through tools/parity-record.mjs.
Case l6b3-s5/10-inventory lists both stub directories independently. Both have the same 85 entries.
12-granted observes exactly one more with the fixture-only network grant. The 01-baseline and 09-layout
restricted shells check that the listing follows the selected command set. Compare the unique LF-split
first stdout with tools/build.mjs scanCommandFiles("kernel/src/cmd") which reads Standard CommandSpec
names including aliases. Result at base is 60 local, zero local-only, 25 default gaps and one network gap.
The default oracle set in sorted order is

```
alias awk base64 basename bash cat chmod clear column comm cp cut date diff dirname du echo
egrep env expand expr false fgrep file find fold grep gunzip gzip head help history hostname
html-to-markdown join jq ln ls md5sum mkdir mktemp mv nl od paste printenv printf pwd readlink
rev rg rm rmdir sed seq sh sha1sum sha256sum sleep sort split sqlite3 stat strings tac tail tar
tee time timeout touch tr tree true unalias unexpand uniq wc which whoami xan xargs yes yq zcat
```

| Set difference | Names | Disposition |
|---|---|---|
| 4 in flight | jq md5sum sha1sum sha256sum | J10 and H register these. No change of lane. |
| 5 shell actions | alias false history true unalias | B3/B4 expose existing implementations, including stubs and filters |
| 1 missing action | help | B6/B2 implement and register |
| 6 leaves | du file od split strings tree | L1–L6 |
| 4 archive commands | gunzip gzip tar zcat | A5 and A13 |
| 2 large consumers | rg yq | R5 and Y7 |
| 3 excluded by EVOL D13 and V2 | html-to-markdown sqlite3 xan | B5 checks each omission against 11-omissions |
| 1 granted only | curl | N9 with no default grant |

**Target 82 standard, 83 with the network capability.** This closes the 22 in-scope default gaps.
Equality to all 85 upstream names would require reversing D13. V2 also excludes optional runtime
commands outside the observed default list. No source access, external interpreter or package.
Keep awk S6/S7 (#200/#216) and find S9/S10 (#217 and L9a-2) independent. Both names already count.
J5b is #215, J6–J11 retain L15a-1. H means completion of the existing three-hash lane.

## 2. Earliest dispatch waves

The letter in §3 plus a slice number identifies the exact row in that lot. Its After column is the full
set of merge prerequisites. Launch on the last prerequisite merge, without waiting for unrelated work.
Widths below count simultaneously startable new slices, excluding the independent in-flight lanes.
The earliest calendar assumes one wave per existing jq PR and H ready by B5. Delays shift consumers
only. Once this bundle's A1 merges, remove that seat from W1.

| Wave | Max width | Ready rows | External milestones |
|---|---:|---|---|
| 1 | 10 | B1, B6, A1, A10, A14, A15, A16, N1, N2, N7 | Start H and J5b in the existing lanes |
| 2 | 20 | B3, L1, L2, L3, L4, L5, L6, Y1, A2, A4, A6, A7, A11, A12, A17, R1, R2, R7, N3, N5 | J6 after J5b |
| 3 | 23 | B2, Y2, Y4, Y6, Y8, X1, X2, X3, X5, I1, I2, I3, A3, A8, A18, A19, A20, R3, R4, R6, N4, N6, N8 | J7 after J6 |
| 4 | 7 | B4, Y3, X4, A5, A9, R5, N9 | J8 after J7 |
| 5 | 1 | A13 | J9 after J8 |
| 6 | 1 | Y5 | J10 after J9, Y5 needs J9 |
| 7 | 1 | Y7 | J11 and Y7 after J10 |
| 8 | 3 | B5, X6, I4 | Inventory and the last two format pairs |

The longest count dependency is J5b → J6 → J7 → J8 → J9 → Y5 → Y7 with J10 in parallel with Y5.
The format path B1 → Y1 → Y2 (alongside Y8) → Y3 also feeds Y5. Last archive path B1 → A6/A7 →
A18/A20 → A9 → A13 joins A3, A8, A11 and A12. Curl requires both N4 and N6/N8 plus N7.
Register six leaves and three stateful names by W2, help by W3, two statuses, rg, gzip family and
granted curl by W4, tar by W5, jq by W6 and yq by W7. H adds three on its own schedule. W8 closes
the count proof and all format replays. These are merge dependencies, not elapsed-time promises.

## 3. Cost and decisions

| Lot | Key | Slices | Core gzip-9 B at stop | Owner decision at linkage |
|---|---|---:|---:|---|
| [L6b-3](L6b-3.md) | B | 6 | 9600 | Help text and visibility |
| [L9c](L9c.md) | L | 6 | 14250 | txb and fs family fit |
| [L15b-1](L15b-1.md) | Y | 8 | 13600 | First jq consumer beyond jq itself |
| [L15b-2](L15b-2.md) | X | 6 | 10300 | XML and TOML linkage |
| [L15b-3](L15b-3.md) | I | 4 | 5200 | INI and CSV linkage |
| [L16a-1](L16a-1.md) | A | 20 | 36900 | Shared decoder, gzip and tar including bzip2 |
| [L16d](L16d.md) | R | 7 | 14600 | Regex consumers and first decoder linkage |
| [L16b](L16b.md) | N | 9 | 10100 | Capability path and separate JS allowance |
| Total | | 66 | 114550 | Sum of independent ceilings before shared-code savings |

The base size-budget.json caps core at 730839 B, eager at 25549 B and lazy at 9786 B. The pinned
comparison is 353000 B gzip and the owner target is 176000 B total, 87500 B cold. Even the core cap
alone exceeds that total target. These planning limits are incremental review thresholds, not measured
growth or authorization. If used in full against that cap the core would reach 845389 B before H/J
or other work. Do not add previously budgeted in-flight estimates twice. Require owner disposition
on **all eight** lots before any cap increase, with priority on A, Y/X/I (29100 B together versus the
15200 B shared jq family), R and the help payload. N also changes Node and browser JS. Present
measured savings, delay or an explicit raise. Keep the single kernel and the reserve intact.
A1, R5, A5 and A13 must identify the first decoder consumer. Count its linked bytes in that PR's stop
and exactly once in the projection. Record raw and gzip-9 deltas with identical paired builds and SZ
base judges. A change at a stop line pauses for review. Zero permits unchanged bytes or savings.

## 4. Lane rules and evidence

- Use feat/<lowercase lot without hyphens>-s<N> in a separate worktree under tmp/. Each worktree
  owns a temporary BRANCH.md based on plan/BRANCH_TEMPLATE.md. Remove that local scope file before
  integration. Only product and test paths listed for one row may change. All else is read-only,
  including budget, oracle pairs, exclusions, generated bindings, manifests and harness.profile.json
  forbidden paths. Use BRxx-EXn with rationale, impact and rollback for a required exception.
- B1 alone owns shared registry infrastructure. B3 edits vm.rs before B2. For in-flight registrations,
  reconcile their old assertions at merge and add their own expectation fragments. No two concurrent
  slices edit the same file. P/ files in the lot tables are new Rust helpers inside C/parts. B1
  discovers them. Before B1, pure W1 helpers compile via their slice-specific kernel/tests entry using
  #[path] and public kernel re-exports as needed. Keep these entries independent of private VM types.
  A1 is a library module. N1/N2/N7 use direct host or ABI tests. N7 injects its transport.
- DeepSeek means deepseek-4.1-flash, Ember means Muse Ember and Sol means GPT Sol medium.
  A1 requires a coordinated resumable binary parser and is assigned to ASTRA. Other codec stages
  separate matching, trees, transforms, framing and I/O. Each has one responsible builder.
- Each row includes its own tests in the line estimate. Count all additions and deletions outside
  test/cases. Split before 950 changed lines, never exceed 1000. Commit at most 150 changed lines
  at once via make commit with the hook active. No added production panic, unsafe, dependency, host
  access, Docker or external scripting runtime. Use the worktree tmp/ for all scratch data.
- Reuse charged kernel::mem containers, CmdCtx work and output checks, resumable CmdFrame and
  VfsAccess. Charge before allocating, bound per-poll work and propagate typed limits as 126.
  Test exact caps and one over, cancellation, tiny fuel, binary and missing inputs and VFS suspension.
  Keep capability checks and archive containment even on oracle differences.
- Evidence is 146 original case/snapshot pairs. Annex A of each lot gives exact IDs and each input
  file includes every ordered probe. Reproduction for Room 1 uses LC_ALL=C TZ=UTC and
  `node tools/parity-record.mjs --adapter "$ADAPTER" --cases "$DIR" --out "$DIR" --check`
  for each slice directory with the external pinned adapter. Start the L16b fixture for network
  cases only. Never inspect the reference or adapter sources. Builders work offline.
- Before registration test the assigned transformations natively using the pinned input and expected
  bytes, status or metadata. Check hashes via harness/parity/validate.mjs. A composite case exercises
  the relevant part now and replays strictly in the integrating row. At registration replay all
  reachable groups via the sentropic adapter with no silent skips. V2 and V45 require direct positive
  assertions and a negative control for the exact difference. Any other difference needs D23 review.
- Serialize cargo builds, waiting for pgrep -x rustc to clear. Use the prescribed memory scope
  `systemd-run --user --scope --collect -p MemoryMax=8G -- nice -n 19` for heavy jobs. Run
  `cargo test -p sentropic-bash-kernel --lib` with and without `--features test-commands`,
  the slice's integration tests, make build, then
  `node --test --test-concurrency=2 test/l1b-exec.test.mjs test/l2.test.mjs test/size-gate.test.mjs`
  plus the slice suites. Report R1/R3/R4/R5/R6/R10 changes. Require green paired size and CI
  gates before merge. No builder edits the judges.
