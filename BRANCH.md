# feat: L9b slice S2 — seq sleep yes (split part 1 of 3)

## Objective
Implement L9b slice S2 part 1 (`spec/lots/L9b.md` sections 5.7, 5.10, 5.12,
5.32–5.34): `seq`, `sleep`, `yes`, plus the `CmdCtx` virtual-clock accessors.
Three new command names, two new flag ids. The full slice measured +12,308 B
gzip against the 4,500 cap, so review #108 splits it: (a) this PR keeps
seq+sleep+yes+virtual-clock, (b) base64+printf completion and (c)
date+`support/date_parse` move to follow-up patches under `tmp/` (the POSIX
stamp parser moves with (c) to S5, its only consumer).

## Scope / Guardrails
- Worktree `tmp/l9b-s2`, branch `feat/l9b-s2-num-time` (base `spec/l9b`).
- Zero Python, no Docker. All text in English. No AI attribution in commits.
- Behaviour authority is the oracle cases recorded black-box with
  `tools/parity-record.mjs` against the just-bash adapter; no reference
  source is read. Size is tracked against the slice gzip cap (4500).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only spec §2.4 items 1–2: virtual-clock
    accessors and the coverage-count literal)
  - `kernel/src/cmd/{seq,sleep,yes}.rs`
  - `test/cases/l9b-s2/**`, `test/parity/l9b-s2.test.mjs`,
    `test/l9b-s2-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only spec §2.4 item 4)
  - `test/parity/exclusions.json` (only removal of this slice's own
    `pending-l9b-s2` entries; none present at branch time)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`,
    `LICENSE`, `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`, every other file of
    `kernel/src/cmd/`, `host/**`, `types/**`, `wit/**`, `tools/**`,
    `harness/**`, `DIVERGENCES.md`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None for this slice.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared. No `BR<n>-EX<k>` scope exception is expected; the
  pre-authorised candidate of spec section 3 (`printf -v` inside a function
  local) is only raised if the gate case fails on the base.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm branch `feat/l9b-s2-num-time` at `spec/l9b` (PR #103).
  - [x] Baseline gzip size of `kernel.core.wasm` recorded (406139 bytes).
- [x] **Lot 1 — Kernel support**
  - [x] `CmdCtx` virtual-clock accessors; coverage count 225 → 227.
  - [ ] `support/date_parse` (date grammar §5.8.1 and POSIX stamp §5.23) — follow-up patches (b)/(c), stamp to S5.
  - [ ] Lot gate: `cargo test` for touched modules.
- [x] **Lot 2 — Commands (this PR)**
  - [x] `seq`, `sleep`, `yes`.
  - [ ] `date`, `printf` completion (`-v`, `--help`, virtual now) — follow-up patch (b)/(c).
  - [ ] `base64` over `Inputs` and the L8b kernel — follow-up patch (b).
  - [x] Lot gate: `node tools/build.mjs` green.
- [ ] **Lot 3 — Oracle cases and tests**
  - [ ] `test/cases/l9b-s2/` cases (spec §6.2), recorded black-box.
  - [ ] `test/parity/l9b-s2.test.mjs` replay green; direct virtual-clock
    and limit tests in `test/l9b-s2-*.test.mjs`.
  - [ ] Registry assertions updated (`getCommandNames`, coverage tail).
- [ ] **Lot N — Final validation**
  - [ ] Narrow tests of touched modules only (no full `make check`).
  - [ ] Size delta and R4 delta reported; `tmp/REPORT.md` written.
  - [ ] Remove `BRANCH.md` in the last commit before merge (conductor).
