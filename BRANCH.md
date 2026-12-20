# Fix: grep -r/-R recursive search (P0 from the integration study)

## Objective
`grep -r` and `grep -R` currently fail with `grep: invalid option -- 'r'` (exit 1). Implement
recursive directory search in the kernel `grep`, aligned black-box with just-bash 3.6.0 (the
behaviour authority), reusing the existing VFS directory walking, with fuel/work accounting and
depth and output limits.

## Scope / Guardrails
- Scope limited to the kernel `grep` command, its parity cases and tests.
- Worktree `tmp/grep-r`; commits made in `tmp/lane-clone` and delivered as a bundle.
- Zero Python. All new text in English. No AI/agent attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/grep.rs`
  - `kernel/src/cmd/parts/grep_walk.rs` (new)
  - `kernel/src/cmd/parts/mod.rs` (module registration only)
  - `test/cases/grep-r/**`
  - `test/parity/grep-r.test.mjs`
  - `test/parity/exclusions.json` (only if a divergence row is required)
  - `DIVERGENCES.md` (only if a divergence row is required)
  - `BRANCH.md` (this file, removed in the last commit)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/mod.rs` (only if a shared helper must change; declare `BRGR-EX1` first)
- **Exception process**:
  - Declare exception ID `BRGR-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/grep-r` and scope boundaries.
  - [x] Record the just-bash 3.6.0 oracle behaviour black-box (run only).
- [ ] **Lot 1 — Recursive walk in kernel grep**
  - [ ] Parse `-r`, `-R`, `--recursive`, `--include`, `--exclude`, `--exclude-dir`.
  - [ ] Walk directories reusing VFS read_dir/stat, sorted output, hidden and symlink semantics
    aligned with the oracle snapshots.
  - [ ] Lot gate: `cargo test -p sentropic-bash-kernel grep` + parity replay green.
- [ ] **Lot 2 — Parity cases and snapshots**
  - [ ] `test/cases/grep-r/*.case.json` recorded against the just-bash adapter.
  - [ ] `test/parity/grep-r.test.mjs` replaying the snapshots on the sentropic adapter.
- [ ] **Lot N — Final validation**
  - [ ] `node tools/build.mjs` release build green; size delta reported (raw + gzip, R4 panic sites).
  - [ ] Remove `BRANCH.md` in the last commit before merge.
