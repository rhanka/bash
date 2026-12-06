# Docs: lot spec L9a-1 (hard stream commands)

## Objective
Write `spec/lots/L9a-1.md`, the Room 1 lot spec of the hard stream commands of lot L9a-1 (`grep`, `egrep`,
`fgrep`, `sort`, `tr`, `expr`) with their coverage flag tables, so that the oracle job can record its cases
and a build lane can implement the lot from the spec alone (PLAN section 6).

## Scope / Guardrails
- Scope limited to the lot spec. No kernel, host, test, case or snapshot file changes in this branch.
- Room 1 lane: the reference (`just-bash@3.6.0`) is read and run for behaviour only. No reference code,
  identifier or structure is copied; scratch probes stay under the git-ignored `tmp/`.
- `grep` already exists in `kernel/src/cmd/grep.rs` (LA1 pilot): the spec states only the gap.
- Where the reference differs from GNU: defects follow GNU, sandbox limits are mandatory, features keep
  parity. Each case is a proposed divergence row with its rationale; the owner is not asked.
- Make-only workflow; branch work in worktree `tmp/l9a1-spec`.
- Commits via `make commit`, at most 150 changed lines each; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English. Nothing written under `/tmp`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/L9a-1.md`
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
- `attention`: the sibling lane `docs/l9b-spec` declares `Fail::CmdLimit` in `spec/lots/L9b-1.md`. This spec
  builds against the same declaration and states which lot lands it first.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9a1-spec`, branch `docs/l9a1-spec`, created from `main`.
  - [x] Confirm scope boundaries; no `BRxx-EXn` exception needed.
- [ ] **Lot 1 — Lot spec `spec/lots/L9a-1.md`**
  - [ ] Header, lane rules, scope, slice plan, allowed paths.
  - [ ] Rust interface declarations (command contract, regex and glob engines, VFS access, limit variant).
  - [ ] Behaviour tables: `grep`/`egrep`/`fgrep` gap, `sort`, `tr`, `expr`; error tables; limits.
  - [ ] Coverage flag tables and trigger sites.
  - [ ] Oracle case list with the fields to capture; expected-divergence cases.
  - [ ] Exit gates; proposed divergence rows with rationale; reference behaviours kept at parity.
  - [ ] Lot gate: `make check-attribution ATTRIBUTION_RANGE=origin/main..HEAD` + `make check-no-python`.
- [ ] **Lot N — Final validation**
  - [ ] Lane report written to `tmp/conductor/lanes/fable-l9a1-spec-report.md` (10 lines or fewer).
  - [ ] Not pushed (brief); the conductor opens the PR. Remove `BRANCH.md` in the last commit before merge.
