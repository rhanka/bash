# Lot L9b — Leaf tier-1 commands, remaining groups (31 commands, 7 slices)

Lot spec for the build lanes (Room 2). Sources of authority: `spec/SPEC_EVOL_BASH_SANDBOX.md` ("EVOL":
decisions D1, D2, D4, D6, D7, D9, D13, D19, D20, D23; security invariants S2, S3, S4, S7, S10, S11; Annexes B,
D.7, E, F), `plan/PLAN_BASH_SANDBOX_V1.md` (lot L9b, sections 6 and 8) and
`spec/SPEC_STUDY_BASH_SANDBOX.md` section 3.1 (the tier-1 list). It builds on `spec/lots/L9b-1.md`, whose
sections 4.1 (command contract), 4.2 (`kernel/src/cmd/support/`) and 4.3 (`Fail::CmdLimit`) are on `main`
and are not repeated here, on `spec/lots/L7a.md` (`VfsAccess`), `spec/lots/L8b.md` (`kernel::num`,
`kernel::format`, `kernel::base64`), `spec/lots/L10a.md` (parity recorder and replay runner) and
`spec/lots/SZ.md` with `size-budget.json` (size families and the R4 gate). Where this document and EVOL
differ, stop and raise a spec issue.

- **Lot.** L9b is batched by groups of at most six commands (PLAN section 6, item 1). `spec/lots/L9b-1.md`
  was group 1; this spec is the rest of the lot: groups 2 to 8, written as seven independent slices
  `S1` to `S7` that separate lanes build in parallel. **Size.** L9b is 8.5 points, Cheap, for about
  41 commands; this spec covers 31 of them (section 2.1).
- **Builder.** Muse Ember lanes, one lane per slice, in parallel (owner decision, 09/12: many simple
  lots to reach 80% just-bash parity quickly). **Review.** Carbon reviews the first three merged slices
  in full, then one in five, dispatched on a green `make check`.
- **Branches.** `feat/l9b-s<n>-<slug>` per slice (section 2.3), one PR per slice.
- **Outcome.** 28 new registered command names and the completion of the three pilot files `cat`, `printf`
  and `ls` that lot LA1 registered with no option grammar; four new shared support modules
  (`date_parse`, `lines`, `fs_err`, `mode_fmt`, section 4.2); 176 oracle cases in seven directories
  (`test/cases/l9b-s1/` to `test/cases/l9b-s7/`). At the exit of S7 every tier-1 leaf of section 2.1 is
  registered: 42 names in `getCommandNames()`.

## 1. Lane rules

Rules 1 to 6 of `spec/lots/L9b-1.md` section 1 apply unchanged, with rule 1 replaced by the conductor's
current lane rules: the builder writes the case files of section 6 itself and records the snapshots by
running the recorder against the just-bash adapter from outside the worktree
(`node tools/parity-record.mjs --adapter <bench-engines>/adapter-just-bash.mjs --cases test/cases/l9b-s<n>
--out test/cases/l9b-s<n>`, black box; the builder never reads the adapter or any reference source and
never edits a snapshot after recording it). A snapshot that contradicts a row tagged `ref` below is a spec
issue: stop and report it; do not adapt the row and do not re-record to make a run pass (L9b-1 section 8,
item 4).

Every behaviour below is tagged by its basis: `ref` (observed on `just-bash@3.6.0` with black-box oracle
probes recorded for this spec, 09/12-10/12, and fixed by a snapshot of section 6), `GNU` (a proposed
divergence row of section 9.1, asserted by a Group D case), `sandbox` (a limit of section 5.32 or a
proposed `sandbox` row), or `unverified` (the probe could not decide it; the first slice that records a
case on it amends this spec in its PR). A behaviour the spec does not state is a spec issue, not a choice
of the builder.

## 2. Scope

### 2.1 The 59 tier-1 names and where each one lives

Study section 3.1 lists tier 1 as these 59 names:
`echo printf cat head tail wc tee true false pwd ls mkdir rmdir rm cp mv ln touch chmod stat readlink
mktemp basename dirname env printenv which whoami hostname seq sleep date test expr sort uniq cut tr paste
rev tac nl grep egrep fgrep sed find xargs base64 yes bash sh time timeout alias unalias history help
clear`. Every name has exactly one home:

| Home | Names | Count |
|---|---|---:|
| Lot L9a-1 (hard stream) | `grep egrep fgrep sort tr expr` | 6 |
| Lot L13 | `sed` | 1 |
| Lot L9a-2 (re-entrant) | `find xargs bash sh time timeout` | 6 |
| Lot L6b-1 (grammar/state builtins) | `test alias unalias history` | 4 |
| Lot L6b-2 (simple builtins) | `true false pwd help` (`pwd` also has its LA1 kernel file) | 4 |
| **Lot L9b (this lot, "about 41", PLAN section 8)** | the 38 remaining names below | 38 |

Of the 38, `echo` arrived with L2 (flags `-n -e -E` on `main`) and needs nothing here. The other 37
split three ways.

**Covered by L9b-1, slices S1 to S3, already merged on `main`** (and therefore not specified again here):
`env` (listing form; the command form is L9b-1 slice S4, still gated on the nested dispatch interface of
lot L9a-2 — it is not part of this spec), `basename`, `head`, `tail`, `wc`, `cut`. That group also landed
what every slice below reuses: `kernel/src/cmd/support/` (`Inputs`, `wants_help`, `help`,
`unknown_option`, `invalid_bundle_opt`, `usage_error`, `limit`, `parse_count`, `Count`, `fmt_u64`,
`flush_chunks`) and `Fail::CmdLimit` (spec L9b-1 sections 4.2-4.3).

**Already registered on `main` as LA1 pilots, completed here to full parity** (the file is rewritten, the
LA1 cases keep passing, section 9.3 item 4): `cat` (slice S4), `printf` (S2), `ls` (S7). The pilot of
`grep` was completed by L9a-1; the pilot of `pwd` is left to L6b-2.

**New in this spec (28 names):** `dirname printenv which whoami hostname clear` (S1);
`seq date base64 sleep yes` (S2); `uniq tac rev nl paste` (S3); `tee` (S4);
`mkdir rmdir rm touch chmod mktemp` (S5); `cp mv ln readlink stat` (S6). Slice S7 completes `ls`.

38 − `echo` − 6 (L9b-1) = the 31 commands of this spec.

### 2.2 Why these groupings

Each slice shares one contract, so one design decision is paid once per slice, never across slices:

| Slice | Contract the slice shares |
|---|---|
| S1 | No VFS write, no file input (except the PATH scan of `which`): pure argument and environment leaves; the option-scan defect family of `dirname`/`printenv` (§9.1) |
| S2 | Thin layers over the L8b kernels (`num`, `format`, `base64`) plus the virtual clock (`seq`, `date`, `sleep`, `printf`); owns `support/date_parse` |
| S3 | Whole-input line filters on `support::Inputs` (L9b-1 §5.2); owns `support/lines` |
| S4 | The two streaming commands: chunked reads, no aggregate input cap, line state carried across chunks; `tee` is the first consumer of the write-error table |
| S5 | Create, remove and set metadata: one `VfsAccess` mutation per operand around the diagnostic table of §4.3; owns `support/fs_err` |
| S6 | Two-path transfers (`cp`, `mv`, `ln`), link reading and file metadata printing; owns `support/mode_fmt` |
| S7 | `ls` alone: operand classification, sorting, the two layouts and recursion are a medium command by themselves (SZ family `fs`, class heavy) |

### 2.3 Slice plan (one PR per slice, each at most 1 200 hand-written changed lines, tests and case files included; recorded `*.snap.json` are generated output and are reviewed as evidence, not counted)

Size deltas are gzip bytes of `dist/js/kernel/kernel.core.wasm` (`gzip -9c … | wc -c` before and after,
§7 gate 8); the cap is a stop line, not a target (section 8, item 1).

| Slice | Branch slug | Commands | New names | Flag ids | Cases | Est. lines | gzip cap |
|---|---|---|---:|---:|---:|---:|---:|
| **S1** | `feat/l9b-s1-arg-env` | `dirname printenv which whoami hostname clear` | 6 | +2 | 22 | 850 | 2 600 |
| **S2** | `feat/l9b-s2-num-time` | `seq date base64 sleep printf yes` | 5 | +9 | 34 | 1 200 | 4 500 |
| **S3** | `feat/l9b-s3-line-filters` | `uniq tac rev nl paste` | 5 | +12 | 26 | 1 150 | 3 800 |
| **S4** | `feat/l9b-s4-cat-tee` | `cat tee` | 1 | +8 | 16 | 900 | 2 300 |
| **S5** | `feat/l9b-s5-create-remove` | `mkdir rmdir rm touch chmod mktemp` | 6 | +18 | 30 | 1 200 | 5 300 |
| **S6** | `feat/l9b-s6-copy-meta` | `cp mv ln readlink stat` | 5 | +16 | 30 | 1 200 | 4 500 |
| **S7** | `feat/l9b-s7-ls` | `ls` | 0 | +11 | 18 | 1 100 | 2 800 |

Lot totals: 176 cases, +76 `cmd:flag:*` identifiers (225 → 301 when every slice is merged), at most
25 800 gzip bytes over the `main` of the day this spec merged. A slice that would exceed its line cap is
split by moving its last command to a follow-up PR of the same slice branch family (named
`feat/l9b-s<n>b-<slug>`); it is never merged over the cap.

### 2.4 Parallel build: disjoint files, shared touchpoints, merge order

`kernel/build.rs` registers every file of `kernel/src/cmd/` except `mod.rs` by reading its `SPEC` literal,
so adding a command needs **no registry edit** and seven lanes never touch the same command file. Exactly
six things are shared; each has the rule stated here and nothing else is shared:

1. **`kernel/src/cmd/mod.rs`, `COVERAGE_FEATURES.len()` literal in its test** (225 on `main` today).
   Each slice sets it to the value the registry it builds computes: `main` at rebase time plus the
   slice's own flag count of the table in section 2.3. On a rebase conflict the number is recomputed,
   never merged by hand.
2. **`kernel/src/cmd/mod.rs`, `CmdCtx` accessors.** Only two slices add one, each a one-line method with
   the exact text of section 4.4: S2 (virtual clock, for `date`, `sleep` and `printf`) and S5 (random
   source, for `mktemp`). The two methods are in disjoint places of the `impl` and combine freely.
3. **`kernel/src/cmd/support/mod.rs`, module declarations.** Four new modules (section 4.2): S2 owns
   `date_parse`, S3 owns `lines`, S5 owns `fs_err`, S6 owns `mode_fmt`. Declarations are added in module
   name order. A consumer slice (`touch` uses `date_parse`; `tee`, S6 and `ls` use `fs_err`; `ls` uses
   `mode_fmt`) that merges before the owner creates the file itself, byte-identical to section 4.2; the
   owner then drops its copy at rebase. A consumer never widens a helper: a missing case is a spec issue.
4. **Registry assertions in JS tests**: `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (the expected lists
   of `getCommandNames()` — 14 names today — plus there the `coverageFeatures()` length and the
   `names.slice(181)` flag-tail), and any other test a `getCommandNames` search finds at rebase time.
   Each slice inserts only its own names and flag identifiers (sorted positions of sections 5.33 and the
   slice table) and recomputes counts from the built registry. `test/la1-*.test.mjs` constructs restricted
