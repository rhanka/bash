# Spike: SZ-BC lot BC-1, the measurement corpus

## Objective
Commit the corpus of `spec/lots/SZ-BC.md` 3.7 for stages A, B, C, D and P, its side-effect capture, its
seeded generator, the host-mount fixture, the replay runner with the interpreter selector, the adversarial
set of 4.9 and the calibration cases of 4.5, so that every later lot measures one frozen input set.

## Scope / Guardrails
- Scope limited to `proto/bc/**`; no kernel, no facade, no shipped package change. `K0` stays byte-identical.
- Node built-ins only, zero third-party dependency; no Python, no Docker, no `/tmp` (scratch under `tmp/`).
- Corpus and tools are read-only once the judges tag `sz-bc-judges` is set (7.1); two append-only additions.
- Commits via the lane clone, English, at most 150 changed lines, no AI attribution.
- Lot cap: 900 changed lines under the counting rule of 7.1, so the hand-written sets hold the 40 cases
  per stage that 3.7 requires and the 40 `unsupported`; a wider corpus did not fit the cap.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**: `BRANCH.md`, `proto/bc/corpus/**` (case sets, adversarial
  inputs), `proto/bc/tools/**` (runner, recorder, generator, fixtures), `proto/bc/test/**`.
- **Forbidden Paths (must not change in this branch)**: `Makefile`, `package.json`, `Cargo.toml`,
  `Cargo.lock`, `size-budget.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`, `kernel/**`,
  `host/**`, `wit/**`, `tools/**`, `bench/**`, `test/**`, `types/**`.
- **Conditional Paths**: none.
- **Exception process**: none requested by this lot; `BRANCH.md` and `proto/bc/**` are inside scope 8.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints**: worktree on `spike/sz-bc1-corpus`, shared cargo target, baseline
  build, `kernel.core.wasm` at `511,518 B` gzip-9; scope boundaries above, no exception needed.
- [x] **Lot 1 — Case model and runner**: case schema and JSONL loader, host-mount fixture, side-effect
  capture, `SENTROPIC_INTERP` selector; replay gives the same streams and side effects twice on `cur`.
- [x] **Lot 2 — Hand-written corpus A, B, C, D, P and the unsupported set**: 40 cases per stage, 10 of them
  class `err` (25 %), and 40 class `unsupported`; expectations recorded by running `cur`.
- [x] **Lot 3 — Generator, adversarial set, calibration cases**: seeded generator with 2,000 scripts per
  stage and none out of stage; the fixed inputs, 10,000 random byte strings and the engine checks of 4.9;
  the 64 KiB calibration shapes of 4.5.
- [x] **Lot 4 — Final validation**: `node --test proto/bc/test/` 13 of 13, replay 240 of 240 on `cur`,
  `make check` left to CI; lot report in `tmp/REPORT.md` (reports are not committed, 7.1), PR body = this.
- [x] **Lot 5 — Review fix round 2**: the blocking findings of the second review. The generated cases now
  cover the host mount (B1); the trees are captured whole, with no name filter and 1 MiB kernel reads
  (B2, B5); a replay reads the stage-relative rejection contract of 3.6 and the expectation committed
  with the case instead of a fresh `cur` run (B3); the memory reading of 4.9 covers every input, with
  the raw byte entry of the kernel (B7). Lot gate: `node --test proto/bc/test/*.test.mjs` 21 of 22 with
  the frozen set skipped, replay 240 of 240 on `cur`, `511,518 B` gzip-9 and `3,474` panic sites, delta 0.
- [x] **Lot 6 — Review fix round 3**: the blocking findings of the third review. A removal is an effect of
  the case like a creation or a change, on the host-mount fixture and on the in-kernel VFS alike, with a
  regression test over the three and one case per tree in stage B (B2, B5); the file cases of the
  `unsupported` set run on the host-mount fixture like every other file case, re-recorded (B1); a
  rejection of 3.6 counts as `unsupported` only when it is the whole observable of its statement — status
  and single line, no output beyond the statements before it, no entry the case does not hold — and a
  `fail` otherwise (B3). Lot gate: `node --test proto/bc/test/*.test.mjs` 24 of 25 with the frozen set
  skipped, replay 242 of 242 on `cur`, `511,518 B` gzip-9 and `3,474` panic sites, delta 0.
- [x] **Lot 7 — Review fix round 4**: the blocking findings of the fourth review. A rejection of 3.6 is
  read at the boundary its stage places: `statements` splits a script at its top-level statements and
  `boundaryOf` names the first one the build's stage does not hold; the statements before it answer to
  today's core on the truncated case, so no output and no entry of a statement that was never reached
  counts as the contract's own, and a rejection whose boundary cannot be established is a `fail` (B3).
  The steps that completed before the rejected one are compared with their committed expectation instead
  of being discarded (B3), and a snapshot that declares no tree no longer accepts arbitrary filesystem
  changes (B3). Lot gate: `node --test proto/bc/test/*.test.mjs` 27 tests, 26 pass with the frozen set
  skipped, `511,518 B` gzip-9 and `3,474` panic sites, delta 0.
- [x] **Lot 8 — Review fix round 5**: the blocking findings of the fifth review. A build of 4.2 deals its
  trace and its coverage to the parity harness once per step, so the events of a case that does not
  reject reach its result instead of being drained into the session the harness never reads again, and a
  rejection keeps those of the step that reached its boundary (B3). The statement scanner carries the
  quotes an expansion holds inside a double quote or a backtick and the escapes of `$'...'`, so no split
  lands inside a quote and an expansion it cannot close reads as a whole; an `&&` list stays one
  statement, which 4.4 compiles before it runs any command of it (B3). `frozen` forwards the stage of the
  build to `classify`, as the round-4 reading already had it: verified, no change (B3). Lot gate:
  `node --test proto/bc/test/*.test.mjs` 28 tests, 27 pass with the frozen set skipped, `511,518 B`
  gzip-9 and `3,474` panic sites, delta 0.
- [x] **Lot 9 — Review fix round 6**: the blocking finding of the sixth review. A build keeps the trace
  events it deals to the harness raw, so `runCase` masks what it drains once: a time-bearing event — the
  `readdirTimeMs`, `statTimeMs`, `evalTimeMs`, `batchTimeMs` and `otherTimeMs` keys of `__trace find` —
  reaches the result instead of failing a second masking and reading as a defect (B3.1). `breachOf` masks
  the buffer it compares and reads an event the harness refuses as a breach of the build, never as a
  throw out of a classification (B3.1). One regression covers the `readdirTimeMs` summary of
  `__trace find`; it fails on the round-5 drain and passes on this one. Lot gate:
  `node --test proto/bc/test/*.test.mjs` 29 tests, 28 pass with the frozen set skipped, `511,518 B`
  gzip-9 and `3,474` panic sites, delta 0.
