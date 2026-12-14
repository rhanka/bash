# Refactor: L9a-2 S7 size fit — compact `find`

## Objective
Bring the S7 `find` footprint back toward the lot's 1.5 KiB core-gzip stop line without changing any
observable behaviour: the shipped core grew `+11621` B gzip over S6 for one command, and about a
quarter of that growth is generic code the kernel already carries elsewhere.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/find.rs` and its unit tests.
- No behaviour change: every S7 oracle case, the L9a-2 node suites and
  `cargo test -p sentropic-bash-kernel --lib` stay green, and no snapshot, exclusion or
  `DIVERGENCES.md` row moves.
- Work and commits in local clone `tmp/lane-clone` from worktree `tmp/l9a2-s7`.
- Commits <= 150 hand-written lines each; no AI/agent attribution.
- Zero Python. All new text in English.
- Slice budget: spec L9a-2 §2 caps the S7 core-gzip delta at 1.5 KiB; R6 <= 21 (no new function
  above 6000 B) and R10 <= 266 (no new drop glue type). Neither cap is raised here.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/find.rs` — root scan, expression compiler and evaluator, resumable walk, trace
    bookkeeping, unit tests.
  - `kernel/src/{cmd/mod,fiber}.rs` — the existing `FindTraceStats`/`emit_find_trace` seam only, if a
    signature must follow a compacted caller.
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`, `tools/wasm-sections.mjs`
  - `host/**`, `packages/**`, WIT and build scripts
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, `test/**` (no case, snapshot, parity or registry
    change: this lot moves no behaviour)
  - `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/fs.rs`, `kernel/src/cmd/support/**`
    (shared engines and helpers stay read-only: this lot consumes them, it does not extend them)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — not used by this lot.
- **Exception process**:
  - Declare exception ID `L9a2S7S-EXn` in `## Feedback Loop` before touching any conditional or
    forbidden path.

## Feedback Loop
- Start state, measured in this clone (`21026e1b61`): shipped core `561797` B gzip / `1401577` B raw;
  named core `2724648` B, `1494927` B of function bodies against `1463378` B on `origin/feat/l9a2-s6`
  (`+31549` raw).
- Growth attribution on the named core: `cmd_find` bodies `22370`, materialised trace helper `2957`,
  `finish_frame<Find>` `431`, `core::slice::sort` duplication `4871`, new `KVec` instantiations
  `1250`, `KBox`/`VfsAccess`/`split_at_mut` `415`.
- Named core rules at the start: `r1=44/49`, `r3=41/61`, `r5=0/6`, `r6=21/21`, `r10=266/266`,
  `R4` `3573/3599`. No headroom on `r6` or `r10`: every step must stay below them.
- Every step is measured by rebuilding the named core and diffing per-function bodies against the
  previous step; `make size` is the closing gate.

## Feedback Loop

### Measured outcome
- Shipped core: `1401577` raw / `561797` gzip -> `1393130` raw / `559425` gzip (`-8447` raw,
  `-2372` gzip). The S7 delta over S6 is `+9249` gzip instead of `+11621`.
- Named core bodies: `+31549` -> `+21990` over S6 (`-9559`, `-30.3 %`); `cmd_find::*` alone
  `22370` -> `17533` (`-4837`).
- Gate (`make size`, base worktree of `origin/main`, `--allow-g0-bootstrap`): `p-total`
  `1483649`/`672754` -> `1475202`/`670281` gz, `p-cold` `1459750`/`583744` ->
  `1451303`/`581271` gz, `size gate: OK`.
- Rules after the lane: `r1=42/49`, `r3=41/61`, `r5=0/6`, `r6=21/21`, `r10=266/266`, R4
  `3573/3599` unchanged. No cap raised, no judge touched.
- The 1.5 KiB stop line is not met and cannot be met from this scope: `find` bodies are `17533` of
  the `+21990`, the trace seam (`emit_find_trace_path` `2675` plus two `finish_frame` instances
  `968`) is outside the allowed paths, and closing the remaining `7749` gzip needs about
  `-21000` raw at the measured `0.37` ratio.
- Oracle catch: the depth-indexed level counters of lot 4 were truncated by `try_resize` when a
  shallower depth followed a deeper branch (`batchCount` `2`/`3` against a recorded `4`, cases
  `l9a2-s7/30`, `/31`, `/33`); fixed by growing only, no snapshot or exclusion moved.

### Behaviour evidence
- `cargo test -p sentropic-bash-kernel --lib`: `905 passed, 16 failed`, the failing set identical to
  base `21026e1b61` (14 `fiber::vm::nested_tests`, one `env` case, one deep-drop case); `-- cmd_find`
  5/5.
- Oracle parity green: `l9a2-s7` 6/6, `s1` 3/3, `s2` 6/6, `s3` 4/4, `s4` 7/7, `s5` 7/7, `s6` 9/9,
  `l1b-exec` 13/13, `l2` 10/10, `l9b-s1-direct` 10/10, `l9b-s2-direct` 3/3.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Clone `tmp/lane-clone`, disk symlinks, S6 and S7 named cores, per-function attribution.
- [x] **Lot 1 — Ordered directory listing without a second sort instantiation**
  - [x] Local UTF-16 comparator and insertion sort for the entry list (`-3826` raw).
- [x] **Lot 2 — Diagnostics without intermediate buffers**
  - [x] Write every `find:` diagnostic straight to stderr (`-2241` raw).
- [x] **Lot 3 — Scalar expression compiler**
  - [x] Word table, token dispatch, `scan_op` folded into `scan` (`-1494` raw).
  - [x] Postfix node array with child links, `u32` operator and part stacks (`-1685` raw).
- [x] **Lot 4 — Scalar evaluator and walk state**
  - [x] Packed `u32` work items, depth-indexed counters, parallel walk stack, scalar pending tag
    (`+18` raw: byte-neutral, one allocation less per visited node).
  - [x] Operator stack and recorded actions as bare codes (`-331` raw).
- [x] **Lot 5 — Size gate and report**
  - [x] `make size` green under the existing caps; per-function wins in `tmp/REPORT-size.md`.
  - [ ] Cap decision for the residual `+9249` gzip: re-baseline, or size the trace seam in its own
    lot (owner decision, outside this scope).
