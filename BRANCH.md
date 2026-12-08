# Perf: SZ slice A1 — `wasm-opt` flags (size)

## Objective
Apply the `wasm-opt` size levers of `spec/lots/SZ.md` §5.1 that measurement shows to pay, and measure
`--icf=all`. Slice A1 of §9.3.

## Scope / Guardrails
- Scope limited to `tools/build.mjs` and `tools/components.json` (the wasm-opt flag lists).
- No kernel change; no new crate, no new dependency; zero Python.
- Measure only with `node tmp/wasm-size.mjs` and `gzip -9` through `zlib`; `make build` once.
- Targeted tests only (snapshot + kernel loading); the full `make check` and any benchmark are CI's.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `tools/build.mjs`
  - `tools/components.json`
  - `BRANCH.md`
  - `tmp/REPORT.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`, `host/**`, `packages/**`
- **Conditional Paths**: none needed; no `BRxx-EXn` exception is declared.

## Feedback Loop
- conductor/owner: `acknowledge`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Build `kernel` at the branch head; baseline `kernel.core.wasm` = 1,041,997 B raw, 419,572 B gzip-9.
  - [x] Unoptimized core kept once; every flag is re-measured from that same input.
- [x] **Lot 1 — Per-flag measurement**
  - [x] `--converge`, `--low-memory-unused`, `--zero-filled-memory`, `--strip-producers`,
        `--pass-arg=irl-icf@all`, `--duplicate-function-elimination`, `--merge-similar-functions`.
  - [x] `--icf=all`: Binaryen 132 has no `--icf` spelling; the equivalent is `--pass-arg=irl-icf@all + -Oz`.
- [x] **Lot 2 — Apply the safe subset**
  - [x] `kernel` (snapshot path): `--low-memory-unused` only.
  - [x] `kernel-test` (no snapshot): `--converge --low-memory-unused --zero-filled-memory --strip-producers`.
  - [x] `--converge` and `--strip-producers` stay off `kernel` so G3 stays byte-deterministic.
- [ ] **Lot 3 — Final validation**
  - [ ] `node --test test/snapshot.test.mjs` and the kernel loading test: green.
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
