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
- `"snapshot": false` for kernel and kernel-test; `SZ_NO_SNAPSHOT` is gone (the shipped build is the
  no-snapshot build). `SZ_SNAPSHOT=1 node tools/build.mjs` keeps the measurement build under `tmp/snapshot-build/`.
- The ABI check requires `__restore_default` only when the core carries it; every other restore helper stays.
- The facade's restore predicate is `false` at build time, so oxc drops the probe: the shipped closure
  carries no `__restore_default` scan and no `2 ** 32`. The host cold path (`configure`, `Vfs.create`,
  `Shell.create`) is unchanged and is what every default shell now takes.
- Measured on this worktree (gzip-9, per file): kernel core 401,317 B (-4,900 B, -1.2 %) and the
  `dist/js` graph 448,800 B (-4,900 B); raw 998,831 B (-26,662 B). The image was 26,179 B.
- `kernel/src/**` untouched, so `BR-OD12-EX1` is not used.
- Tests: `test/snapshot.test.mjs`, `test/snapshot-less.test.mjs`, `test/l7a-journal-compact.test.mjs`,
  `test/abi/{drift,parity,lifetime,differential}.test.mjs`, `test/l1d-browser`, `test/l7c-shared-fs`,
  `test/sz-a9-snapshot-bench`, `test/l1b-*`, `test/l2*`, `test/l7a-vfs-kernel` all pass.
