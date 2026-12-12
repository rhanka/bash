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
- **Approval status (review r2, finding B2)**: still outstanding. The
  declaration above is not approval; the `fd_sched.rs` site is retained
  because the recorded behaviour requires it, and review r2 asks for
  explicit conductor approval under section 3.1. Behaviour is pinned by
  Case 48, the r2 redirected-subshell oracle case
  (`complete-scope-redir`), and a unit test, so the decision can be taken
  on evidence either way. Rollback remains the one-hunk revert above.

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
    scan, in-place `compopt` edits, shared `quote_ansi` loop for `@Q`/`@K`/
    shell-word quoting, `#[inline(never)]` splits). Shipped core is now
    403029 B gzip / 997201 B raw vs base 399401 B / 987484 B (+3628 B gzip,
    +9717 B raw by `gzip -9c` CLI; +3784 B by the gate's measure against its
    base CI build; new-function bodies +10238 B by named-core
    diff, down from +14831 B as reviewed). Every absolute budget cap and
    gate rule passes (r10 266/266, R4 delta 0). The S6 slice cap (+1300 B
    gzip / +3500 B raw over base) cannot be met within the stated
    constraints — crossing measurement: meeting it needs a further ~64%
    cut (10238 B → ≤~3900 B of new bodies), while every measured variant
    per component (unified scan, tuple storage, ShellState clone, rebuilt
    `compopt`, copy wrappers, diag arity) landed within ±5% of or worse
    than the current shapes, and even a heroic uniform 50% cut would leave
    ~+1800 B gzip. Finding B1 therefore additionally needs the spec
    amendment or the owner raise that the finding itself names — neither
    is a lane edit (caps are never raised in this branch).
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
- [x] **Lot 6 — Review r2 fix round (findings B2–B5; B1 waived by owner)**
  - [x] B4: revert the shared `quote_ansi` refactoring of `quote_value` /
    `quote_kv` in `xform.rs`; the file again differs from base only by the
    section 4.7 `quote_shell_word` helper. No scope exception is claimed.
  - [x] B3: prospective work charges in `complete.rs` for (a) the rendered
    spec bytes copied per registration target, (b) the bytes moved by
    `compopt` insert/remove `copy_within` edits, and (c) named-deletion
    name examination (charged before comparison) plus the registry bytes
    shifted by the removals (charged before mutation).
  - [x] B5: rewrite the false-positive caps test so registration provably
    completes (`registered` probe, limit calibrated between the measured
    registration cost and the printing cost); add targeted caps tests for
    multi-target registration copies, repeated large-suffix `compopt`
    toggles, and named deletion before a large entry.
  - [x] B2 behaviour: redirected-subshell registry isolation oracle case
    (`test/cases/l6b1/complete-scope-redir`) recorded from the reference
    plus a unit test through the `fd_sched.rs` site
    (`(complete -W x y) >file; complete -p y`). Formal approval of
    BR06b1-EX1 remains a conductor decision (see exception section).
  - [x] Merged `origin/main` (merge trains 1 and 2) at `b972982687` plus a
    one-line `cfg(test)` merge-resolution fix; size gate re-run on the
    merged tree with R6 kept at or below the ceiling of 21.
  - [x] Validation (r2): `cargo test` complete module 18/18 and
    `param_tests` 35/35; parity `l6b1-s6` 7/7 (including the new
    `complete-scope-redir`), `l4` 59 pass / 4 skipped, `l6a` 14 pass /
    4 skipped; caps tests 9/9. Core wasm `gzip -9c` CLI: 510484 B before
    the r2 fixes (post-merge tree) -> 510863 B after (+379 B; raw
    1271894 B -> 1273404 B). `make size` on the merged tree: every cap
    and rule passes except no-growth against the base CI build (core
    510285 B vs base 505989 B by the gate measure; the whole-slice delta
    the conductor raise covers), with R4 panic sites 3474 (delta 0),
    R6 21/21, and R10 265/266.
- [x] **Lot 7 — Review r3 fix round (finding B5 only; B1 waived, B2–B4 fixed in r2)**
  - [x] B5: multi-target caps test limit 700 -> 900. Measured smallest
    completing `maxWorkUnits`: 1015 with the per-target spec-copy charge,
    819 with `self.ch(&blob)?` hoisted out of the target loop (196 units
    saved, one charge instead of two). 900 sits between the two costs.
    Mutation verified before reverting it: under the hoisted charge the
    recalibrated test fails (exit 0, `unreachable` printed) and the other
    eight caps tests still pass.
  - [x] Merged `origin/main`: GitHub `main` at `6ba5a3ab4f` is already an
    ancestor of HEAD (merged in the r2 round), so the merge is up to date
    with no new merge commit.
  - [x] Validation (r3): caps tests 9/9 and parity `l6b1-s6` 7/7;
    `cargo test` complete module 18/18. Core wasm `gzip -9c` CLI:
    510863 B before and after (delta 0; test-only change). `make size`
    (base worktree at `6ba5a3ab4f`): every absolute cap and rule passes
    except no-growth against the base CI build (core 510285 B vs base
    505989 B by the gate measure; the whole-slice delta the conductor
    raise covers, size not a blocker in this round), with R4 panic sites
    3474 (delta 0), R6 21/21, and R10 265/266.
