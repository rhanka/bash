# Lot BC-2r — retention control KR, spike CI, eligible A corpus (`spike/sz-bc2r`)

**This branch file declares lot BC-2r.** The record below is inherited from lots BC-2b and BC-0.

## Objective
Build lot BC-2r of `spec/lots/SZ-BC.md` revision 8 (§7.2, cap 300 lines): the paired uncut controls
`K0u` and `K0r` from one named input, stripped and optimized with the pinned Binaryen flags, compared
at Node gzip-9 against 1 percent of `gzip(K0)` (control KR, §5.3); the spike-only CI workflow under
exception EX2; the pinned 40 eligible hand A cases (`ok` and `err`, `unsupported` excluded); and
`thresholds.json` version 2 recording KR and the revision 8 checkpoints. No `kernel/` file changes,
so the default build stays byte-identical by construction (PT5).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**: `BRANCH.md`, `.github/workflows/sz-bc.yml` (EX2 only),
  `proto/bc/tools/**`, `proto/bc/test/**`, `proto/bc/corpus/**`, `proto/bc/reports/**`.
- **Forbidden Paths (must not change in this branch)**: `kernel/**`, `Cargo.toml`, `wit/**`, `host/**`;
  `Makefile`, `package.json`, `LICENSE`, `size-budget.json`, `.githooks/**`, any other
  `.github/workflows/**` file; `tools/**`, `bench/**`, `test/**`, `types/**` (read-only imports only, §8).
- **Conditional Paths**: none planned; touching one stops the lot and needs `BC2r-EXn` first.
- **Exceptions**: `BC2r-EX2` (§8 exception EX2, question Q2): one new workflow file
  `.github/workflows/sz-bc.yml`. Reason: CI evidence for the KR checkpoint on spike branches only.
  Impact: triggers on spike branches and pull requests into `spike/sz-bc` only, never on `main`.
  Rollback: delete the workflow file.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- **BC2r-EX2**: declared above before the workflow file is touched.

## Plan / Todo (this lot)
- [x] **Lot 0 — Merge** `origin/main` (BC-0 is on `main`); conflict confined to this file, kept whole.
- [x] **Lot 1 — This declaration**, with EX2.
- [ ] **Lot 2 — Spike workflow** `.github/workflows/sz-bc.yml` (EX2).
- [ ] **Lot 3 — Retention control** `proto/bc/tools/retention-control.mjs`, the eligible-A pin and tests.
- [ ] **Lot 4 — Thresholds v2** (KR and the revision 8 checkpoints; verdict rows unchanged).
- [ ] **Lot 5 — Measurement and report**: local KR reading with sizes and hashes, lot report.

---

# Lot BC-2b — reducer, areas, retention, closure, stub (`spike/sz-bc2b`)

**This branch file declares lot BC-2b.** The block after the rule is the inherited record of lot BC-0
(`0bd86bfc78`); BC-2a, merged at `1c6804eb32`, declared its scope there. The scope and the plan below
replace it for this lane.

## Objective
Build lot BC-2b of `spec/lots/SZ-BC.md` revision 7 (§7.2): the reducer of §5.2 steps 3 to 7 — the cut of
one area at the leaders that never ran, the retention set `R` as one exported `funcref` table, the closure
rule with its committed pin list, and the stub. Node built-ins only; no reference source is read (clean
room, §1); nothing under `kernel/` changes, so the shipped build is byte-identical by construction (PT5).
The areas are the table of the BC-0 record below, read in the order `A_prog`, `A_new`, `A_old`, `A_cmd`,
`A_eng`, `A_abi`, where the first matching row wins; `A_x` needs the call graph of a command and is left
to the chain build (§5.2, BC-8b).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**: `BRANCH.md`, `proto/bc/tools/**` (the section writer shared
  with BC-2a, the structure tokens of the scan, the reducer, the `C[A]` runner), `proto/bc/test/**` (the
  `node:test` suite), `proto/bc/reports/**` (the lot report and the pin list).
- **Forbidden Paths (must not change in this branch)**: `kernel/**`, `Cargo.toml`, `wit/**`, `host/**`;
  `Makefile`, `package.json`, `LICENSE`, `size-budget.json`, `.githooks/**`, `.github/workflows/**`;
  `tools/**`, `bench/**`, `test/**`, `types/**` (read-only for this lot, §8).
- **Conditional Paths**: none planned; touching one stops the lot and needs `BC2b-EXn` with reason,
  impact and rollback, declared in `## Feedback Loop` first.
- **Exceptions**: none.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (this lot)
- [x] **Lot 1 — Areas and sequences** (§5.2 step 3): the `AREA` table, `relative`, the sequence model, the
  cut of one area at the first leader that never ran.
- [x] **Lot 2 — Retention set** (§5.2 step 4): `R` outside `A_old` and `A_new` as one exported funcref table
  (PT16), identical byte for byte in every module.
- [x] **Lot 3 — Closure rule and pin list** (§5.2 step 5): the diagnostic twin, the committed `pins.json`,
  three repetitions and sixteen pinned leaders at most.
- [x] **Lot 4 — Stub and runner** (§5.2 steps 6 and 7): `stripCustom`, the shipped `wasm-opt` arguments, the
  `wasm-tools` validation, the `C[A]` runner.
- [x] **Lot 5 — Exit gate** (§7.2): `node --test` on hand-built modules, then `C[A]` valid and equal to the
  twin on corpus A under the four slicings.
- [x] **Lot 6 — Report** (`proto/bc/reports/bc-2b.md`).

---

## Inherited record — lot BC-0, base `0bd86bfc78`
# Spike: bytecode core feasibility, lot BC-0 (`sh2` on `main`)

## Objective
Land the 14 C0 `sh2` commits on current `main` and apply lot BC-0 of `spec/lots/SZ-BC.md` revision 7: the
cargo features of §4.2 replace the retention flag, stage B compiles only under `sh2-b`, and the replay set,
the thresholds file and the track file are committed. The shipped default build stays byte-identical.

## Scope / Guardrails
- Scope limited to the §8 paths of the lot spec. Spikes never merge into `main`; one PR per lot.
- Commits through `make commit`; no AI/agent attribution (hook + CI). Zero Python, zero dependency.
- Temporary files under the git-ignored `tmp/`; lane measurements are development feedback only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/Cargo.toml` — the `[features]` table only (BR79-EX1)
  - `kernel/src/fiber/sh2.rs` and `kernel/src/fiber/sh2/**`
  - `kernel/src/fiber.rs` — the `mod` line and the driver hook, under `cfg(feature = "sh2")`
  - `proto/bc/corpus/**`, `proto/bc/reports/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`, `size-budget.json`
  - `kernel/src/cmd/**`, `kernel/src/mem/**`, `kernel/src/fiber/{arith,param,cond,vm,expand}.rs`
  - `host/**`, `wit/**`, `tools/**`, `bench/**`, `test/**`, `types/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none planned; touching one stops the lot and needs `BR79-EXn` with reason, impact and rollback.
- **Exception process**: declare the exception id in `## Feedback Loop` before touching the path.
- **Exceptions**:
  - `BR78-EX1`, inherited from PR #95: `kernel/src/fiber/syntax.rs` makes `mod lexer` crate-visible so that
    `sh2` reuses the token vector and its existing drop instantiation. Rollback: revert the visibility word.
  - `BR79-EX1` (§8 exception EX1): the `[features]` table of `kernel/Cargo.toml`. Reason: compile `sh2` and
    its stages behind off-by-default features. Impact: none on `default = []`. Rollback: remove the lines.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- **BR79-EX2**: Round 3 adds only `test/cases/bc0-fix-r3/**` and
  `test/parity/bc0-fix-r3.test.mjs` under the test tree. Rationale: record the five review
  scripts with the just-bash oracle. Impact: default-engine parity coverage and no runtime
  change. Rollback: remove those cases and the replay entry point.
- **BR79-EX3**: Round 4 allows `test/cases/bc0-fix-r4/**` and
  `test/parity/bc0-fix-r4.test.mjs` to replay the loop review case against just-bash.
  Impact: default-engine parity coverage. Rollback: remove the case and replay entry point.
- **BC0-EX1 (conductor-owned)**: The review measured 401 insertions plus deletions across the seven BC-0
  commits after `fd9978f01` and 397 in their combined diff, excluding the 14 replayed C0 commits.
  The 300-line cap was exceeded by 101 lines across commits (97 in the combined diff) before round 1.
  Round 1 added 213 changed lines across six commits. Round 2 addresses the two remaining Stage A
  rejection findings and refreshes the release measurements.
  Rationale: keep the required stage split, frozen inputs and review corrections together. Impact: extra
  authoring and review cost, with the 150-line limit on each authored non-merge commit. Rollback: the
  conductor can revoke this exception and split the BC-0 work into separately reviewed lots.

## Stages (§3.1) and stage features (§4.2)
| Stage | Content | Feature |
|---|---|---|
| A | simple commands, pipelines, lists with `!`, `if`, `while`, `for`, assignment, `$NAME`, `${NAME}`, `$?`, `$#`, `$0` to `$9`, quoting | `sh2` |
| B | A plus `$(...)` one level, `>`, `>>`, `<`, `${NAME:-WORD}`, `$((A+B))`, `$((A-B))`, `[[ A == B ]]`, `echo -n -e -E` | `sh2-b` |
| C | C-exec (no new syntax) and C-lang (§3.2) — later lot | `sh2-c` |
| D | hold-out: arithmetic, `[[ ]]` operators, parameter operators (§3.3) — later lot | `sh2-d` |
| P | `wc` and `cut` as programs on the loop (§3.4) — later lot | `sh2-p`, `sh2-p-wc`, `sh2-p-cut` |
| — | the paired heap sampler of §5.7 — later lot | `sh2-mem` |

Stage builds are cumulative and stage B implies `sh2`. Lot BC-4a adds the selector in §4.2.

## Reducer areas (§5.2)

Prefixes below are relative to the demangled kernel crate name. For qualified methods, use the
implementing type's path. A trailing `*` includes suffixed names and descendants.

| Area | Demangled path prefixes |
|---|---|
| `A_old` | `fiber::` excluding `A_new` |
| `A_new` | `fiber::sh2*` |
| `A_prog` | `fiber::sh2::prog*` for routine machinery and generic primitives |
| `A_cmd` | `cmd::` |
| `A_x` | Command-specific functions of `cmd::<x>::` that no other command uses |
| `A_eng` | `regex::`, `glob::`, `fs::`, `format::`, `num::` |
| `A_abi` | `glue::`, `bindings::`, and functions of `wit_bindgen` origin |

## Plan / Todo (lot-based)
- [x] **Lot 0 — Rebase**: the C0 commits on `main`, no conflict, `sh2.rs` unchanged by it (point PT9).
- [x] **Lot 1 — Features, retention flag**: `[features]` table, `cfg(feature = "sh2")` module, flag removed.
- [x] **Lot 2 — Stage B behind `sh2-b`**: opcodes and handlers, emitter, `echo` options, stage-A rejection.
- [x] **Lot 3 — Frozen artefacts**: the 120 replay ids, the thresholds file, the track file with the plan.
- [x] **Round 1 default gate**: `K0` matches `origin/main` at `d3935fab0` byte for byte. `make size` and
  the four targeted tests for each feature pass.
- [x] **Round 3 rejection gate**: Stage A checks echo options at pipeline or AND/OR list entry.
  Newline continuations stay in the same unit. Prior statements keep their effects, and short-circuit
  jumps retain the status that selected the path. The five review scripts have module tests and
  just-bash snapshots. The default build matches the round 3 base byte for byte.
- [x] **Round 4 rejection gate**: Deduplicate Stage A preflight states by instruction offset,
  words, assignments and status. The loop review case passes and all 54 default release
  artifacts match the round 4 base byte for byte.
- [ ] **Retained feature-build gate**: the §5.8 counts are pending the BC-4a driver.

## BC-0 size summary

The round 2 optimized whole-file deltas are 0 B raw / +18 B gzip-9 for `sh2` and
0 B raw / +82 B gzip-9 for `sh2-b`. Each named feature build measures R6 = 21 and R10 = 266,
with zero linked `sh2` functions. See [the BC-0 report](proto/bc/reports/bc-0.md).

The round 4 optimized core deltas against the default are +16 B raw / +78 B gzip-9 for
`sh2` and +16 B raw / +131 B gzip-9 for `sh2-b`. The default loader remains at 533,287 B
with GNU gzip-9, and R4 remains at 3,511 panic sites.
