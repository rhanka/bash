# Perf: SZ OD12 — drop the kernel snapshot segment

## Objective
Apply owner decision OD12 (a): drop the snapshot segment, because the CI bench of A9 (#91) measured M1 without it at
17.2 ms against a 25 ms cap (snapshot 15.9 ms, just-bash 3.6.0 98.3 ms). Expected gain: about 4.9 KB gzip of the
package (-1.4 % of just-bash's 353 KB); expected cost: about +1.3 ms of M1 (0.175x just-bash).

## Scope / Guardrails
- Build configuration, the snapshot tooling path, and the tests that pin the snapshot.
- Branch work in worktree `tmp/sz-od12`. No AI/agent attribution (hook + CI). Zero Python. English only.
- The CI bench and the size numbers decide; no local benchmark.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `tools/components.json`, `tools/build.mjs`, `tools/abi-check.mjs`, `tools/snapshot.mjs`
  - `host/**` (restore path only)
  - `test/**`
  - `spec/lots/SZ.md` (OD12 status line only)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/src/**` except the snapshot-only export, `bench/**`, `.github/**`, `size-budget.json`
- **Conditional Paths (allowed only with explicit exception)**:
  - `kernel/src/**` snapshot restore export: `BR-OD12-EX1` if removing it is needed.
  - `kernel/src/**` ordinary setup path (configure, Vfs.create, Shell.create): `BR-OD12-EX2`, owner decision of 08/12 (merge only once new Bash() is under 0.54x just-bash without the snapshot). Rollback: revert the kernel commits; the snapshot stays dropped.

## Feedback Loop
- CI check (size, tests) and the CI bench (M1, M1c vs just-bash) on the PR.

## Plan / Todo
- [x] Turn the snapshot off for the shipped kernel; keep the build path coherent.
- [x] Adapt the tests that pin the snapshot (pages, restore entry).
- [ ] Record the measured gzip and M1 in the PR body, against just-bash.

## Result
- M2v (restore without the image): `__restore_default` is a kernel export again. It configures the
  store, creates the default volume and shell from the values the facade passes for a default
  `new Bash()`, registers both handles and packs `(shell<<32)|vfs`; `0` is the refusal, latched.
- `tools/snapshot.mjs` is gone, `SZ_SNAPSHOT` and `RESTORE_SNAPSHOT`/`hasRestore` are gone, and the
  facade restores whenever `isDefaultSnapshotConfig` holds. `SZ_NO_SNAPSHOT=1` still writes
  `tmp/no-snapshot/` for the bench. The ABI check requires `__restore_default` again and the
  image-only `__restore_preflight`/`__restore_grow` entries are removed with their Rust helpers.
- Measured on this worktree (gzip-9, per file): kernel core 401,782 B, against main's 406,217 B
  (-4,435 B) and the image build's 401,317 B; raw 999,970 B.
- Tests: `test/snapshot.test.mjs` (20/20, including the byte-identical default-shell equivalence,
  the fixed hostile two-read and caller-`precompile` cases), `test/snapshot-less.test.mjs` (4/4),
  `test/l7a-journal-compact.test.mjs` (9/9), plus `test/abi/{drift,parity,lifetime,differential}`,
  `test/l1b-*`, `test/l1d-*`, `test/l2*`, `test/l7a-*`, `test/l7c-shared-fs`,
  `test/sz-a9-snapshot-bench`, `test/sz-0b-bench`, `test/{entries,bindings,gates,pack,bundle-flatten}`,
  `test/la1-*` all pass. The timing gate is not measured here (no benchmark run).

