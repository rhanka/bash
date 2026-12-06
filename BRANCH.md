# Docs: lot spec L9b-1 (leaf tier-1 commands, group 1)

## Objective
Write `spec/lots/L9b-1.md`, the Room 1 lot spec of the first group of at most six tier-1 leaf commands of
lot L9b (`env`, `head`, `tail`, `wc`, `cut`, `basename`), so that the oracle job can record its cases and a
build lane can implement the group from the spec alone (PLAN section 6).

## Scope / Guardrails
- Scope limited to the lot spec. No kernel, host, test, case or snapshot file changes in this branch.
- Room 1 lane: the reference (`just-bash@3.6.0`) is read and run for behaviour only. No reference code,
  identifier or structure is copied; scratch probes stay under the git-ignored `tmp/`.
- Make-only workflow; branch work in worktree `tmp/l9b-spec`.
- Commits via `make commit`, at most 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English. Nothing written under `/tmp`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/L9b-1.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`, `host/**`, `harness/**`, `tools/**`, `types/**`, `wit/**`
  - `test/**` (cases and snapshots are recorded by the oracle job after this spec merges)
  - `DIVERGENCES.md`, `test/parity/exclusions.json` (rows are proposed in the spec, registered by the conductor)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/SPEC_EVOL_BASH_SANDBOX.md`, `plan/PLAN_BASH_SANDBOX_V1.md`, other `spec/lots/*.md`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-spec`, branch `docs/l9b-spec`, created from `main`.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
- [x] **Lot 1 — Lot spec `spec/lots/L9b-1.md`**
  - [x] Header, lane rules, command choice, slice plan (S1 to S3, gated S4), allowed paths.
  - [x] Rust interface declarations (existing command contract, shared support module, limit variant).
  - [x] Behaviour tables per command, error tables, limits.
  - [x] Coverage flag table (20 identifiers) and trigger sites.
  - [x] Oracle case list with the fields to capture: 50 strict cases, 8 expected-divergence cases, 2 limit
        cases, and the gated Group E. Every strict step was run on `just-bash@3.6.0` from the scratch probes.
  - [x] Exit gates; 16 proposed `upstream-defect` rows and 1 `sandbox` row with rationale; reference
        behaviours kept at parity; cross-lot notes (`l5/06`, `Fail::CmdLimit`, L9a-2).
  - [x] Lot gate: `make check-attribution ATTRIBUTION_RANGE=origin/main..HEAD` + `make check-no-python`.
- [x] **Lot N — Final validation**
  - [x] Lane report written to `tmp/conductor/lanes/fable-l9b-spec-report.md` (10 lines or fewer).
  - [ ] Not pushed (brief); the conductor opens the PR. Remove `BRANCH.md` in the last commit before merge.
