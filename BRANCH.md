# Perf: Shrink the kernel core wasm (SZ-core)

## Objective
Shrink the kernel core wasm without behaviour change, toward the SZ goal of a total package at or below 176,000 B gzip (half of just-bash's 353 KB). Today main is about 455 KB total gzip; the kernel core wasm is about 420 KB of it.

## Scope / Guardrails
- Scope limited to the kernel core wasm size; no behaviour or user-visible message change.
- Make-only workflow; branch work in worktree `tmp/sz-core`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Rust release builds only, `nice -n 19`, `CARGO_BUILD_JOBS=4`, one cargo compilation at a time machine-wide.
- Keep the R4 panic-site count (tools/size-gate.mjs rules.r4, today at most 3,599) and R10 under their ceilings.
- Stop after about 3 hours of work; report bytes saved per commit and further candidates.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/**`
  - `kernel/Cargo.toml`
  - `tools/build*.mjs`
  - `test/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `bench/**`
  - `host/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/components.json`
  - `Cargo.toml`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

No exception declared. Conditional paths stay untouched unless an exception is declared here first.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm branch `perf/sz-core-shrink` from `origin/main` and scope boundaries.
  - [ ] Declare `BRxx-EXn` exceptions if needed (none planned).
- [ ] **Lot SZ-core-1 — Analysis (no code change)**
  - [ ] Build once with `node tools/build.mjs`; rank functions by code bytes from the name section; group by Rust module/crate path and by monomorphized generic; measure gzip effect of removing producers and name custom sections. Tool under `tmp/` (not committed).
- [ ] **Lot SZ-core-2 — Safest high-yield reductions**
  - [ ] Strip remaining custom sections if present; de-monomorphize hot generics into one non-generic inner function; collapse duplicated formatting/error paths; replace large match tables by data tables; move cold code behind `#[cold]`/`#[inline(never)]` only where it shrinks.
  - [ ] After each commit: `cargo test -p sentropic-bash-kernel --release --lib` for touched modules, `node tools/build.mjs`, record `gzip -9c dist/js/kernel/kernel.core.wasm | wc -c`.
  - [ ] Lot gate: `make lint` + `make test` + `make check-attribution ATTRIBUTION_RANGE=origin/main..HEAD` (or the closest available equivalents; see final report).
- [ ] **Lot N — Final validation**
  - [ ] Final report `tmp/REPORT-sz-core.md` with top 40, groupings, bytes saved per commit, and further candidates with estimated savings.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
