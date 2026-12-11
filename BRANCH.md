# Feat: L6b-1 slice S6 — `complete` and `compopt` builtins

## Objective
Implement slice S6 of lot L6b-1 (`spec/lots/L6b-1.md` §5.7): the `complete` and
`compopt` fiber builtins with a `Vm.comps` registry, `just-bash@3.6.0` strict
parity on Cases 44–48, plus the shared `completion.rs` option table and the
§4.7 `quote_shell_word` helper in `xform.rs` (S6 merges first on this base).

## Scope / Guardrails
- Scope limited to the S6 allowed paths below (spec §3.1, S6 row).
- Make-only workflow; branch work in worktree `tmp/l6b1-s6-complete`.
- Commits via local lane clone bundle; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/complete.rs`
  - `kernel/src/fiber/complete_tests.rs` (unit tests, spec §7 item 6)
  - `kernel/src/fiber/completion.rs` (shared §4.5 tables; S6 creates on this base)
  - `kernel/src/fiber/vm.rs` (dispatch arms for `complete`/`compopt`, `mod`
    declarations, `Vm.comps`/`Vm.comp_default` fields, `ShellState` clone
    lines, and the pipeline/substitution restore wiring the Case 48 snapshot
    requires, see Snapshot-vs-spec notes)
  - `kernel/src/fiber/xform.rs` (§4.7 `quote_shell_word` helper only)
  - `kernel/src/fiber.rs` (one `mod` line per new module, next to `mod test_builtin;`)
  - `kernel/src/fiber/fd_sched.rs` (only under exception BR06b1-EX1 below)
  - `test/parity/l6b1-s6.test.mjs`
  - `test/l6b1-s6-caps.test.mjs` (review-fix round: direct sandbox-cap tests)
  - `test/parity/exclusions.json` (Room 1: add own `pending-l6b1-s6` entries;
    implementation exit: remove only those)
  - `test/cases/l6b1/**` (Room 1 cases 44–48 and their recorded snapshots,
    delegated to this lane by the conductor brief)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `host/**`, `wit/**`, `tools/**`, `kernel/src/cmd/**`, `DIVERGENCES.md`
    (S6 registers no §9 divergence rows; Cases 44–48 are strict parity)
  - `kernel/src/fiber/syntax/**`, `kernel/src/fiber/shopt.rs` (S5-only edits)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none planned
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Snapshot-vs-spec notes (Room 1 findings; snapshot wins per spec §1)
Recorded against `just-bash@3.6.0` before code (Cases 44–48). Where the
snapshot and spec §5.7 text disagree, the implementation follows the snapshot
and this list is the spec-issue report:

1. `-p` field order is `-o`, `-A`, `-W`, `-F`, `-C` (Case 44), not
   `-o`, `-A`, `-W`, `-C`, `-F` (§5.7.3 guess).
2. `-p <names...>` stops at the first missing name (Case 44: `alpha` after
   `nosuch` is not printed); §5.7.1 says remaining names still print.
3. `-p -D` prints every spec (named in insertion order, default last);
   `-D` is ignored in print mode (§5.7.1 says it prints only the default).
4. `-r -D` deletes every spec including named ones (Case 46 -> bare `-p`
   empty); `-D` is ignored in remove mode (§5.7.1 says only the default).
5. `-E` and `-I` are accepted no-op flags: registration with names stores
   specs normally (Case 46: `-E -W ew ecmd` prints back); §5.7.1 says they
   store nothing.
6. Glued value forms do not exist: `-Wglued`, `-ofoo`, `-pW`, `-DW` are
   ignored words (no value consumed, no mode set); value options consume a
   value only as the exact two-byte words `-W` etc. (§5.7.1 bundle claim).
   Mode words are exact `-p`/`-r` only; any other dash word is ignored and
   registration proceeds. Bundled `-pr`/`-rp` is therefore an ignored word
   whose outcome is an ordinary registration of the scanned spec.
7. Separate `-p` and `-r` words: remove beats print regardless of order
   (probe: `-r -p c` deletes), not last-wins (§5.7.1 unverified row).
8. Registry isolation (Case 48): a subshell `(...)` isolates, but pipeline
   stages and `$(...)` do NOT — registrations leak out. §4.2/§5.7.1 claim
   pipeline/substitution isolation via the `ShellState` clone.
9. Bare `-p` order is insertion order (Case 44: `delta` before `alpha`),
   so `Vm.comps` is an insertion-ordered vec rather than the `KMap` named
   in §4.2. Specs are stored as rendered `-p` suffixes in a flat
   `KVec<KBytes>` of alternating name and suffix (plus one sentinel-prefixed
   suffix for `-D`): the size gate's r10 ceiling equals the base count, so
   the slice may add zero new drop-glue types, which rules out a `CompSpec`
   struct, its `Option<KBox<_>>` default, and registry tuples (each measured
   as new glue). Observable behaviour is identical. Relatedly, the registry
   is saved only at `(...)` subshell boundaries — putting it in `ShellState`
   would also isolate pipelines/substitutions, which item 8 shows the
   reference does not do. Both subshell sites share one
   `push_subshell_end` helper in `vm.rs`. Formalised below as exception
   BR06b1-EX1 (review r1 finding B2). Work accounting (review r1 finding
   B3): printing, `compopt` editing, and deletion charge work units
   prospectively before the step they pay for, and option lists are walked
   sequentially in a single pass (no repeated scans).

## Scope exception BR06b1-EX1 — `kernel/src/fiber/fd_sched.rs` (review r1 finding B2)

- **Reason**: Case 48 (`complete-scope`) pins that a `(...)` subshell isolates
  the completion registry. There are two subshell-end construction sites: the
  `vm.rs` site (allowed) and the `fd_sched.rs` site for a subshell carrying
  compound redirections (`Command::Subshell` with redirs, in `schedule_cmd`).
  Without the second site, `(complete -W x y) >file` would leak registrations
  into the parent, contradicting the recorded snapshot.
- **Impact**: 6 changed lines in one match arm — prospective `comp_cost`
  charge, clone the registry into the `SubshellEnd` payload, exactly mirroring
  the `vm.rs` site. No behaviour change outside the S6 registry.
- **Rollback**: revert the `fd_sched.rs` hunk; the `vm.rs` site alone then
  covers redir-free subshells and Case 48 fails only on its redir-carrying
  subshell steps.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and declare scope boundaries in this file.
  - [x] Baseline core size measured (raw 987484 B, gzip 399401 B at b284057f).
- [x] **Lot 1 — Room 1 oracle cases (Cases 44–48)**
  - [x] Record snapshots with the black-box oracle adapter; register
    `pending-l6b1-s6` exclusions; no S6 divergence rows exist in §9.
- [x] **Lot 2 — Shared tables and quoting helper**
  - [x] `kernel/src/fiber/completion.rs` (§4.5 stored tables) and
    `quote_shell_word` in `xform.rs` (§4.7). Measured first on the slice base
    (b284057f, raw 987484 B / gzip 399401 B): adding the tables and helper
    unreferenced changes raw size by 0 B (gzip 399359 B, within noise) —
    the compiler strips unreferenced statics; the referenced cost is in the
    Lot 3 delta. S6 raw cap is +3500 B / gzip +1300 B (spec §3).
- [x] **Lot 3 — `complete`/`compopt` implementation**
  - [x] `complete.rs` scan/storage/print/edit logic; `vm.rs` fields, clone
    wiring and dispatch arms; unit tests (spec §7 item 6: S6 >= 12; 14 landed).
- [x] **Lot 4 — Final validation**
  - [x] Parity replay green with zero failed/not-covered; remove own
    pending exclusions; narrow cargo/node tests; size gate vs `origin/main`
    (merged: already up to date at b284057f; gate passes every rule except
    no-growth-over-base, core +5099 B gzip by the gate's measure — no signed
    raise exists yet, per the conductor brief).
- [x] **Lot 5 — Review r1 fix round (findings B1–B3)**
  - [x] B3: sequential single-pass option handling; prospective work charges
    for printing, `compopt` editing, and deletion (named and clear-all).
    Direct caps tests in `test/l6b1-s6-caps.test.mjs` (5 cases, exit 126
    `maxWorkUnits` per phase); one added unit test (17 total).
  - [x] B2: exception BR06b1-EX1 declared above for `fd_sched.rs`; both
    subshell sites now share `push_subshell_end` in `vm.rs`.
  - [x] B1: implementation shrunk (rendered-suffix flat storage, index-based
    scan, in-place `compopt` edits, shared helpers, `#[inline(never)]`
    splits). Gate on merged `origin/main` (`make size`): every absolute cap
    passes (core 403502 B gzip, raw 998375 B, under cap 421847 B) and every
    rule passes (r1 35/49, r3 41/61, R4 panic sites 3466/3599, r5 0/6,
    r6 19/21, r10 266/266). Core growth over the base CI build is
    +4110 B gzip by the gate's measure (+3870 B by `gzip -9c` CLI:
    403271 B vs base 399401 B; raw +10891 B): still above the S6 slice cap
    of +1300 B gzip / +3500 B raw (spec §3), so finding B1 additionally
    needs the spec amendment or the owner raise that the finding itself
    names — neither is a lane edit (caps are never raised in this branch).
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
