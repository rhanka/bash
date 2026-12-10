# Spec: Lot L6b-1 — Builtins with their own grammar or state

## Objective
Write the executable lot spec `spec/lots/L6b-1.md` for `compgen`/`complete`/`compopt`, `test`/`[`,
`getopts`, `let`, `alias`, `unalias`, and `history`, split into six slices buildable in parallel
by separate Ember lanes, with behaviour pinned by black-box oracle probes against `just-bash@3.6.0`.

## Scope / Guardrails
- Scope limited to the lot spec. No kernel, host, or test code changes in this branch.
- Make-only workflow; branch work in worktree `tmp/spec-l6b1`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `spec/lots/L6b-1.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`
  - `host/**`
  - `test/**`
  - `DIVERGENCES.md` (rows proposed by the spec are registered by the conductor, not here)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `spec/lots/*.md` other than `L6b-1.md`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/spec-l6b1` (branch `spec/l6b1`) and scope boundaries.
- [x] **Lot 1 — Kernel inventory and oracle probes**
  - [x] Inventory `main` for the eight builtins (spec section 2).
  - [x] Record just-bash behaviour black-box via `tools/parity-record.mjs` probes under `tmp/`.
- [x] **Lot 2 — Write `spec/lots/L6b-1.md`**
  - [x] Six-slice plan, shared interfaces, per-builtin tables, case list, gates, divergences.
- [ ] **Lot N — Final validation**
  - [ ] Conductor records the spec's cases and registers its divergence rows before slicing.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
