# Feat: L9a-2 S9 — `find` format and delete

## Objective
Extend the S7/S8 `find` in `kernel/src/cmd/find.rs` with slice S9 of lot L9a-2
(spec/lots/L9a-2.md §5, cases 40–43): `-printf FORMAT` with the §5.2 field set
(`%f %h %p %P %s %d %m %M %t`, the `%T` suffixes `Y m d H M S F T @`, `%%`),
the decoded literal escapes, width/left-align/precision padding, unknown
directive reconstruction and the width/precision cap failure; and `-delete` with the
forced post-order walk, the node-style `ENOENT`/`ENOTEMPTY` diagnostics and the
result accounting. Registering the new `cmd:flag:find:*` coverage ids. Seam:
delete after formatted print. Estimated 850 lines; stop line 0.75 KiB gzip core.

Round 3 of PR #217 starts at `76104a6249d`. Only `kernel/src/cmd/find.rs`,
`test/parity/l9a2-s9.test.mjs` and `BRANCH.md` are in scope for this fix.
Keep the S10 execution work and the existing oracle snapshots unchanged.

## Scope / Guardrails
- Scope limited to the allowed paths below; extend S7/S8, do not duplicate them.
- Bounded work on large trees: charge per entry and per format field,
  `should_yield` and resume; no panic paths; no unsafe outside `kernel/src/mem`
  and `kernel/src/glue`; do not widen `Frame` (`test/l2-limits.test.mjs` must
  pass). Deletes act only inside the sandbox VFS.
- Work and commits in local clone `tmp/lane-clone` from worktree `tmp/fix-217`;
  commits <= 150 changed lines each (case snapshots excepted), atomic,
  author/committer Fabien Antoine <fabien.antoine@m4x.org>, English, no AI
  attribution. Deliver as `tmp/lane.bundle`; do not push.
- Size: reuse existing kernel helpers (`support::mode_fmt`, `support::fmt_u64`,
  `crate::format::{process_format_escapes, format_strftime}`); report core gzip
  before/after vs `origin/main` and the R4 panic-site delta. R1 at most 49, R6 at most 21,
  R10 at most 266; never edit `size-budget.json`.
- Zero Python. All new text in English.
- Clean room: oracle behaviour only by running the bench adapter; never read
  `tmp/refs` or `tmp/bench-engines` sources.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/find.rs` and private `kernel/src/cmd/find/**`
  - `kernel/src/{cmd/mod,fiber}.rs` — only the existing
    `FindTraceStats`/`emit_find_trace` seam if a signature must follow
  - `test/cases/l9a2-s9/**`
  - `test/parity/l9a2-s9.test.mjs`
  - `test/registry/index.mjs` — find coverage flags consumed by `test/l2.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/**` (except running them), `host/**`, `packages/**`
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, WIT and build scripts
  - `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/fs.rs` (VFS internals read-only)
  - `kernel/src/format/**` (formatters read-only)
  - unrelated lots' cases/tests
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only a justified minimal
    row if a snapshot cannot be reproduced; conductor approval per spec §1.4
- **Exception process**:
  - Declare exception ID `L9a2S9-EXn` in `## Feedback Loop` before touching any
    conditional or forbidden path.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Start state: base `feat/l9a2-s8` (PR #199 `find` S8, round-2 review);
  base core gzip and R4 recorded in `tmp/REPORT.md` before changes.
- Brief line "cases under `test/cases/l9a2-s8/` and `test/parity/l9a2-s8.test.mjs`"
  contradicts the spec's per-slice ownership (§2 allowed paths). The spec wins:
  S9 owns `test/cases/l9a2-s9/**` and `test/parity/l9a2-s9.test.mjs`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Clone `tmp/lane-clone`, disk symlinks, branch scope declared.
  - [x] Rebuild `origin/main` at `a3c745b509` (770,115 B gzip, 3,593 R4 sites).
- [x] **Lot 1 — Oracle cases 40–43**
  - [x] Write `test/cases/l9a2-s9/*.case.json`; record by running the oracle adapter.
  - [x] Add `test/parity/l9a2-s9.test.mjs` modelled on `l9a2-s8.test.mjs`.
- [x] **Lot 2 — Kernel format and delete**
  - [x] `-delete`: forced post-order, VFS removal, node-style diagnostics.
  - [x] `-printf`: decoded format store, field rendering, padding, caps.
  - [x] Register both S9 flags in the shared L2 registry.
- [x] **Lot 3 — PR #217 review fixes**
  - [x] Merge `origin/main` and retain the dynamic registry checks.
  - [x] B1. Sample descendant metadata for every `%T` field, including `%T@`
    and literal suffixes. Check trace counts even on a dormant branch.
  - [x] B2. Strip the walked root from `%P` for names ending in multiple
    slashes. Preserve the display separator when the root is all slashes.
  - [x] Format fractional negative timestamps using their absolute magnitude
    with a single leading sign. Check width and truncation across the epoch.
- [x] **Lot 4 — Review validation**
  - [x] Release library tests passed in both configurations (1,466 default,
    1,512 with `test-commands`, one ignored per configuration).
  - [x] Full WASM build and 142 Node tests passed. S9 replayed five cases
    with 71 steps. All 106 directive combinations and 13 additional format
    probes matched the oracle, including metadata traces.
  - [x] R1 48/49, R3 44/61, R4 3,593/3,599 (unchanged), R5 0/6,
    R6 21/21, R10 230/266. Keeping glob compilation separate keeps
    `Find::leaf` at 5,554 bytes.
### Lot 5 — Round 2

- [x] B2. Refuse a deletion under odd negation after syntax validation and before traversal. Check nested groups, ordering and VFS effects.
- [x] B1. Apply UTF-16 padding and truncation to path fields and literal time suffixes. Check bytes at split pairs.
- [x] Sweep both classes against the oracle, rerun release and replay tests, and measure size against main and the incoming PR.
- [x] N6. Normalize unknown directives with signed zero and distinguish flagged percent conversions.
- [x] Both release suites passed (1,466 and 1,512). The full build and 142 Node tests passed, including 88 replay steps. R1 48, R4 3,593, R6 21 and R10 230 are unchanged.
- [ ] N4 follow-up. Of 360 additional probes, 358 matched. A nonempty first root and missing second root reverse two diagnostics for an allowed deletion. Controls without negation show the same ordering.
- [ ] **Owner review of the S9 stop line**. Round 2 ended at 774,785 B gzip. See Lot 6 for the current delta.

### Lot 6 — Round 3

- [x] B1. Meter directives, literals, padding and other per-entry actions. Resume inside long formats.
- [x] Pin work exhaustion, deadline, cancellation and effect ordering across yields.
- [x] Run both release suites, the full build, focused Node tests and size checks against main and the incoming PR.
- [x] Both release configurations passed (1,467 and 1,513 tests, one ignored each). All 148 focused Node tests passed, including S9's five cases and 88 steps. The 300 ms deadline and abort replay stopped at 302 and 310 ms.
- [x] Core gzip is 775,178 B, up 393 B from the incoming PR and 5,063 B from main. The 768 B threshold is exceeded by 4,295 B. No budget changes. R1 48, R4 3,593, R6 21 and R10 230 are unchanged.
