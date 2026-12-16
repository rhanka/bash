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

## Errata vs first revision (review fixes; lanes S1-S7 check their work against this list)

Cross-cutting (every slice): **(E1)** `CommandSpec` has no `help` field (fields `name, kind, flags,
start`, `kernel/src/cmd/mod.rs`): help is a per-file `HELP` const printed with
`support::wants_help`/`support::help` (§4.1, §5.34); delete any `help: ""` from `SPEC` literals.
**(E2)** No cases are pre-recorded and no `pending-l9b-s<n>` entries or `V` numbers exist yet: each lane
records its own cases (§1) and its parity test file carries the local exclusion map (§2.4 item 5);
`test/parity/exclusions.json` is read-only for lanes (§3). **(E3)** The byte-identical-file rule is
dropped: the first slice to merge that needs a §4.2 module creates it, later slices rebase onto it
(§2.4 item 3). **(E4)** `VfsAccess` calls in §5 omit the leading `ctx` and the poll loop (§4.1);
constructors take `ctx` first. **(E5)** Slice gzip caps are core-delta stop lines only; SZ family fit is
the conductor's gate at name registration (§2.3, §7 gate 8), and `HELP` literal bytes are reported
separately (§8 item 1).

Round 2 (every slice): **(E6)** Group D exclusion never proves correctness: every Group D step needs an
exact positive assertion and every unaffected step needs strict replay (§2.4 item 5, §6.0 rule 6, §7
gate 2); the negative control only proves the snapshot diverges. **(E7)** `spec/lots/L9b.md` is allowed
only for the narrow `unverified` amendments of §3; a `ref` contradiction still stops the lane.
**(E8)** Except §5.34, every `ref` tag is audit-`unverified` until the owning slice commits its §6
snapshot (§1); treat it as a hypothesis at record time.

Round 3 (every slice): **(E9)** The narrow amendment of §3 covers §9.3 items 5 and 8 by name — `ls`
symlink sort keys (§5.31), `chmod -R -v` descendant display (§5.24), `cp`/`mv` basename empty-part
(§§5.26-5.27) and the now-exhaustive item-8 list; a pin outside those hunks still fails §7 gate 10.
**(E10)** Only snapshot Group D has a negative control: the two direct-only ids (§6,
`S-L9b-1`/`S-L9b-2`) have no snapshot, no key and no control, and pass only on the exact direct
assertions of §7 gate 3 with the §8 direct-only report line (§6.0 rule 7, §7 gate 2). **(E11)** A
reverse `P-L9b-16` finding (kernel accepts, reference rejects) stops the lane (§§1, 5.8.1); it joins
Group D only with architect approval in the report — never by local keying alone.

Round 4 (S2 and S7 only; S1 and S3-S6 unchanged): **(E12)** The pending Group D cases of S7 are cases
12 and 15, not case 15 alone: case 12 is Group D on true modes (`P-L9b-15`) and case 15 is Group D
(`P-L9b-14`), so both are *pending* before `B`, with row key, assertions and control all deferred, and
both must meet the post-`B` duties in full under their own row keys (§2.4 item 6, §6.7, §7 gate 2).
**(E13)** The `$SECONDS` check of case 25 requires a separate fresh shell: `sleep 90; echo $SECONDS`
is `90` only there, and never in the shell already advanced by `sleep 3661` (§6.2 case 25, §7 gate 3).

Round 5 (oracle errata; S2, S5 and S6 only — S1, S3, S4 and S7 unchanged): the snapshots those lanes
recorded from `just-bash@3.6.0` for PRs #107, #108 and #109 contradict the `ref` texts listed here and
pin the `unverified` guesses named with them. The lane code already follows the snapshots, so do not
revert code to the old words; the sections named now state the recorded behaviour and cite the case
that pins each item. **(E14)** `rmdir` diagnostics read `rmdir: failed to remove '<path>': <reason>`
and are rendered by the command itself, never through `fs_err::diag`'s `cannot remove` shape (§5.21,
case `l9b-s5/07`). **(E15)** Bare `rm -f` (no operand, `-f` given) is silent with status 0; the
`missing operand` row remains only without `-f` (§5.22, case `l9b-s5/11`). **(E16)** `touch` with no
FILE says `missing file operand`; a short `-d`/`-t` value is always the next word and bytes attached
after the letter are discarded (`-r` by the same parser shape, still `unverified`); the
missing-value text is pinned as written (§5.23, cases `l9b-s5/14`, `l9b-s5/16`, `l9b-s5/17`).
**(E17)** `chmod` with a MODE and no FILE gives the plain `missing operand`, and `-R -v` descendants
print their absolute walk keys with no operand join and no `real_path` call (§5.24, cases
`l9b-s5/21`-`l9b-s5/22`). **(E18)** `mktemp --version` prints `mktemp (just-bash) 9.4`; a given bare
template stays relative without `-p`/`--tmpdir`/`-t`, including under `-d`, `-u`, `-q` and
`--suffix`; a second template word is `too many templates`; a failed create with no template word
quotes the default `tmp.XXXXXXXXXX` (§5.25, cases `l9b-s5/25`-`l9b-s5/28`). **(E19)** `seq` compares
its endpoint with a `1e-10` tolerance in both directions, and its zero-increment error quotes the
parsed value (`'0'`), never the word as typed (§§5.7.2-5.7.3, cases `l9b-s2/04`, `l9b-s2/06`).
**(E20)** A missing `base64` wrap value gives the two option-requires-an-argument texts, not
`invalid wrap size`; `yes` quotes the invalid option's letter, not its dash (§§5.9, 5.12, cases
`l9b-s2/18`, `l9b-s2/27`). **(E21)** `printf` with no format after a consumed `-v` pair or `--` ends
at status 1; status 2 remains only for a wholly bare `printf` (§5.11, cases `l9b-s2/23`-`l9b-s2/24`).
**(E22)** The `date` strftime limits read `bash: strftime: …` through
`support::limit(ctx, "strftime", …)`, and the formatter cap is `min(maxOutputSize, maxStringLength) - 1`
(one byte reserved for the newline) (§5.8.0, §5.32 rows 5-6, cases `l9b-s2/07`, `l9b-s2/33`).
**(E23)** `cp` and `mv` with zero operands and with one operand both print
`missing destination file operand`; `mv` onto the same literal key is a silent no-op at status 0
(§§5.26-5.27, cases `l9b-s6/07`, `l9b-s6/10`-`l9b-s6/11`). **(E24)** In `cp` the row-3 source
directory test reads the followed kind (a symlink to a directory is omitted without `-r` and copied
as a link with `-r`); a directory copied onto an existing file fails with the recorded `EEXIST`
leak text, not the generic row-7 text (§5.26, cases `l9b-s6/25`, `l9b-s6/28`). **(E25)** `ln` on a
missing hard target says `failed to access`, and its create failures split by kind:
`failed to create link` (hard) against `failed to create symbolic link` (`-s`) (§5.28, cases
`l9b-s6/12`, `l9b-s6/14`-`l9b-s6/15`, `l9b-s6/27`). **(E26)** In `stat` formats `%%` never collapses
(a non-directive `%` prints and the next byte is rescanned, so `%%s` is `%` plus the size), `-c ''`
prints the default block, and a trailing `-c` is an option-requires-an-argument error (§5.30, cases
`l9b-s6/20`, `l9b-s6/24`). The §9.3 item-8 entries those pins settle are removed there.

- **S1**: E1 only (plus: the inner-slash examples of §5.1.2 are `unverified`, case 03 pins them).
  Round 2: E6-E8 only. Round 3: E9 only.
- **S2**: §5.9/`base64` limits rewritten on the real `Base64Error` variants (`WrappedLineLimit` counts
  newlines against `maxArrayElements`; `OutputSizeLimit` mapped); no `LimitExceeded` exists (§§5.9, 5.32
  rows 7-8). `date`'s closed grammar is now proposed row `P-L9b-16` with a Group D case (§§5.8.1, 6.2,
  9.1). `date` limit mapping fixed (§5.32 rows 5-6; `printf` unchanged). `sleep` grammar widened to
  `parse_f64_strict` (`.5`, `1e-3`, `+1` are legal; §5.10, case 20). `printf` gains its `HELP` const
  (§5.11). Round 2: `printf %(…)T` on `-1` follows `sleep`, on `-2` stays at shell start (§5.11,
  case 25); `-v` on a nameref is pinned by case 22 (§5.11); `seq` has no output `CmdLimit` (whole
  output, then `Fail::Output`; §5.32 row 2). Date bounds by probe: day 1-31, second 60 invalid, hour
  24 only as `24:00` (§5.8.1, cases 10-11). Round 3: case 25 is direct-only with exact
  epoch/`01:01:01`/`00:00:00`/`90` assertions and no negative control (E10, §7 gate 3); reverse date
  strings need E11 approval. Round 4: the `90` (`$SECONDS`) assertion requires a separate fresh shell,
  never the shell advanced by `sleep 3661` (E13, §6.2 case 25, §7 gate 3). Round 5: E19-E22 (its date
  second-60 report item was already in §5.8.1 since Round 2 and needs no change).
- **S3**: `lines::is_text` replaced by `lines::text_and_bom` on `support::utf8::Utf8Scan`;
  `line_bytes` takes the work callback (§4.2, §5.32 row 3). `rev` drops a text BOM, never prints or
  reverses it (§5.15). §5.32 row 1 is `maxInputBytes` with the `aggregate input size` text (case 22);
  row 2 has no command output cap in this lot. `paste`'s own reads spell out the same aggregate rule
  (§5.17.2). Round 2: case 10 uses direct byte snapshots and `wc -c`, never S2 `base64` (§6.3).
  Round 3: E9 only (its `unverified` points are now named in §9.3 item 8).
- **S4**: E3 for `fs_err` (S4 merges first ⇒ S4 creates it). Round 2: E6-E8 only. Round 3: E9 only.
- **S5**: `mktemp` file create is `create_exclusive(ctx, path, 0o600, false)` (§5.25); `chmod -R` walk
  args, its root handling and its `real_path` call fixed (§5.24). Round 2: `touch -d` shares
  `P-L9b-16` with `date` (case 15); symbolic `chmod` needs a fresh followed stat per mutation (§5.24);
  `chmod -R` depth is probed, never truncated (§5.32 row 12); `mktemp` exhaustion is status 1, not
  126 (§§5.25, 5.32 row 11). Round 3: `chmod` descendant display is amendable by name (E9);
  `touch -d` reverse strings need E11 approval. Round 5: E14-E18.
- **S6**: `copy` takes `recursive`; `symlink(link_target, link_path)` and `hard_link(existing, new)`
  argument order corrected (§§5.26-5.28); `stat %u/%g` read the shell process info, not `Stat`
  (§5.30). Round 2: same-file/self-copy compare literal normalized keys, never `real_path`
  (§§5.26-5.27); directory merge/metadata contract with row `P-L9b-17` (§5.26); traversal bound is a
  pre-flight walk, not a `transfer` counter (§5.32 row 12). Round 3: `cp` basename empty-part is
  amendable by name (E9); §7 gate 3 asserts exact mode and mtime for fresh and merged directories
  under both `cp` and `mv` (§§6.6, 7). Round 5: E23-E26.
- **S7**: E2/E3 only (fixture cases excluded locally in S7's test file, §6.7). Round 2: that pending
  exclusion expires at the post-S5/S6 replay gate (§2.4 item 6, §7 gate 2); `-R` counters are owned by
  the S7 frame (§§5.31, 5.32 row 12). Round 3: the pending set covers Group D case 15 (`P-L9b-14`,
  `ln -s`) as *pending* before `B` with row key, assertions and control all deferred, then proved in
  full after `B` (§2.4 item 6, §7 gate 2); case 13 is direct-only (E10); symlink sort keys are
  amendable by name (E9). Round 4: the pending Group D cases are 12 (`P-L9b-15`) and 15 (`P-L9b-14`),
  not case 15 alone, and both defer then prove in full as Round 3 states for case 15 (E12, §6.7).

## 1. Lane rules

Rules 1 to 6 of `spec/lots/L9b-1.md` section 1 apply unchanged, with rule 1 replaced by the conductor's
current lane rules: the builder writes the case files of section 6 itself and records the snapshots by
running the recorder against the just-bash adapter from outside the worktree
(`node tools/parity-record.mjs --adapter <bench-engines>/adapter-just-bash.mjs --cases test/cases/l9b-s<n>
--out test/cases/l9b-s<n>`, black box; the builder never reads the adapter or any reference source and
never edits a snapshot after recording it). A snapshot that contradicts a row tagged `ref` below is a spec
issue: stop and report it; do not adapt the row and do not re-record to make a run pass (L9b-1 section 8,
item 4). This stop covers a reverse `P-L9b-16` finding (kernel accepts, reference rejects, §5.8.1) with
no exception: such a string is never reclassified as Group D on the lane's own authority, and joins
`P-L9b-16` only with architect approval recorded in the report.

Every behaviour below is tagged by its basis: `ref` (claimed observed on `just-bash@3.6.0` with
black-box oracle probes for this spec, 09/12-10/12), `GNU` (a proposed divergence row of section 9.1,
asserted by a Group D case), `sandbox` (a limit of section 5.32 or a proposed `sandbox` row), or
`unverified` (no probe decided it; the owning slice pins it at record time under §3). A behaviour the
spec does not state is a spec issue, not a choice of the builder. Evidence status: the probe snapshots
behind the `ref` tags were not retained (the probe generator deletes its directory per batch; only the
help batch survives, and §5.34 was re-verified against it). Therefore, except for §5.34, every `ref`
tag below is downgraded to `unverified` for audit until the owning slice commits the section 6
snapshot that fixes it: merging this spec certifies no such row, the builder treats each as a
hypothesis at record time, and the stop-and-report rule above — not the tag — is the protection. The
date field bounds of §5.8.1 are the one re-probed exception in kind (round-2 probe snapshots retained
with the spec lane report until S2 commits cases 10-11).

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
§7 gate 8); the cap is a stop line, not a target (section 8, item 1). The caps are core-delta stop lines
only: they include the §5.34 `HELP` literals (about 10 KB raw lot-wide, reported separately per §8 item 1,
with no second usage string anywhere), and they are not the SZ family caps of `size-budget.json` (the
families are unbuilt there; family fit is checked by the conductor when it registers the names, §7
gate 8) — a slice inside its cap here is not thereby inside its future family cap.

| Slice | Branch slug | Commands | New names | Flag ids | Cases | Est. lines | gzip cap |
|---|---|---|---:|---:|---:|---:|---:|
| **S1** | `feat/l9b-s1-arg-env` | `dirname printenv which whoami hostname clear` | 6 | +2 | 22 | 850 | 2 600 |
| **S2** | `feat/l9b-s2-num-time` | `seq date base64 sleep printf yes` | 5 | +9 | 34 | 1 200 | 4 500 |
| **S3** | `feat/l9b-s3-line-filters` | `uniq tac rev nl paste` | 5 | +12 | 26 | 1 150 | 3 800 |
| **S4** | `feat/l9b-s4-cat-tee` | `cat tee` | 1 | +8 | 16 | 900 | 2 300 |
| **S5** | `feat/l9b-s5-create-remove` | `mkdir rmdir rm touch chmod mktemp` | 6 | +18 | 30 | 1 200 | 5 300 |
| **S6** | `feat/l9b-s6-copy-meta` | `cp mv ln readlink stat` | 5 | +16 | 30 | 1 200 | 4 500 |
| **S7** | `feat/l9b-s7-ls` | `ls` | 0 | +11 | 18 | 1 100 | 4 608 (owner 15/12) |

Lot totals: 176 cases, +76 `cmd:flag:*` identifiers (225 → 301 when every slice is merged), at most
25 800 gzip bytes over the `main` of the day this spec merged. Owner decision 15/12 20:1x raised the S7 cap from 2 800 to 4 608
after CI measured `ls` at +4,134 B core gzip over main (Track raise decision `01M9Y6FYRYSN4K2R83B6Z2YDN0`). A slice that would exceed its line cap is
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
   name order. Section 4.2 fixes each module's whole surface and behaviour (the `fs_err` table, the
   §5.8.1/§5.23 grammars, the line definition, §5.30's rendering) but not its body text, so there is no
   identical-file rule: the first slice to merge that needs a module creates it (the owner when it
   merges first, else the consumer — `touch` uses `date_parse`; `tee`, S6 and `ls` use `fs_err`; `ls`
   uses `mode_fmt`), and every later slice rebases onto the merged file and deletes its own copy. Once
   merged, a helper is read-only for the other slices: a missing case is a spec issue, never a widening.
4. **Registry assertions in JS tests**: `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (the expected lists
   of `getCommandNames()` — 14 names today — plus there the `coverageFeatures()` length and the
   `names.slice(181)` flag-tail), and any other test a `getCommandNames` search finds at rebase time.
   Each slice inserts only its own names and flag identifiers (sorted positions of sections 5.33 and the
   slice table) and recomputes counts from the built registry. `test/la1-*.test.mjs` constructs restricted
   shells (`forAgent`) with their own name lists and does not change.
5. **Cases, exclusions and `V` numbers.** Nothing is pre-recorded and no `pending-*` entries exist:
   each slice writes and records its own cases (§1, §6). The local exclusion map inside a slice's own
   parity test file (case id → this spec's `P-L9b-<n>`/`S-L9b-<n>` ids) suppresses only the strict
   snapshot diff for that case — the replay runner returns `excluded` without running it
   (`harness/parity/replay.mjs`), so the map alone verifies nothing and a `t.skip` is never evidence.
   Correctness of a Group D case comes from direct positive assertions in the same test file (the
   second half of the `test/parity/l9b1.test.mjs` pattern): for every mapped case the file executes
   every step script in order on `@sentropic/bash` with the case's files, cwd and limits, and asserts
   exact `stdout`, `stderr` and `exitCode` for every step (as bytes where the case captures bytes),
   plus the final `fs` state where `capture.fs` is not `false` and the `cmd:flag:*` hits where
   `capture.coverage` is set. Expected values are transcribed from §5, never from the divergent
   snapshot fields. A step whose §5 output equals its snapshot is *unaffected*: its direct assertion
   must instead assert equality with that snapshot step (strict replay of that step), and the builder
   lists the divergent step indices per case in the report (§8). No step — setup steps included — may
   be left unasserted or covered only by the negative control of §7 gate 2, which proves only that the
   snapshot diverges. Group D is never excluded through `test/parity/exclusions.json`, which no lane
   edits. The conductor maps each accepted row to a `V` number of `DIVERGENCES.md` at merge time
   (section 9.1) and moves the entry then; no lane edits that file either. The two direct-only
   sandbox ids of §6 (`l9b-s2/25`, `l9b-s7/13`) never enter this map and have no snapshot: this item
   does not apply to them, and §7 gate 3 is their whole proof.
6. **`test/cases/l9b-s<n>/` directories are per-slice** and the parity file `test/parity/l9b-s<n>.test.mjs`
   is per-slice, so a slice never skips another slice's cases (the L9a-1 pattern). Cases of one slice
   never use a command of another unmerged slice (section 6.0 rule 2), except the two fixture-creating
   needs named there (`ln -s` inside S7 cases, delivered by S6; `touch -d` inside S7 cases, delivered
   by S5). The pending set is exactly the S7 cases whose scripts contain `touch -d` or `ln -s` — at
   minimum cases 07, 09, 10, 11, 12 and 15 of §6.7, plus any tail case the builder writes with those
   words — listed by id in S7's test file under the single local key `pending-fixtures-s5-s6`. Those
   cases are *pending*, not passing, while the key is present (§7 gate 2), in Group A and Group D
   alike — cases 12 (Group D on true modes, `P-L9b-15`) and 15 (Group D, `P-L9b-14`) are the pending
   Group D cases, and both need `ln -s` to build their fixtures at all — which is
   the one exception to unconditional replay and, for a pending Group D case, to the row-key report,
   the positive assertions of item 5 and the negative control of §7 gate 2. A pending Group D case is
   neither verified nor excluded on its row key before `B`; all three are deferred with it.
   **Post-S5/S6 replay gate (mandatory).** Let `B` be the
   first `main` commit containing both S5 and S6. If S7 has not merged by `B`, the S7 lane rebases on
   `B`, deletes the pending key, and its PR may not merge until
   `node --test test/parity/l9b-s7.test.mjs` passes with no pending key: formerly pending Group A
   cases diff empty, and every formerly pending Group D case (cases 12 and 15) meets item 5 and
   §7 gate 2 in full
   (reported `excluded` on its row key, exact positive per-step assertions in the same file, and the
   confined negative control); other Group D keys and their assertions of item 5 remain throughout.
   If S7 merged before `B`, the lot stays open at `B`: the
   conductor lands a one-file integration PR (`test/parity/l9b-s7.test.mjs` only) that deletes the
   pending key, gated on the same command under the same Group A and Group D conditions; a failure is assigned by reproducer to the owning slice
   (`touch`/`ln` fixture vs `ls`) as a bugfix PR and the key stays until the rerun is green. The
   42-names lot exit of the header may not be claimed before this gate is green. The code of S7 does
   not depend on S5 or S6; the two exceptions are exactly these fixture words.

**Merge order.** Any order for code. No slice's code reads another slice's file. The order-visible
effects are the recomputed counts of item 1, the sorted insertions of item 4, and the expiry of the
pending key in item 6.

### 2.5 Out of scope

- `env` command form (L9b-1 S4, gated on L9a-2), `printenv` running a command (it has none), `xargs`-style
  re-entry anywhere, and every command of section 2.1 rows 1-5.
- Serving `HostReq::Clock` and `HostReq::Entropy` in the host driver, and the `real-clock`, `real-sleep`
  and `entropy` facade grants (EVOL D9): on `main` the driver answers both requests `denied` and the
  facade never sets those grants. `date`, `sleep` and `mktemp` are specified on the virtual clock and
  the kernel generator, with the granted path written so that lot needs no command change (sections
  5.8, 5.10 and 5.25) — wiring the driver is a later lot's work.
- Any change to the interpreter, the VM dispatch, the VFS, the host, the WIT or the facade. The coverage
  hit of a command flag is emitted by the existing dispatch (section 5.33); no command of this lot calls
  `hit_coverage`. Known VFS behaviours the commands are built on (write creates missing parents; the
  literal-key `transfer` contract of §5.26 — file mode/mtime kept, directories merged or created
  fresh, no subtree replaced wholesale; a literal path key map where a parent may be a file) are L7a
  decisions, recorded for `cp`/`mv` only as row `P-L9b-17` where a script can observe them.
- GNU options the reference does not have (for example `uniq -D`, `cat --show-nonprinting` long-tail
  spellings are present but `tac -s`, `mkdir -m`, `ls -i` are not): they fail exactly as section 5 states
  (features keep parity, L9b-1 section 9.1 rule).
- Locale and timezone databases: no command reads `LANG` or `LC_*`; `date` and every time rendering is
  UTC (EVOL D9, invariant S11; the `TZ` variable is ignored by `date`, section 5.8).

## 3. Allowed paths

Global for every slice (plus its own row below). A path not listed is read-only.

```
kernel/src/cmd/mod.rs            (only §2.4 items 1-2)
kernel/src/cmd/support/mod.rs    (only the module line of a §4.2 helper the slice owns or
                                  creates first under §2.4 item 3)
test/l1b-exec.test.mjs, test/l2.test.mjs
                                 (only §2.4 item 4)
spec/lots/L9b.md                 (only a narrow unverified amendment, below)
BRANCH.md
```

A **narrow unverified amendment** to `spec/lots/L9b.md` touches only: the `unverified` sentence(s)
§9.3 items 5 and 8 assign to the slice — by name: the `ls` symlink sort keys of item 5 (§5.31, S7),
the `chmod -R -v` descendant display path (§5.24, S5), the `cp` basename empty-part rule and its
`mv` counterpart (§5.26 row 1, §5.27, S6), and every point the item-8 list names — the §5 row and
§6 case line they belong to, that item-5 or item-8 list entry,
and one Errata line recording the pin. It replaces the `unverified` text and tag with the recorded
snapshot's text and cites the case id in the report (§8 item 4). It may never change a `ref` row,
another slice's sections, §§2-4 interfaces (this authorization included), §5.32 limits, §5.33 flag
tables or §9.1 rows; a recording
that contradicts a `ref` row or needs wider change stops the lane as a spec issue (§1) and is not
amended around. A spec diff outside those hunks fails §7 gate 10.

| Slice | Allowed paths (in addition to the global list) |
|---|---|
| S1 | `kernel/src/cmd/{dirname,printenv,which,whoami,hostname,clear}.rs`, `test/cases/l9b-s1/**`, `test/parity/l9b-s1.test.mjs`, `test/l9b-s1-*.test.mjs` |
| S2 | `kernel/src/cmd/{seq,date,base64,sleep,printf,yes}.rs`, `kernel/src/cmd/support/date_parse.rs`, `test/cases/l9b-s2/**`, `test/parity/l9b-s2.test.mjs`, `test/l9b-s2-*.test.mjs` |
| S3 | `kernel/src/cmd/{uniq,tac,rev,nl,paste}.rs`, `kernel/src/cmd/support/lines.rs`, `test/cases/l9b-s3/**`, `test/parity/l9b-s3.test.mjs`, `test/l9b-s3-*.test.mjs` |
| S4 | `kernel/src/cmd/{cat,tee}.rs`, `kernel/src/cmd/support/fs_err.rs` (only as first creator under §2.4 item 3), `test/cases/l9b-s4/**`, `test/parity/l9b-s4.test.mjs`, `test/l9b-s4-*.test.mjs` |
| S5 | `kernel/src/cmd/{mkdir,rmdir,rm,touch,chmod,mktemp}.rs`, `kernel/src/cmd/support/fs_err.rs`, `kernel/src/cmd/support/date_parse.rs` (only as first creator), `test/cases/l9b-s5/**`, `test/parity/l9b-s5.test.mjs`, `test/l9b-s5-*.test.mjs` |
| S6 | `kernel/src/cmd/{cp,mv,ln,readlink,stat}.rs`, `kernel/src/cmd/support/{fs_err,mode_fmt}.rs` (`fs_err` only as first creator), `test/cases/l9b-s6/**`, `test/parity/l9b-s6.test.mjs`, `test/l9b-s6-*.test.mjs` |
| S7 | `kernel/src/cmd/ls.rs`, `kernel/src/cmd/support/{fs_err,mode_fmt}.rs` (only as first creator), `test/cases/l9b-s7/**`, `test/parity/l9b-s7.test.mjs`, `test/l9b-s7-*.test.mjs` |

Native unit tests of a command live in its own file under `#[cfg(test)]` (the pattern of
`kernel/src/cmd/support/tests_*.rs`); a slice may instead add `kernel/src/cmd/support/tests_<slice>.rs`
plus one line in `support/mod.rs`. Read-only for this lot: `kernel/build.rs`, `kernel/src/mem/**`,
`kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
`kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`, `kernel/src/fiber/**`,
`kernel/src/fiber.rs`, every other file of `kernel/src/cmd/` (in particular the `support/` files of
L9b-1 and the command files of other slices), `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`,
`DIVERGENCES.md` and `test/parity/exclusions.json` (both conductor-owned, §2.4 item 5). No `BR<n>-EX<k>` scope exception
is expected; the one pre-authorised candidate is named in section 5.11 (`printf -v` inside a function
whose local it would have to set, if the gate there fails on `main`).

## 4. Interfaces

### 4.1 Command contract and existing helpers (on `main`, unchanged)

The contract is L9b-1 section 4.1 (`CommandSpec`, `CmdFrame`, `CmdCtx`, `VfsAccess`) with its seven rules
(one file one `SPEC`, resumable frames, `should_yield` cadence, work charging, no partial output, stdout
before stderr, byte strings). Rules 5 and 6 need two clarifications for this lot, which narrow and do not
replace them:

- **Rule 5 (no partial output)** binds every command of S1, S2, S3 and S6 and the *stdout shape* of S7:
  the command knows the full length of its stdout before the first `stdout` call. It does not bind the
  VFS effects of S4 (`tee`), S5 and S6: those are visible operand by operand (§4.3 rule 2), as they are
  in the reference, and the `fs` diff of section 6 cases records them. `cat` and `tee` stream (§4.3 rule
  3): they write stdout chunk by chunk as in the LA1 pilot, which is the one exception to rule 5, granted
  because their transformation is chunk-local and their input has no aggregate cap (L9b-1 §9.3 item 4 is
  the same exception for `cat` on `main` today).
- **Exit status aggregation** for multi-operand commands: a *usage error* (option scan, missing operand,
  a value that fails its grammar) ends the command before any operand is touched, with the status of its
  row. An *operand failure* is diagnosed, the other operands are still processed, and the final status is
  the slice's stated failure status when at least one operand failed (1 everywhere except `ls`, section
  5.31, which uses 2). Diagnostics print after the whole stdout, in operand order (rule 6).

**Help (the pattern on `main`, binding for every command of this lot).** `CommandSpec` has exactly the
fields `name, kind, flags, start` (`kernel/src/cmd/mod.rs`); there is no `help` field and none is added.
A command that answers `--help` defines one file-private constant `const HELP: &str = "<text of §5.34>";`
and its `start` begins with `if support::wants_help(&args) { return support::help(ctx, HELP); }` (the
`basename.rs`/`env.rs` pattern), except where its scan table restricts the word's position (`env` is the
model; in this lot only `mktemp` differs, §5.25). A command without help (§5.0) defines no `HELP` and
never calls `support::help`. No command embeds a second usage string.

Existing shared code the slices consume unchanged (read-only): `support::{Inputs, Dash, wants_help,
help, unknown_option, invalid_bundle_opt, usage_error, limit, parse_count, Count, fmt_u64, flush_chunks}`
(L9b-1 §4.2), `VfsAccess::{stat, exists, read_link, real_path, read_dir, walk, read_all, write_all,
create_exclusive, mkdir, remove, copy, rename, symlink, hard_link, chmod, utimes}` with `poll`/`VfsReply`
(L9b-1 §4.1, L7a), `crate::fs::{Code, Stat, Kind}`, `crate::num::{parse_f64_prefix, parse_f64_strict,
f64_to_js_string, fmt_f64_fixed}`, `crate::format::{format_strftime, civil_from_timestamp, resume_printf
…}` as already wrapped by `kernel/src/cmd/printf.rs`, and `crate::base64::{encode, decode,
encoded_output_len, Base64DecodeMode::Permissive, Base64Error, Base64Limits}` (L8b; its error texts are
section 5.9's). Limit indices come from `crate::limits::{I_INPUT_BYTES, I_OUTPUT_SIZE, I_STRING_LENGTH,
I_ARRAY_ELEMENTS}` and `crate::limits::index_of("maxLoopIterations")` etc.; no limit value is written as a
literal in a command file. `Stat` has exactly the fields `kind, size, mode, mtime_ms, dev, ino`
(`kernel/src/fs.rs`) — no `uid`/`gid`; the shell's user ids are `ctx.fiber.shell.process_info.uid` / `.gid`
(§5.30). Every `VfsAccess` constructor takes `ctx` as its first argument and is driven with `poll`
until `VfsPoll::Ready`; the calls in section 5 omit `ctx` and that loop, and name the remaining
arguments in order.

### 4.2 New shared support modules (fixed surface, one owner each)

Each module is new, small, and written once. The signatures below are the whole allowed surface; a
consumer slice that needs more raises a spec issue instead of extending. Sizes are inside the owner
slice's budget (section 2.3).

**`support/fs_err.rs`** (owner S5; consumers S4 `tee`, S6, S7) — the one place that turns a `Code` into the
words the reference uses after its `cannot <verb>` prefixes, and the three diagnostic shapes of §4.3:

```rust
use super::super::CmdCtx;
use crate::fiber::Fail;
use crate::fs::Code;

/// The reason words of a filesystem failure, `ref` (§4.2 table).
pub(crate) fn reason(code: Code) -> &'static str;
/// `<cmd>: cannot <verb> '<operand>': <reason>\n` on stderr, status `status` returned by the caller.
pub(crate) fn diag(ctx: &mut CmdCtx<'_>, cmd: &str, verb: &str, operand: &[u8], code: Code) -> Result<(), Fail>;
/// The `Fail` of a memory-class filesystem failure: `NoSpace` is a memory ceiling (S4), not a
/// diagnostic. A command writes `Err(fail_of(code))` for `NoSpace` and diagnoses every other code.
pub(crate) fn fail_of(code: Code) -> Fail;
```

| `Code` | `reason` | `Code` | `reason` |
|---|---|---|---|
| `NotFound` | `No such file or directory` | `TooLarge` | `File too large` |
| `Exists` | `File exists` | `NoSpace` | never diagnosed (`fail_of`) |
| `NotDirectory` | `Not a directory` | `Busy` | `Device or resource busy` |
| `IsDirectory` | `Is a directory` | `CrossDevice` | `Invalid cross-device link` |
| `NotEmpty` | `Directory not empty` | `ReadOnly` | `Read-only file system` |
| `Permission` | `Permission denied` | `Unsupported`, `Io` | `Input/output error` |
| `Invalid` | `Invalid argument` | `LinkLoop` | `Too many levels of symbolic links` |

**`support/date_parse.rs`** (owner S2; consumer S5 `touch`) — the single date grammar of sections 5.8 and
5.23. It contains no command name and prints nothing:

```rust
/// Parses the date grammar of §5.8.1 against `now_ms` (for the four relative keywords), as UTC.
/// `Some(ms)` is a Unix epoch millisecond value inside the JS date range; `None` is "invalid date".
pub(crate) fn parse_date_ms(text: &[u8], now_ms: i64) -> Option<i64>;
/// Parses the POSIX stamp of §5.23 (`[[CC]YY]MMDDhhmm[.ss]`) as UTC, against `now_ms` for the year.
pub(crate) fn parse_stamp_ms(text: &[u8], now_ms: i64) -> Option<i64>;
/// Days from civil (Howard Hinnant's algorithm, as `kernel::format` uses inverse): the shared
/// civil->epoch conversion both parsers and only they use.
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64;
```

**`support/lines.rs`** (owner S3) — one line index for the five whole-input filters, so `uniq`, `tac`,
`rev`, `nl` and `paste` agree byte for byte on what a line is (L9b-1 §5.5.3 carried by `cut`). It reuses
the streaming scanner already on `main` (`support::utf8::Utf8Scan`, whose `finish` returns
`(is_valid_utf8, starts_with_bom, scalar_count)`) and adds no second UTF-8 validator:

```rust
use crate::fiber::Fail;
use crate::mem::{KChunks, KVec};

/// A line is the half-open byte range `[start, end)` of the input without its `\n`; `had_nl` keeps
/// whether that `\n` was present. An empty input has no line; a final `\n` does not add a line.
pub(crate) struct LineIx { pub start: u64, pub end: u64, pub had_nl: bool }
pub(crate) fn index_lines(data: &KChunks, work: &mut dyn FnMut(u64) -> Result<(), Fail>) -> Result<KVec<LineIx>, Fail>;
/// Copies the `[start, end)` range of `data` into `buf` (clearing it first; `buf` keeps its budget).
pub(crate) fn line_bytes(data: &KChunks, ix: &LineIx, buf: &mut KVec<u8>, work: &mut dyn FnMut(u64) -> Result<(), Fail>) -> Result<(), Fail>;
/// L9b-1 §5.6 over `Utf8Scan`: `(is_text, has_bom)` for the whole input; `has_bom` is `false`
/// unless the input is text and starts with the three BOM bytes.
pub(crate) fn text_and_bom(data: &KChunks, work: &mut dyn FnMut(u64) -> Result<(), Fail>) -> Result<(bool, bool), Fail>;
```

All three read with `KChunks::read_at` in `BYTE_CHUNK` pieces (allocation failures surface as
`Fail::Mem` through `?` on the `KVec` growth, work failures propagate as the callback's `Fail`).
`index_lines` allocates its index on `data.budget()` and charges `work(1)` per piece read;
`line_bytes` charges `work(1)` per call plus `work(1)` per piece copied; `text_and_bom` charges
`work(1)` per piece fed to the scanner (§5.32 row 3). Only `rev` calls `text_and_bom`; the other four
filters treat BOM bytes as ordinary data.

**`support/mode_fmt.rs`** (owner S6; consumer S7) — mode rendering shared by `stat` and `ls`:

```rust
use crate::fs::Kind;
/// The 10-byte mode string of `stat %A`: kind char, then `rwx`/`-` for the low 9 permission bits.
/// Setuid, setgid and sticky bits are not lettered (§5.30, `ref`).
pub(crate) fn mode_string(kind: Kind, mode: u32, out: &mut [u8; 10]);
/// File-type words of `stat %F` and the long format: directory / regular file / symbolic link.
pub(crate) fn kind_words(kind: Kind) -> &'static str;
```

### 4.3 The write-side pattern (slices S4 `tee`, S5, S6)

Every mutating command of this lot is the same resumable machine; the per-command sections of §5 only
fill its tables. The frame holds the parsed options, the operands, a cursor, at most one in-flight
`VfsAccess` and the aggregate failure flag.

1. **Parse fully first.** Option scan, value grammars (mode, template, date, reference file) and operand
   counting are settled before the first VFS call; a usage error writes only to stderr and mutates
   nothing. Where a value is an operand of the filesystem (the `-r` file of `touch`), it is read before
   the first mutation too (§5.23).
2. **One operand, one `VfsAccess` chain.** Operands are processed in word order; a failure is recorded
   and diagnosed, the next operand still runs (§4.1). File operands are given to `VfsAccess` exactly as
   typed — `VfsAccess` resolves them against the cwd (an empty operand or `.` names the cwd directory,
   an operand with a NUL byte resolves like any other byte string and fails inside the VFS; the
   diagnostic always quotes the operand as typed, never a resolved or host path, S7) — unlike the read
   side, write commands do **not** pre-reject empty or NUL operands (`ref`: `mkdir ''` and `rm ''` answer
   through the VFS, with `File exists` and `Is a directory`).
3. **`stat` before you mutate, when the command's words are not the VFS's.** Some reference diagnostics
   cannot come from the VFS code alone (`rm` says `Is a directory` also for an *empty* directory, which
   `VfsAccess::remove` would simply remove). Those commands first `VfsAccess::stat` the operand with the
   `follow` flag their section states, answer the cases its table lists, and only then call the mutation.
   The two calls are not atomic and do not need to be: one exec is the only writer of its fiber.
4. **Streaming (`cat`, `tee`).** Reads go through the pilot's chunked path (`crate::fiber::io::read_file`
   with offset advance, `BYTE_CHUNK` pieces, which already covers local files, kernel mounts, host
   mounts and lazy stubs); stdin is drained from `ctx.stdin()` in `BYTE_CHUNK` pieces. A command checks
   `should_yield` per piece and charges one work unit per piece read or written. There is no aggregate
   input limit; the exec output limit is the only bound (`Fail::Output` from the channel). Line state
   (the number of the next line, blank-run state, at-start flag) is frame state, never inferred from
   chunk boundaries.
5. **Whole-input readers (S3, `base64`, `uniq`'s output form)** use `support::Inputs` with the `Dash`
   kind their section states, so the aggregate-input limit and the unreadable-operand diagnostic are
   L9b-1 §5.2's, unchanged.

### 4.4 Two `CmdCtx` accessors (the only `mod.rs` code change of the lot)

In `impl CmdCtx`, with exactly these bodies. S2 adds the first two, S5 the third:

```rust
/// The shell's virtual clock in milliseconds (EVOL D9, S11): 0 at shell creation, advanced by
/// `sleep` and by nothing else a script can observe. The `real-clock` granted path of §5.8 does
/// not use this value when the host answers.
pub fn virt_ms(&self) -> u64 { self.fiber.shell.virt_ms.get() }
pub fn advance_virt_ms(&mut self, ms: u64) {
    self.fiber.shell.virt_ms.set(self.fiber.shell.virt_ms.get().saturating_add(ms));
}
/// The shell's deterministic generator (`Shell::next_random`, the `$RANDOM` xorshift64 on a fixed
/// seed at shell creation). Draws advance the same sequence `$RANDOM` reads (§5.25).
pub fn next_random(&self) -> u64 { self.fiber.shell.next_random() }
```

`now` in §5 is always `virt_ms()` unless a section names the granted host clock. A granted clock is
read with `CmdPoll::Host(HostReq::Clock)` and answered by `Outcome::Clock { wall_ms, .. }`, a granted
sleep with `HostReq::Sleep(ms)` answered by `Completed`; the grants are tested with `ctx.grants()`
against `crate::shell::{G_REAL_CLOCK, G_REAL_SLEEP}` and an ungranted request is never emitted (EVOL D9:
the answer is produced inside the kernel). No command of this lot emits `HostReq::Entropy`.

## 5. Behavioural specification

### 5.0 Conventions

L9b-1 section 5.0 applies (word, diagnostic, `--help`, unknown option, statuses), with three additions:

- **`--help` is a per-command row, not a blanket rule.** Which commands answer `--help`, and where the
  word must stand, was probed per command and is stated in its scan table. Seven commands have no help at
  all: `whoami`, `hostname` (they ignore every word), `mkdir`, `rm`, `touch` (`unrecognized option
  '--help'`, status 1, `ref`), `seq` (the word is read as a number, §5.7) and `tac` (the word is a file
  name, §5.14). Help texts are section 5.34's.
- **Statuses.** 0 success; 1 usage error or at least one failed operand; 2 where a command's row says
  so (`printf` without a format and with a bad `-v` name, `ls` when an operand cannot be accessed —
  never for its usage errors, which are 1); 126 with the exec ended for a limit (§5.32). No command of
  this lot reproduces the GNU 125/124 usage statuses.
- **Quoting.** Operands inside diagnostics are quoted with ASCII single quotes exactly as written in
  the tables (never locale quoting, never an escaped form: an operand containing a quote or a newline
  is written raw, `ref`).

### 5.1 `dirname` (S1)

Usage: `dirname NAME...`. Pure argument computation; no stdin, no VFS. It is the twin of `basename`
(L9b-1 §5.10) and shares its proposed GNU scan (`P-L9b-1`): in the reference every word starting with `-`
is silently dropped wherever it stands, so `-z`, unknown options and a name that starts with `-` cannot
be passed (`dirname -- -a/b` answers "missing operand") and `dirname /` prints `.`.

#### 5.1.1 Word scan (`GNU`, `P-L9b-1`)

Before the scan, the `--help` rule of section 5.0 applies wherever the word stands (`ref`: `dirname /a/b
--help` prints the help). Then, from left to right until the first operand:

| Word | Effect |
|---|---|
| `-z`, `--zero` | Each output line ends with a NUL byte instead of `\n` |
| A bundle holding only `z` letters (`-zz`) | as `-z` |
| `--` | Ends the options; every later word is a NAME |
| Another UTF-8 character or invalid byte `X` in a short-option word (L9b-1 §4.1 rule 7) | `dirname: invalid option -- 'X'`, status 1 |
| Another word starting with `--` | `dirname: unrecognized option '<word>'`, status 1 |
| `-`, or a word not starting with `-` | A NAME; scanning stops, every later word is a NAME |

No NAME at all: `dirname: missing operand`, status 1 (`ref`).

#### 5.1.2 Result for one NAME (`ref`, one `GNU` row)

1. Remove every trailing `/`, giving `s`. If NAME was not empty and nothing is left, the result is `/`
   (`GNU`, folded into `P-L9b-1`; the reference prints `.` for `/` and `//`).
2. Otherwise, if `s` holds no `/`, the result is `.` (an empty NAME included).
3. Otherwise keep the bytes of `s` before its last `/`; if that leaves nothing, the result is `/`.

So `dirname //a//b` is `//a/` and `dirname a//b//` is `a/` (inner slashes are kept byte for byte —
`unverified` for these two compositions, case 03 pins them and this row is amended in that PR if the
snapshot differs), and a backslash is an ordinary byte. Each result is written in operand order
followed by `\n` (or NUL), under rule 5 with the exec output check only. Status 0.

### 5.2 `printenv` (S1)

Usage: `printenv [NAME]...`. With no NAME it prints the exported environment as `NAME=VALUE` lines in
the insertion order of `ctx.env()` — exactly the set of `env`'s listing form (L9b-1 §5.1.2), i.e. only
entries with the export attribute, arrays never part of the set. With names it prints one `VALUE\n` per
name found in that set, in operand order; a name is looked up byte for byte (`printenv A=1` looks up
`A=1`). The reference prints and lists **every** scalar variable of the shell, exported or not — the same
defect L9b-1 already corrects for `env`; this command applies that row, not a new one (`GNU`,
`P-L9b1-1`, §9.3 item 1).

Word scan (`GNU`, `P-L9b-2`; in the reference any word starting with `-` is dropped, so `printenv
--bogus` lists the whole environment and `printenv -0 NAME` prints the value with a newline): before
the scan the `--help` rule applies wherever the word stands (`ref`). Then:

| Word | Effect |
|---|---|
| `-0`, `--null` | The separator of every printed entry (a value, or a `NAME=VALUE` line) is NUL instead of `\n`; with `-0`, `-` bundles of `0` letters count too |
| `--` | Ends the options; every later word is a NAME |
| Another `X` in a short-option word | `printenv: invalid option -- 'X'`, status 1 |
| Another word starting with `--` | `printenv: unrecognized option '<word>'`, status 1 |
| Anything else, `-` included | A NAME; scanning continues, so options may also follow names |

Exit codes (`ref`): 0 when every named variable exists (or when listing); 1 when at least one named
variable does not exist — found values are still printed, nothing goes to stderr. Standard input is not
read. Output is written under rule 5 with the exec output check only; values are raw (a value holding
`\n` spans lines, exactly as `env`).

### 5.3 `which` (S1)

Usage: `which [-as] PROGRAM...`. For each PROGRAM, in operand order, print the path an exec would use.

Word scan (`ref`): before the scan the `--help` rule applies wherever the word stands. Options may be
mixed with operands; bundles are scanned letter by letter.

| Word | Effect |
|---|---|
| `-a` | Print every match, in `PATH` order (otherwise only the first) |
| `-s` | Print nothing |
| `--` (first occurrence) | Every later word is a PROGRAM |
| Another `X` in a short-option word | `which: invalid option -- 'X'`, status 1 |
| Another word starting with `--` | `which: unrecognized option '<word>'`, status 1 |
| Anything else, `-` included | A PROGRAM |

Matching (`ref` unless a row says so). The effective `PATH` is the `PATH` entry of `ctx.env()`; when it
is unset or empty it is `/usr/bin:/bin`. It is split at `:`; an empty element names nothing (it is not
the cwd). For one PROGRAM:

1. **It contains a `/`**: `VfsAccess::stat(PROGRAM, follow = true)`; a match is a node of kind `File`,
   and the printed word is PROGRAM exactly as typed (`GNU`, `P-L9b-3` — the reference finds only
   absolute operands: `which ./tool` fails where `./tool` exists in the cwd). With `-a` there is still
   only this one candidate.
2. **Otherwise**, for each `PATH` element in order, the candidate is `<element>/<PROGRAM>`; the first
   (or with `-a`, each) candidate whose `stat(follow = true)` is a `File` is printed as constructed,
   byte for byte (a trailing `/` in the element gives a double slash). No execute-bit test is made
   (`ref`: a mode-0644 file named `cat` in an early element shadows `/usr/bin/cat`, and the command
   stubs the shell lays down are mode 0644). Builtins, keywords, functions and aliases are never found
   (`which cd` fails); a custom command is found only through its stub file, exactly like a registered one.

Status: 0 when every PROGRAM matched at least once, 1 otherwise — including `which` with no PROGRAM,
which prints nothing (`ref`). Matches are discovered for every operand before any output (rule 5);
each printed path ends with `\n`. Each `stat` is one `VfsAccess` chain; a `Code::NoSpace` answer is
`Fail::Mem`, every other error simply means "not this candidate".

### 5.4 `whoami`, 5.5 `hostname` (S1)

Both ignore every word, including `--help`, option-like words and operands, read nothing, consult no
variable (`USER`, `LOGNAME`, `HOSTNAME` and `replaceEnv` do not change the answer, `ref`) and print the
shell's virtual identity (EVOL D9): `whoami` prints `user\n`, `hostname` prints `localhost\n`, status 0.
These are the reference's answers for the default process info; the kernel's `ProcessInfo` carries no
user or host name on `main`, so the words are constants of the command files. (That unknown GNU
invocations such as `whoami extra` are accepted is the reference's leniency and stays at parity, §9.2.)

### 5.6 `clear` (S1)

When any word is exactly `--help`, the help text of §5.34 is printed and the status is 0 (`ref`).
Otherwise every word is ignored and the command writes the seven bytes `ESC [ 2 J ESC [ H`
(`\x1b[2J\x1b[H`, no newline) to stdout, status 0. `TERM` is not consulted and there is no other output
form (`ref`).

### 5.7 `seq` (S2)

Usage: `seq [OPTION]... LAST`, `seq [OPTION]... FIRST LAST`, `seq [OPTION]... FIRST INCREMENT LAST`.
Prints a column of numbers. There is no `--help`: the word is read as a number like any other (`ref`).

#### 5.7.1 Word scan (`ref`)

Options are recognized wherever they stand among the operands (before, between and after numbers); the
first `--` is dropped and ends option recognition. The scan never fails on an option-like word: a word
that is not one of the forms below is simply read as a number operand (§5.7.2).

| Word | Effect |
|---|---|
| `-w` | Equal width (§5.7.3). `-w` as the only word gives "missing operand" (§5.7.2) |
| `-s` followed by another word, or a longer word starting with `-s` (`-s,`) | The separator is that word / the bytes after `-s`, taken literally (no escape reading). `-s` as the last word is itself read as a number and is invalid |

Long forms do not exist: `--separator=:` and `-f` are number operands and fail as such.

#### 5.7.2 Operands and their errors (`ref`)

After removing the options, the first three remaining words are the operands; **further words are
ignored** (`seq 1 2 3 4` prints the sequence of 1, 2, 3; this reference leniency stays at parity, §9.2).
Each kept word is parsed with `kernel::num::parse_f64_prefix` (JavaScript `parseFloat`: leading JS white
space is skipped, the longest numeric prefix wins, so `3abc` is 3, `0x10` is 0, `1e` is 1):

| Situation | stderr, status |
|---|---|
| No operand word at all | `seq: missing operand`, 1 |
| A kept word parses to `None`, or to a non-finite value (`Infinity`, an overflowing exponent) | `seq: invalid floating point argument: '<word as typed>'`, 1 — the first such word, in word order |
| Three operands and the middle one is zero (including `-0`) | `seq: invalid Zero increment value: '<parsed value>'`, 1 — the quoted text is the parsed value rendered as a JS number, so it is always `'0'` on this row, for `0.0` as for `0` (`ref`, case `l9b-s2/06`) |

With one operand FIRST is 1 and INCREMENT is 1; with two, INCREMENT is 1. Values are f64 throughout.

#### 5.7.3 Generation and formatting (`ref`)

Generate `x = FIRST`, then `x += INCREMENT` while `x <= LAST + 1e-10` (or `x >= LAST - 1e-10` for a
negative INCREMENT), in f64, with no re-association: the endpoint comparison carries that `1e-10`
tolerance, so an accumulated value that lands past `LAST` by no more than the tolerance is still
printed (`ref`, case `l9b-s2/04`: steps of `1e-10` to `3e-10` print five values and steps of `1e-12`
to `3e-12` print 104), and the values a script sees are the accumulated doubles. When
the step cannot advance `x` (`1e16 + 1 == 1e16`) or the range is huge, the iteration limit of §5.32 ends
the exec with nothing printed by `seq`.

- **Decimals.** Let `D` be the largest count of digits after the `.` in `f64_to_js_string` of the three
  operand values actually in force (FIRST, INCREMENT, LAST after defaults; no `.`, or an exponent form
  without a `.`, counts 0, digits after an `e` never count). Every value is printed with
  `kernel::num::fmt_f64_fixed(x, D)`. So `seq 1.50 2.5` prints `1.5 2.5`, `seq 1 2 5.5` prints
  `1.0 3.0 5.0`, `seq 0.000001 0.000002` prints `0.000001`, and `seq 1e-7 2e-7` prints `0` (each
  `ref`). Non-finite accumulation cannot occur (finite operands, and the iteration limit fires first).
- **Equal width (`-w`).** With the formatted strings of FIRST and LAST, let `W` be the larger count of
  integer-part digits (the bytes before `.` or at the end, sign not counted). A printed value whose
  integer part has fewer digits is zero-padded **after its sign** to `W` digits: `seq -w -100 -99`
  prints `-100`, `-099`; `seq -w -1 1` pads nothing (`W` is 1).
- **Joining.** Values are joined by the separator (default `\n`), and one final `\n` follows the last
  value, whatever the separator is (an empty separator is legal). No value, no output and no final
  newline. The whole output is built in memory first (rule 5): its length is checked by the exec output
  rule, never truncated.

### 5.8 `date` (S2)

Usage: `date [OPTION]... [+FORMAT]`. Formats one instant with `kernel::format::format_strftime` and a
trailing `\n`, always in UTC: `TZ` is never read and `-u` changes nothing (`ref` under the oracle's
process zone; `sandbox`, S11 — §9.3 item 2).

#### 5.8.0 The instant

Without `-d` the instant is "now": with the `real-clock` grant, `HostReq::Clock`'s `wall_ms`; on
`Denied`, any other outcome, or without the grant, `virt_ms()` (§4.4). This is the one place the lot is
ahead of the driver (§2.5). With `-d` the instant is `parse_date_ms` of §5.8.1 against the same "now".
Formatting calls `format_strftime(format, ms / 1000 floor-divided toward −∞, None, maxLoopIterations,
min(maxOutputSize, maxStringLength) - 1, …)` (saturating subtraction; one byte is reserved for the
trailing newline, §5.32 row 6): the sub-second part is dropped, so `date -d @-1` is
`1969-12-31 23:59:59` and a granted wall clock loses its milliseconds.

#### 5.8.1 `parse_date_ms` — the `-d` grammar (`ref` for the accepted shapes; naive fields read as UTC, `sandbox`)

A text is valid when it matches exactly one row (first match wins); anything else is invalid:

| # | Form | Meaning |
|---|---|---|
| 1 | `@` then an optional `-` then one or more ASCII digits, and nothing else | that many epoch seconds (`@0.5`, `@ 5` are invalid) |
| 2 | `now`, `today` | `now_ms` |
| 3 | `tomorrow`, `yesterday` | `now_ms` ± 86 400 000 (time of day kept; `unverified`, the probe fixed only the day) |
| 4 | `YYYY-MM-DD`, `YYYY/MM/DD` (the year is 1 to 6 ASCII digits, no sign; month and day are 1 or 2 digits) | that day at 00:00:00 UTC |
| 5 | Row 4 with `-`, followed by `T` or one space, then `HH:MM` or `HH:MM:SS`, optionally `.` plus 1 to 3 digits (milliseconds, right-padded), optionally `Z` or an offset `+HH:MM`, `-HH:MM`, `+HHMM` or `-HHMM` | that time; an absent offset is UTC; a present one is subtracted |
| 6 | `MM/DD/YYYY`, optionally followed by one space and `HH:MM` or `HH:MM:SS` | as row 4/5 without offset |
| 7 | `D Mon YYYY` or `Mon D YYYY` with an optional `,` after the day in the second form, optionally followed by one space and `HH:MM` or `HH:MM:SS` | `Mon` is the first three letters, case-insensitive, of an English month name, optionally followed by more letters of that name; as row 6 |

Field rules (round-2 probe, all rows): the month must be 1 to 12; the day must be 1 to 31 and then
**rolls over** into the next month through `days_from_civil` (2024-02-30 is 2024-03-01, 2024-02-31 is
2024-03-02, 2024-04-31 is 2024-05-01; day 32 or more — at most 99 in the 1-to-2-digit field — is
invalid in rows 4-7 alike); minutes and seconds are 0 to 59 (second 60 is invalid, no leap roll);
hours are 0 to 23, plus the single instant `24:00` (with `:00` seconds if present and no fraction — a
zero fraction there is `unverified`), which is the next day at 00:00 — any other hour-24 form and any
hour above 24 is invalid. The
resulting instant must lie in the JS date range, |ms| ≤ 8 640 000 000 000 000, or it is invalid. Every
other string — a bare time, `next day`, `+1 day`, `1 day ago`, relative chains, weekday words, two-digit
years outside row 6/7's four-digit place — is invalid (`ref` for the probed ones; the rest is the closed
grammar's). The reference's own parser is a JavaScript `Date` parse and accepts strings outside this
grammar (loose spacing, `GMT` suffixes, RFC forms, more than three fraction digits); reproducing it is
out of scope, so every such string answers "invalid date" here — an intended divergence, proposed row
`P-L9b-16` (§9.1), asserted by its Group D cases (§§6.2, 6.5). That forward direction (reference
accepts, this grammar rejects) is the pre-authorized scope of the row. The reverse direction is not:
the bounds above were tightened so no known kernel-accepts/reference-rejects string remains (day above
31 and second 60 now reject on both sides), so a §6 recording that finds another such string
contradicts a `ref` field-bounds row and stops the lane as a spec issue (§1). The lane reports the
reproducer and does not key it, re-record it or add it as a Group D step on its own authority. Only
with architect approval, recorded in the report (§8), may such a string be reclassified as a
`P-L9b-16` Group D step (with its §2.4 item 5 assertions and §7 gate 2 control); without that
approval the grammar or the bounds row is fixed by spec amendment first, and the case stays strict
until then. This row also governs `touch -d`, which shares
`parse_date_ms` (§5.23 keeps its own `P-L9b-11` for the `@`/`-t`/`-r` behaviour on top of it).

#### 5.8.2 Word scan and output forms (`ref`)

The `--help` rule runs first (`support::wants_help`): when any word is exactly `--help`, even where a
`-d` value is expected, the help is printed and nothing else is examined (`ref` pattern of L9b-1 §5.0).
Then every word is examined from left to right.

| Word | Effect |
|---|---|
| `-d` followed by another word, a longer word starting with `-d`, `--date=STRING`, `--date` followed by another word | The date text is that word / the part after `-d` or `=`. The last `-d` wins |
| `-d` or `--date` as the last word | The date text is empty and therefore invalid |
| `-u`, `--utc` | Accepted, no effect |
| `-I`, `--iso-8601` | The output form is ISO (`%Y-%m-%dT%H:%M:%S+0000`) |
| `-R`, `--rfc-email` | The output form is RFC (`%a, %d %b %Y %H:%M:%S +0000`) |
| A word starting with `+` | The FORMAT is the word without the `+`; the last such word wins. A bare `+` selects the default format |
| Any other word starting with `--` | `date: unrecognized option '<word>'`, status 1, at once |
| Any other word starting with `-` and longer than one, not beginning with `-d` | Scanned letter by letter after the dash (`d`, `u`, `I`, `R` accepted; a `d` consumes the rest of the word, or the next word, as its value); the first other letter `X` gives `date: invalid option -- 'X'` (one byte quoted, the bundle form of §5.0), status 1, at once. So `-Iseconds` fails on `s` |
| Anything else (including `-` alone and words not starting with `+`) | Ignored (`date foo` prints the current time, `ref`) |

After the scan: an invalid date text gives `date: invalid date '<text as typed>'`, status 1. Otherwise
the chosen format is used: FORMAT when given, else the `-I` form when selected (it beats `-R` when both
are given — `unverified`, the probe never combined them), else the `-R` form, else the default
`%a %b %e %H:%M:%S UTC %Y` with the literal word `UTC`. Unknown `%` directives and a trailing `%` are
printed literally by the strftime kernel (`ref`). Status 0. `format_strftime` is called directly (not
through `printf`'s wrapper) with the work closure of the `printf.rs` pattern (a flag records a
`charge_work` failure, which wins as `Fail::Work`); its `FormatLimitKind` results map as §5.32
rows 5-6 state, and `FormatLimitKind::Mem` is `Fail::Mem`. No other variant can arise from
`format_strftime`.

### 5.9 `base64` (S2)

Usage: `base64 [OPTION]... [FILE]...`. A thin shell over `crate::base64` (L8b), which owns the alphabet,
the permissive decoder and the three size limits; this command owns only the scan, input acquisition and
the error mapping below.

Word scan (`ref`): the `--help` rule of §5.0 first. Then left to right; after the first `--` every word
is a FILE. Bundles are scanned letter by letter; a `w` takes the rest of the word, or the next word, as
its value. GNU's `-i` does not exist (the decoder is always permissive).

| Word | Effect |
|---|---|
| `-d`, `--decode` | Decode instead of encode (the wrap value is then ignored, `ref`) |
| `-w COLS`, `-wCOLS`, `--wrap=COLS`, `--wrap COLS` | Wrap encoded lines after COLS characters; 0 disables wrapping. Default 76 |
| `-w` with no following word (also at the end of a bundle) | `base64: option requires an argument -- 'w'`, status 1, nothing read (`ref`, case `l9b-s2/18`) |
| `--wrap` with no `=` value and no following word | `base64: option '--wrap' requires an argument`, status 1, nothing read (`ref`, same case) |
| A COLS that is not a finite `parse_f64_prefix` value, or is below 0 | `base64: invalid wrap size`, status 1, nothing read. A valid value is truncated toward zero (`1.5` wraps at 1), `ref` |
| Another `X` in a short-option word | `base64: invalid option -- 'X'`, status 1 |
| Another word starting with `--` | `base64: unrecognized option '<word>'`, status 1 |
| Anything else | A FILE; `-` names standard input |

Inputs go through `support::Inputs` with `Dash::Stdin` (§4.3 rule 5). **All operands form one stream**:
the readable inputs are concatenated in operand order and encoded or decoded once; when at least one
operand is unreadable, nothing is written to stdout, the diagnostics of L9b-1 §5.2 are written for each
unreadable operand, and the status is 1 (`ref`; GNU takes at most one FILE — this stays at parity,
§9.2). The kernel is called with `Base64Limits { max_string_length, max_output_size,
max_array_elements }` read from `ctx.limits().vals[I_STRING_LENGTH]`, `[I_OUTPUT_SIZE]` and
`[I_ARRAY_ELEMENTS]`, each saturated into `usize`, and with a `work` closure of the `printf.rs` pattern
(a flag records a `charge_work` failure, which wins as `Fail::Work`; the kernel charges one unit per
1 024 bytes it processes), plus the `Inputs` acquisition units of L9b-1 §4.2. The wrap value is the
truncated f64 cast with `as usize` (saturating).

The concatenation is flattened into one contiguous buffer for the kernel's slice API; the aggregate
input limit of `Inputs` has already bounded that copy. When encoding, the command first runs the
kernel's own gate arithmetic on the summed input length, so a refusal never pays the copy: with
`(total, newlines) = encoded_output_len(len, wrap)` (`None` is `Fail::Mem(MemError::Overflow)`) and
`encoded = total - newlines`, in this order — `newlines > maxArrayElements`, then
`encoded > maxStringLength`, then `total > maxOutputSize` — mapped by the table below. The kernel
repeats the same gates inside `encode`; both paths give the same refusal. When decoding there is no
pre-check (the kernel's estimate needs its first pass over the bytes): flatten, then `decode` in
permissive mode, whose own gates fire before it allocates its output. Every `Base64Error` maps exactly
once (`support::limit(ctx, "base64", what, limit as u64, bytes, name)` unless a row says otherwise):

| `Base64Error` | `what` | `bytes` | limit name |
|---|---|---|---|
| `WrappedLineLimit { limit }` (newline count over the limit) | `wrapped line` | false | `maxArrayElements` |
| `EncodedSizeLimit { limit }` | `encoded size` | true | `maxStringLength` |
| `DecodedSizeLimit { limit }` | `decoded size` | true | `maxStringLength` |
| `OutputSizeLimit { limit }` | `output size` | true | `maxOutputSize` |
| `FuelExhausted` | — | — | `Fail::Work` |
| `Mem(e)` | — | — | `Fail::Mem(e)` |
| `InvalidInput` | — | — | `base64: invalid input`, status 1 (unreachable in permissive mode; mapped so the match is total) |

Encoding of an empty stream writes zero bytes (no newline); with wrapping, a final `\n` ends the last
line, without it (`-w 0`) there is no trailing newline at all (`ref`, both are the kernel's own
output). Decoding never errors on the text itself (permissive mode: non-alphabet bytes ignored, final
2- or 3-char group decoded, a lone trailing char dropped).

### 5.10 `sleep` (S2)

Usage: `sleep NUMBER[SUFFIX]...`. Advances the virtual clock by the sum of the intervals — and, with the
`real-sleep` grant, also waits. The `--help` rule of §5.0 applies first; every other word is an interval
(there are no options: `--bogus` and `-x` are bad intervals, not options, `ref`).

| Situation | stderr, status |
|---|---|
| No word | `sleep: missing operand`, 1 |
| A word whose number part does not parse (below), or parses to a negative or non-finite value | `sleep: invalid time interval '<word as typed>'`, 1 — the first bad word; **no interval is waited** (every word parses before any waiting) |

A word is `NUMBER` plus at most one trailing suffix letter from `s m h d` (lowercase only): when the
last byte is one of those letters it is the suffix and the rest is `NUMBER`, otherwise the whole word
is `NUMBER` with the `s` factor. `NUMBER` is read with `kernel::num::parse_f64_strict` (JavaScript
`Number`): a leading `+`, a leading `.` and an exponent are legal (`.5`, `1e-3`, `+1` and `0.` all
parse, `ref`), and the value must be finite and at least 0. An empty `NUMBER` (the empty word, or a
bare suffix letter) is invalid even though `parse_f64_strict` reads empty as 0, and so are `Infinity`
and any negative value. The value of a word is that number times 1, 60, 3 600 or 86 400 seconds. The
total is summed in f64 and converted once: `ms = floor(total_seconds × 1000)` saturating into `u64` (a
total at or beyond 2^64 ms saturates). Then, with `G_REAL_SLEEP`, one `CmdPoll::Host(HostReq::Sleep(ms))`
is emitted: `Completed` continues; `Denied` or any other outcome also continues (the embedder refused;
the reference's own `sleep` host hook may be absent, which is not a script error). In all cases
`advance_virt_ms(ms)` runs and the status is 0. `sleep 0` and `sleep 0.0001m` are both legal.
`$SECONDS` and `date` observe the advanced clock from the same exec onwards.

### 5.11 `printf` (S2, completion of the LA1 pilot)

The pilot on `main` already formats through `kernel::format` (`resume_format_escapes`, `resume_printf`)
with the right limits; **its formatting semantics, exit codes and stderr texts do not change**. This
slice adds exactly four things, all inside `kernel/src/cmd/printf.rs`:

1. **Flags**: `SPEC.flags` becomes `&["-v"]` (it is `&[]` on `main`).
2. **`--help`**: a `const HELP: &str` with the §5.34 `printf` text, checked first in `start` with
   `support::wants_help`/`support::help` (§4.1) — before the empty-args usage row, so `printf --help`
   and `printf '%s' --help` both print the help (`ref`).
3. **Virtual now**: `PrintfOpts.now_sec` becomes `(virt_ms() / 1000) as i64` (it is the literal 0 on
   `main`; `start_sec` stays 0, the shell's start on the virtual clock), so `%(…)T` on `-1` follows
   `sleep` and `-2` stays at the shell start (the L8b §6.1 wiring the pilot skipped).
4. **`-v var`**: when the first word is exactly `-v`, the second word is the variable name and the third
   is the format; the formatted output is assigned instead of written to stdout. A `--` may stand
   instead of, or after, the `-v var` pair (`printf -- FORMAT`, `printf -v var -- FORMAT`); `-v` is an
   option only in that leading position — a first word `-x` is a format. Errors, in this order:
   - `-v` with no second word: `printf: -v: option requires an argument`, status 1.
   - The name is not a shell identifier (`[A-Za-z_][A-Za-z0-9_]*` byte-wise):
     ``printf: `<name>': not a valid identifier``, status 2 (the backquote-apostrophe quoting is the
     reference's own here).
   - No format after a consumed `-v` pair or `--` (`printf -v name`, `printf --`,
     `printf -v name --`): the usage line with status 1 (`ref`, cases `l9b-s2/23` and `l9b-s2/24`).
     Only a wholly bare `printf` (no word at all) keeps the pilot's no-format status 2, same usage line.
   - The name is read-only (`ctx.fiber.is_readonly(name)`): `printf: <name>: readonly variable`,
     status 1, and the variable is unchanged. This is checked after formatting, before assigning.

   Assignment is one `ctx.env().set(name, &bytes, exported)` where `exported` is the named entry's
   current export flag (`false` for a new name) — deliberately the plain env set, not the VM's
   attribute-applying assignment helpers (which would evaluate `declare -i` values and write array
   element 0, both contrary to the probed rows below), and with no nameref chase in the command: the
   named entry itself is set, whatever attributes it carries (`unverified` in its observable effect —
   through-write to the target, retargeting, and plain replacement are distinguished by the nameref
   step of case 22, which prints the nameref, its target, and `declare -p` of the name; no §9.1 row
   covers a mismatch, so a snapshot that shows a chase stops the lane as a spec issue, §1). Stderr of the formatting step is still written, the
   status is the formatting status (0 or 1 as today), and the exec output check counts only the stderr
   part. This reproduces the probed scope behaviour by construction: a function local is the same env
   slot the VM shadow-saves (so `out:` stays `global`), a pipeline stage's assignment dies with the
   stage, an array of the same name is untouched (`${a[0]}` keeps its value while `$a` reads the new
   scalar), and declare-attribute arithmetic is not applied (`declare -i` stores `2+3` literally) —
   each `ref`, each a gate case of section 6.2. Should the function-local case fail on `main`, the
   slice raises a spec issue with the pre-authorised candidate of section 3 (a bounded
   `Fiber::assign_from_command` helper) instead of routing around it.

### 5.12 `yes` (S2)

Usage: `yes [STRING]...`. Word scan (`ref`): the `--help` rule of §5.0 first; then the first `--` ends
options, any other word starting with `--` is `yes: unrecognized option '<word>'` and any other word
starting with `-` and longer than one byte is `yes: invalid option -- '<letter>'` (the bundle form
of §5.0 quoting the first letter after the dash; `ref`, case `l9b-s2/27`: `-n` quotes `n`), both status 1, no output. The remaining words, joined
by one space, form the line; with none the line is `y`.

Let `L` be the line length plus 1 (for its `\n`), `C = min(maxOutputSize, maxStringLength)` and
`N = min(maxLoopIterations, C / L)` with integer division (`ref` — the reference's own help states this
stopping rule, and its `$SECONDS`-free pipeline model makes it the observable one):

- `N == 0` (the line alone exceeds `C`): the limit of §5.32 row 10 ends the exec.
- Otherwise the output is the line repeated `N` times, checked once by the exec output rule
  (`out_len_ok(N × L)`, which is where an earlier command's output makes it fail with `Fail::Output`,
  `ref`), then written in `BYTE_CHUNK` pieces. Status 0 — reaching `maxLoopIterations` lines is normal
  termination, not an error.

### 5.13 `uniq` (S3)

Usage: `uniq [OPTION]... [INPUT [OUTPUT]]` (`GNU` skeleton, `P-L9b-4`: the reference reads a second
operand as another input — `uniq in out` where `out` exists silently filters both files, and where it
does not, errors and prints nothing). Adjacent equal lines collapse to runs; the first line of a run is
the printed one.

Word scan (`ref`): `--help` rule first; then left to right, the first `--` ends options, bundles are
scanned letter by letter, options may follow the input operand (anything that is not an option word is
an operand; a third operand is rejected, below).

| Word | Effect |
|---|---|
| `-c`, `--count` | Prefix each printed line with its run count (§5.13 output) |
| `-d`, `--repeated` | Print only runs of length at least 2 |
| `-u`, `--unique` | Print only runs of length 1 |
| `-i`, `--ignore-case` | Compare lines after Unicode case folding (the reference folds by JavaScript `toLowerCase`: `ref`, pinned by S3 cases 23 and 27 — `É`/`é` and the `İ` expansion fold together, and `Σ` follows the Final_Sigma context (word-final `ς`, medial `σ`); invalid UTF-8 falls back to ASCII folding per byte) |
| Another `X` in a bundle (`-D`, `-f`, `-s`, `-w` included) | `uniq: invalid option -- 'X'`, status 1 |
| Another word starting with `--` | `uniq: unrecognized option '<word>'`, status 1 |

Operands: none (stdin to stdout), INPUT, or INPUT OUTPUT. A third operand: `uniq: extra operand
'<third>'`, status 1, nothing read or written (`GNU`, part of `P-L9b-4`). `-` as INPUT names stdin; `-`
as OUTPUT names stdout (`GNU`). INPUT is acquired through `support::Inputs` (`Dash::Stdin`, one
operand) fully **before** OUTPUT is touched, so `uniq f f` filters in place; an unreadable INPUT gives
the §5.2 (of L9b-1) diagnostic and status 1. When `-d` and `-u` are both given, `-d` wins in either
order (`ref`).

Output: every selected line is written followed by `\n`, even a final line that had none (`ref`); with
`-c` the line is prefixed by the count right-aligned in a field of width 4 (growing past 9999) and one
space. Without OUTPUT this goes to stdout under rule 5; with OUTPUT the same bytes go to
`VfsAccess::write_all(OUTPUT, data, append = false, auto_parents = true, mode = None, mtime = None)`
and stdout is empty; a write failure is diagnosed with `fs_err::diag(ctx, "uniq", "write", OUTPUT, code)`
and the status is 1 (`GNU` diagnostic form: `<cmd>: cannot write '<operand>': <reason>`). Status 0
otherwise.

### 5.14 `tac` (S3)

Usage: `tac [FILE]...`. Prints each input's lines in reverse order (GNU skeleton, `P-L9b-5`: the
reference processes only its **first** operand — `tac a b` prints `a` reversed and ignores `b`, and a
later unreadable operand raises nothing). There are no options at all: every word is a FILE (`-s`, `--`
and `--help` are file names and are diagnosed as missing files, `ref`), except `-` which names stdin.
Inputs go through `support::Inputs` with `Dash::Stdin`; an unreadable operand gives its §5.2
diagnostic, the rest are still printed, final status 1 (`GNU`; with the reference's first-operand rule
this row has no observable reference counterpart beyond it). Each input is processed on its own: its
lines (`support/lines`) in reverse order, every printed line followed by `\n` — so an input without a
final newline gains one on its first printed line (`ref`). No operand reads stdin once.

### 5.15 `rev` (S3)

Usage: `rev [FILE]...`. Reverses each line of each input and prints it. Word scan (`ref`): `--help`
rule first; then the first `--` ends the options (pinned by S3 case 11: `rev -- f1` reverses `f1`), a
word starting with `--` is `rev: unrecognized option '<word>'` and any other word starting with `-`
and longer than one is `rev: invalid option -- '<rest>'` with the whole rest after the dash quoted
(`rev -xy` fails on `xy`; pinned by an S3 probe recording), status 1. `-` and every other word is a FILE,
`-` naming stdin. Inputs go through `support::Inputs` with `Dash::Stdin`; an unreadable operand gives
the §5.2 diagnostic and status 1, the others still print (`GNU`, `P-L9b-6`: the reference cancels the
whole stdout on one bad operand and reports it as an `ENOENT … open '<resolved path>'` message that
leaks the resolved path, S7).

Reversal: the line **without** its `\n` is reversed, the `\n` is re-attached exactly when the input line
had one — an unterminated final line stays unterminated (`ref`). Each input is classified once with
`lines::text_and_bom` (§4.2). On a *text* input reversal is by Unicode scalar value (the bytes of each
scalar unchanged; a combining mark therefore leaves its base letter, `ref`), and a leading U+FEFF is
**dropped**: when `has_bom` the first line's range starts three bytes later, so the BOM is neither
reversed nor printed (L9b-1 §5.6, where `cut -c` neither numbers nor writes it) — an input of only
`BOM\n` prints one empty line, and a bare `BOM` prints nothing. On a *bytes* input reversal is by byte
and every byte is written unchanged, BOM bytes included (`GNU`, `P-L9b-7`: the reference decodes as
UTF-8 with replacement, so a `0xff` byte comes back as three bytes and `0x80` as U+FFFD — the same
corruption family as `P-L9b1-13`). Lines are reversed in a per-line buffer filled by `line_bytes`
(charges of §4.2); a `\r` is an ordinary byte or scalar.

### 5.16 `nl` (S3)

Usage: `nl [OPTION]... [FILE]...`. Numbers the lines of all inputs as one sequence (the counter carries
across operands, `ref`); there is no header/body/footer section logic — lines of `\:\:\:` shapes are
ordinary lines and the GNU `-h`, `-f`, `-d`, `-p`, `-l` options are invalid (`ref`, parity list §9.2).

Word scan (`ref`): `--help` rule first (the help text lists no `--help` line but answers it). Then left
to right, options and operands mixed, first `--` ends options; in a bundle, the first of `b n w s v i`
consumes the rest of the word or the next word as its value. A missing value reads as the empty string
and fails its row below (the `head` last-word rule, no separate "requires an argument" message exists).

| Word | Effect |
|---|---|
| `-b STYLE` | Body style: `a` number every line, `t` number non-empty lines (the default), `n` number none |
| `-n FORMAT` | Number format: `ln` left-aligned, `rn` right-aligned (default), `rz` right-aligned zero-filled |
| `-w WIDTH` | Number field width (default 6) |
| `-s SEP` | Separator written after the number field (default one TAB; may be empty or long) |
| `-v START` | First number used (default 1; may be negative) |
| `-i INCR` | Increment per numbered line (default 1; may be 0 or negative) |

Validation, after the scan, in this order, each `ref` (status 1, nothing read):

| Value | Rule | stderr |
|---|---|---|
| STYLE not in `a t n` | exactly those three strings | `nl: invalid body numbering style: '<value>'` |
| FORMAT not in `ln rn rz` | | `nl: invalid line numbering format: '<value>'` |
| WIDTH | a finite `parse_f64_strict` integer at least 1 (so `0`, `-1`, `abc`, `2.5` and the empty value fail; `2.5` pinned `ref` by an S3 probe recording) | `nl: invalid line number field width: '<value>'` |
| START, INCR | `parse_f64_strict` integers of any sign (`-3` and `0` are legal) | `nl: invalid starting line number: '<value>'` for START, `nl: invalid line number increment: '<value>'` for INCR — both `ref`, pinned by S3 case 15 |

Any other option letter or `--` word fails with the two usual `invalid`/`unrecognized` forms, at once.

Numbering one line: the field is the decimal number (i64 arithmetic: number starts at START, adds INCR
after every **numbered** line) rendered in `WIDTH` columns — right-aligned with spaces, left-aligned, or
right-aligned with zeros after the sign (`rz` of a negative is `-00…`: the sign counts in the width);
a number wider than WIDTH is printed in full. Unnumbered lines print `WIDTH` spaces. Then SEP, then the
line, then `\n` exactly when the input line had one (`ref`, the `rev` rule). Inputs run through
`support::Inputs` with `Dash::Stdin`; unreadable operands are GNU-handled (`P-L9b-6`, the same row as
`rev`): printed inputs keep their numbers (a failed operand contributes no lines and does not move the
counter), status 1.

### 5.17 `paste` (S3)

Usage: `paste [OPTION]... FILE...`. With **no FILE** it is a usage error — stderr is exactly
`usage: paste [-s] [-d delimiters] file ...`, status 1 (`ref`; GNU would read stdin — a feature rejected
with a diagnostic, parity §9.2).

Word scan (`ref`): `--help` rule first; left to right, first `--` ends options; `-d` takes the rest of
its word or the next word, and a `-d` with no word at all gives `paste: option requires an argument --
'd'`, status 1.

| Word | Effect |
|---|---|
| `-d LIST`, `--delimiters=LIST`, `--delimiters LIST` | The delimiter cycle (§5.17.1); default is one TAB. The last `-d` wins |
| `-s`, `--serial` | Serial mode (§5.17.2) |

#### 5.17.1 Delimiters (`GNU`, `P-L9b-8`)

LIST is read as a cycle of delimiter strings: each character of LIST is one delimiter, **except** the
escapes `\n` (newline), `\t` (tab), `\\` (one backslash) and `\0` (the empty delimiter), each read as
one delimiter; a `\` before anything else is a literal backslash and the next character stands on its
own. Characters are Unicode scalar values on a valid-UTF-8 LIST and bytes otherwise. An empty LIST gives
the single empty delimiter. (The reference reads raw characters only, so `-d '\t'` separates with a
backslash and then a `t`.) In parallel mode the cycle restarts at each output line and advances one step
per column gap; in serial mode it advances per line gap and restarts for each input.

#### 5.17.2 Joining

Inputs are **not** acquired through `support::Inputs`: `-` operands share stdin as one line stream, so
`paste` reads each file operand itself with `VfsAccess::read_all`, replicating the `Inputs` rules of
L9b-1 §4.2 exactly: empty and NUL-containing operands are unreadable before any read; each read's
`max_bytes` is `maxInputBytes - aggregate` (file bytes only, stdin uncounted); a `Code::TooLarge`
answer is `Err(support::limit(ctx, "paste", "aggregate input size", maxInputBytes, true,
"maxInputBytes"))` (§5.32 row 1); `Code::NoSpace` is `Fail::Mem`; work is charged as `Inputs` charges
it: one unit per operand before its read, the read length in `BYTE_CHUNK` units (ceiling division)
after it, and the stdin length likewise, once, when the queue is taken. It holds the stdin lines as
one queue. Any unreadable file operand cancels all output: only its diagnostic
(`paste: <operand as typed>: No such file or directory`, one per bad operand, in order) and status 1
(`ref`; a missing column has no meaning, §9.2).

- **Parallel mode**: let each operand contribute its lines (`support/lines`); a `-` operand contributes
  **one line per row**, drawn from the shared queue in operand order within the row (so `paste - -`
  pairs the stdin lines: `1<TAB>2`, `3<TAB>4`, and a single `-` simply echoes its lines). Rows run to
  the longest operand; a row joins one cell per operand with the delimiter cycle, a drained operand
  contributing an empty cell, and ends with `\n`. A final line without `\n` is still a line; an empty
  input has no lines.
- **Serial mode**: each operand in order contributes one output line: its lines joined by the delimiter
  cycle, then `\n`. A `-` operand's "its lines" are the queue lines dealt to it **the same way** as in
  parallel mode — one per round, in operand order — collected first, then joined (so `paste -s - -` on
  five stdin lines prints `1<TAB>3<TAB>5` then `2<TAB>4`, `ref`). An operand with no lines contributes
  one empty line (`unverified`).

### 5.18 `cat` (S4, completion of the LA1 pilot)

Usage: `cat [OPTION]... [FILE]...`. The pilot's streaming frame (`cat.rs` on `main`: operands in order,
`-` and absence both read stdin once, unreadable operand diagnosed as `cat: <operand>: No such file or
directory`, status 1 when any operand failed, others still printed) is kept whole; this slice adds the
option grammar, `--help`, `SPEC.flags`, and the filter state below. The operands form **one stream in
order**: line numbering, blank squeezing and the at-line-start flag carry across operands (a second `-`
gets the stdin already drained, the standing kernel rule — cases never rely on a second `-`).

Word scan (`ref`): `--help` rule first; then left to right, options and operands mixed, first `--` ends
options; unknown options fail at once with the usual `invalid option -- 'X'` (bundle letter) /
`unrecognized option '<word>'` forms and **no operand is printed** (the scan completes first, §4.3 pass
1 applies to the scan even though printing streams).

| Flag | Long form | Effect (all combine) |
|---|---|---|
| `-n` | `--number` | Number every output line |
| `-b` | `--number-nonblank` | Number only non-empty lines; overrides `-n` in either order |
| `-s` | `--squeeze-blank` | A run of adjacent empty lines prints as one empty line |
| `-E` | `--show-ends` | `$` at the end of each terminated line (before its `\n`) |
| `-T` | `--show-tabs` | A TAB prints as `^I` |
| `-v` | `--show-nonprinting` | Caret and `M-` notation for non-printing bytes (table below), except `\n` and TAB |
| `-e` | — | `-v` and `-E` |
| `-t` | — | `-v` and `-T` |
| `-A` | `--show-all` | `-v`, `-E` and `-T` |
| `-u` | — | Accepted, no effect |

Per byte, in stream order: at a line start, the number field comes first when the line is numbered —
the number right-aligned in 6 columns (growing in full) then one TAB; with `-b` an empty line gets no
field at all, with `-n` it does. `-s` suppresses a whole empty line (its number included) when the
previous printed line was empty; a suppressed line does not advance the number. `notation(b)` for `-v`:
byte `0x00..=0x1f` except TAB prints `^` + byte+64; `0x7f` prints `^?`; `0x80..=0xff` prints `M-` +
`notation(b - 0x80)` where that inner form is the plain character for `0x20..=0x7e` and the two rules
above otherwise; TAB prints as itself unless `-T`. `-E`'s `$` goes immediately before a `\n`; an
unterminated final line gets neither `$` nor a newline. The empty operand and directories are diagnosed
exactly as the pilot does (the §5.2 read-side rules of L9b-1 for `''`, a NUL byte and the empty operand
— `cat ''` answers `cat: : No such file or directory`, `ref`).

### 5.19 `tee` (S4)

Usage: `tee [OPTION]... [FILE]...`. Copies standard input to stdout and to each FILE. Streaming (§4.3
rule 4): each stdin chunk is appended to every open sink; a chunk is written to stdout and to the files
in operand order before the next chunk is read. Files are created/truncated before the first chunk
(even an empty stdin creates them, `ref`), by `VfsAccess::write_all(FILE, b"", append = -a,
auto_parents = false, mode = None, mtime = None)`, and each later chunk by the same call with
`append = true`.

Word scan: `--help` rule first (`ref`); bundles left to right, first `--` ends options; `-a` /
`--append` is the only option (`-i` and friends fail with the usual two forms, status 1, nothing
written). An operand `-` is a second copy to stdout (`GNU`, folded into `P-L9b-9`: the reference creates
a file literally named `-`).

Write failures (`GNU`, `P-L9b-9`; the reference cannot fail: its VFS creates missing parents silently
and **replaces a directory operand with a file**, destroying the subtree): when the create or a later
append of a FILE fails, the diagnostic is `fs_err::diag(ctx, "tee", "write", FILE, code)` — except when
the operand resolves to an existing directory, which is checked first with `stat(follow = true)` and
always reports `IsDirectory`. A failed file is dropped from the sink set, stdout and the other files
continue, and the final status is 1. Diagnostics are written after each chunk that produced one (stream
order), which for the recorded snapshot fields is the same as rule 6. A stdout failure is the channel's
`Fail::Output` as usual. Status 0 otherwise, including with no FILE at all (`tee` alone is `cat` of
stdin).

### 5.20 `mkdir` (S5)

Usage: `mkdir [OPTION]... DIRECTORY...`. No `--help` (§5.0: `unrecognized option '--help'`, status 1)
and no `-m`/`--mode` (an unknown option). Scan: left to right, options and operands mixed, first `--`
ends options; bundles letter by letter.

| Word | Effect |
|---|---|
| `-p`, `--parents` | Make parents as needed; an existing directory is not an error |
| `-v`, `--verbose` | On each success print `mkdir: created directory '<operand as typed>'\n` (also when `-p` found it already there, `ref`) |

No operand: `mkdir: missing operand`, status 1. Per operand:
`VfsAccess::mkdir(operand, recursive = -p, mode = None)`; a failure is diagnosed with
`fs_err::diag(ctx, "mkdir", "create directory", operand, code)` and the rest still run (§4.3). Under the
kernel's VFS this gives exactly the probed rows: existing node → `File exists` (with `-p`, an existing
non-file is a success), missing parent without `-p` → `No such file or directory`, a parent that is a
file counts as present (the L7a path-map model, `ref`). The verbose lines of all operands are stdout
under rule 6 (printed before the diagnostics).

### 5.21 `rmdir` (S5)

Usage: `rmdir [OPTION]... DIRECTORY...`. Scan as `mkdir`; the `--help` rule of §5.0 applies.
`-p`/`--parents` removes each ancestor too, `-v`/`--verbose` prints `rmdir: removing directory,
'<path>'\n` **per directory actually removed** (the operand first, then its ancestors leaf-to-root,
each as the relative path formed by dropping trailing components of the operand as typed — an absolute
operand stays absolute, `ref`). No operand: `rmdir: missing operand`, 1.

Per operand: `VfsAccess::remove(operand, recursive = false, force = false)`. Every diagnostic of this
command has the reference's own shape `rmdir: failed to remove '<path as typed>': <reason>` with the
§4.2 reason words (`ref`, case `l9b-s5/07` for a non-empty, a missing and a file operand alike): it is
not the `cannot <verb>` shape of `fs_err::diag`, so `rmdir` renders it itself from `fs_err::reason`
(and `fs_err::fail_of` for `NoSpace`). The reference diagnoses a
**file** operand as `Not a directory`, which the VFS remove of a file would not do — so first
`stat(follow = false)`: any kind other than `Dir` (a symlink included, even to a directory) is answered
with that shape and `NotDirectory` and never removed (`ref` for a
file operand; the symlink row is `unverified`). When the stat itself fails its code is diagnosed the
same way and no remove runs. Otherwise the remove runs and its code is diagnosed the same way
(`NotEmpty` ⇒ `Directory not empty`). With `-p`, after the operand itself the
machine repeats the same two calls for each ancestor (parent as typed) until one fails or none is left;
an ancestor failure is diagnosed and makes the final status 1, **including** a not-empty ancestor
(`GNU`, `P-L9b-10`: the reference silently stops at a non-empty parent with status 0). Ancestors of a
plain name (no `/`) are none; `.` stops the chain (a parent computed as `.` or `/` is not attempted,
`unverified`).

### 5.22 `rm` (S5)

Usage: `rm [OPTION]... FILE...`. No `--help` (`unrecognized option '--help'`, 1). Scan as `mkdir`.

| Word | Effect |
|---|---|
| `-r`, `-R`, `--recursive` | Remove directories and their contents |
| `-f`, `--force` | A missing operand is not an error (no other diagnostic class is suppressed: `rm -f <dir>` still answers `Is a directory`, `ref`) |
| `-v`, `--verbose` | On each success print `removed '<operand as typed>'\n` — one line per operand, even for a whole `-r` tree (`ref`) |
| `-d` | Invalid option (as any other letter). `-i` likewise: there is no interactive mode |

No operand: with `-f` given, silent with status 0 (`ref`, case `l9b-s5/11`: bare `rm -f` prints
nothing); without `-f`, `rm: missing operand`, 1 (same case, bare `rm`). Per operand, the §4.3 rule-3 shape:

1. `stat(follow = false)`. On `NotFound`: silent success with `-f`, else `fs_err::diag(ctx, "rm",
   "remove", operand, NotFound)`. Any other error than `NotFound` is diagnosed the same way.
2. Kind `Dir` and not recursive: `fs_err::diag(.., IsDirectory)` — never removed, even when empty.
3. Otherwise `VfsAccess::remove(operand, recursive, force = -f)`; its code is diagnosed the same way.

A symlink is removed itself, never followed, trailing slash or not (the operand resolves as one key in
the VFS; `ref`). Operand `.`, `..` and the empty operand resolve into the VFS like any other: `.` is the
cwd directory and answers through row 2 (`ref`: `Is a directory`). There is no refusal of `/` beyond
what these rows do (the volume root is a directory; `-r` on it is the VFS's answer).

### 5.23 `touch` (S5)

Usage: `touch [OPTION]... FILE...`. No `--help` (`unrecognized option '--help'`, 1). Scan as `mkdir`;

| Word | Effect |
|---|---|
| `-a`, `-m` | Change only the access time / only the modification time (both together = both, the default) |
| `-c`, `--no-create` | Do not create a missing file (silent, still success, `ref`) |
| `-d STRING`, `--date STRING`, `--date=STRING` | The time is `parse_date_ms(STRING, now)` (§5.8.1) instead of now |
| `-t STAMP` | The time is `parse_stamp_ms(STAMP, now)`: `[[CC]YY]MMDDhhmm[.ss]` read as UTC against the current virtual year; the §5.8.1 field bounds apply (`DD` 01-31 then rollover, `hh` as there, `mm`/`ss` 00-59) and the seconds default to 0 |
| `-r REFFILE` | The time is REFFILE's `stat(follow = true).mtime_ms` |

For a short value option the value is always the **next word**: bytes attached after the option letter
in the same word are discarded, so `-d1965-03-04` takes the following word as its date text and that
word is not a FILE operand (`ref` for `-d` and `-t`, case `l9b-s5/14`; `-r` is scanned the same way by
the same parser shape, `unverified`). The long `--date` keeps its `=` and separate forms (`ref`).
`-d`, `-t` and `-r`: the last one given wins. This is `GNU` where it counts (`P-L9b-11`): the reference
consumes `-r` and `-t` **and ignores them** (times stay "now", a missing reference file and a garbage
stamp are alike silent), and its `-d` reads `@`-numbers as JavaScript year strings (`touch -d @0` sets
2000-01-01, `@60` sets 1960). The failures of this command (status 1, nothing touched, before any VFS
call): no FILE operand → `touch: missing file operand` (`ref`, cases `l9b-s5/14` and `l9b-s5/16`); an unparseable `-d` →
`touch: invalid date format '<STRING as typed>'` (this text is the reference's own for the strings even
its parser rejects, `ref`); an unparseable `-t` → `touch: invalid date format '<STAMP>'` (same text,
`GNU` row); `-r` whose stat fails →
`touch: failed to get attributes of '<REFFILE>': <reason>` with the §4.2 reason words (`GNU` row). A
value-taking option with no following word is `touch: option requires an argument -- '<letter>'`,
status 1 (`ref`, case `l9b-s5/17` for `-d`).

Per operand (the "now" of §4.4, one time `t` computed once per invocation): `stat(follow = true)`.

- Found: `VfsAccess::utimes(operand, atime, mtime)` with `atime = t` when `-a` or neither flag is given
  else the old `mtime_ms` (the kernel's `Stat` carries no atime — the access time is unobservable
  through `stat`, §9.2), and symmetrically for `mtime`. The kernel's `utimes` follows a final symlink,
  so a dangling link creates and stamps its target — the L7a row V15 already registered for the same
  through-link writes, cited not duplicated (§9.3 item 3). A failure is `fs_err::diag(ctx, "touch",
  "touch", operand, code)`.
- `NotFound`: with `-c`, nothing happens (success). Otherwise create:
  `VfsAccess::write_all(operand, b"", append = false, auto_parents = true, mode = None, mtime =
  Some(t))` (missing parents are made, `ref`, the VFS's own write rule); its failure is diagnosed the
  same way. Any other stat error is diagnosed and the operand skipped.

### 5.24 `chmod` (S5)

Usage: `chmod [OPTION]... MODE FILE...`. The `--help` rule applies first (`ref`). Scan: left to right
until MODE is taken; `-R`, `--recursive` and `-v`, `--verbose` are options, the first `--` ends them
(MODE may then start with `-`), and the first word that is not an option word **in that position** is
MODE — so `chmod -x file` treats `-x` as a symbolic MODE (`ref`). After MODE every word is a FILE
(options before MODE only; `unverified` for options after MODE, the spec takes GNU's word-order rule of
the table: a `-v` after MODE is a file named `-v`).

MODE grammar (`ref`):

1. **Octal**: one or more ASCII digits all in `0-7` → the value read in base 8, accumulated into `u32`
   (so `12345` stores the 15-bit pattern the filesystem shows back in `stat`; a word whose value passes
   `u32::MAX` is invalid).
2. **Symbolic**: comma-separated clauses `[who]* op [perms]*` where `who` is any of `u g o a` (empty
   means `a`, but see the `X` row), `op` is one of `+ - =`, and `perms` is any of `r w x X s t`
   (possibly empty: `u+` is a legal no-op). `s` sets setuid on `u`, setgid on `g`, nothing on `o`; `t`
   sets the sticky bit regardless of `who`; `X` acts as `x` **only when the target is a directory or
   already has some execute bit** (`GNU`, `P-L9b-12`: the reference treats `X` as `x` unconditionally).
   Copying a class (`g=u`) is not part of the grammar. The umask is **not** consulted (an omitted `who`
   is exactly `a`, `ref`). Clauses apply left to right.
3. Anything else (`999`, `u`, `q+x`, `g=u`): `chmod: invalid mode: '<MODE as typed>'`, status 1,
   nothing touched.

Missing words (`ref`, case `l9b-s5/21`): no MODE and MODE with no FILE both give the plain
`chmod: missing operand` (no `after '<MODE>'` form); both status 1.

Per FILE: `VfsAccess::chmod(FILE, new_mode)`. The octal form replaces the mode wholesale (the full
`u32` of row 1) and needs no stat. The symbolic form computes `new_mode` from a **fresh**
`stat(follow = true)` taken immediately before that path's own `chmod` call — for the operand, for an
`-R` root, and again for every descendant — because kernel `chmod` follows a final symlink and mutates
its target (the V15 through-link row, §9.3 item 3; the reference's command leaves the target's mode
unchanged), while a walk entry's stat is the literal node's (for a symlink entry, the link's own kind
and mode). The walk stat therefore never supplies the base mode or kind of a symbolic computation, and
the `X` test (directory or any execute bit) reads that same fresh followed stat; a second link to an
already-chmod'ed target thus starts from the target's current mode. A fresh stat that fails (a
dangling descendant link included) is diagnosed once for that path and its `chmod` is skipped. Any
other failure is `fs_err::diag(ctx, "chmod", "access", FILE, code)` — the reference's own verb is in
`chmod: cannot access '<FILE>': <reason>` (`ref`). With `-R`, one followed stat first decides whether
the operand is a directory (its failure is diagnosed the same way, with no walk and no chmod). A
directory operand then runs the traversal walks of §5.32 row 12 *before* any chmod of that operand;
only then is the root chmod'ed (symbolic base: that followed stat, still current because no mutation
intervened), followed by each descendant key of the base walk in key order (descendants only, absolute
literal volume keys), each by the fresh-stat rule above — a symlink entry is chmod'ed through its
target like any operand (V15), never as a link entry. A non-directory operand under `-R` is chmod'ed
alone (no walk).
With `-v`, each success prints `mode of '<path>' changed to <mode>\n` where `<mode>` is the resulting
mode zero-padded to four octal digits (wider when the value needs it) and `<path>` is the operand as
typed for the operand itself — under `-R` a descendant prints its absolute walk key itself, never an
operand-joined path and with no `real_path` call (`ref`, case `l9b-s5/22`: `tree3` as typed, then
`/home/user/tree3/f.txt` and below) (`ref` for a
plain operand: `0640`; the always-"changed" wording is the reference's, §9.2).

### 5.25 `mktemp` (S5)

Usage: `mktemp [OPTION]... [TEMPLATE]`. Creates a file (or directory) with a unique name, prints the
name. Names are minted from `ctx.next_random()` (§4.4): the template's trailing `X` run is filled left to
right, each character is `b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_"[(draw %
63) as usize]` of one successive draw (`u64`). Because the generator is seeded at shell creation, a
script sees a repeatable
sequence across runs of the same script (`sandbox`, `S-L9b-3`; the reference uses host entropy). Uniqueness
is enforced by the create itself, below, not by the alphabet.

Scan (`ref`): `--help` rule first; also `-h` prints the help and `--version` prints exactly
`mktemp (just-bash) 9.4\n` and exits 0 (`ref`, case `l9b-s5/28`; both stop wherever they stand, even after the
template). Bundles are scanned; `p` takes the rest of its word or the next word. `--tmpdir` takes a
value only in the `=DIR` form (a separate word after it is the TEMPLATE, `ref`); `--suffix` likewise
(`=` or separate — `unverified` for the separate form, the spec allows it as GNU does).

| Word | Effect |
|---|---|
| `-d`, `--directory` | Create a directory instead of a file |
| `-u`, `--dry-run` | Print the name, create nothing |
| `-q`, `--quiet` | Create as usual but print no diagnostic on failure (the exit status still reports it) |
| `-p DIR`, `--tmpdir=DIR` | Interpret (or place) the template under DIR |
| `-t` | Deprecated: the template is a single-component name under the temp directory (below) |
| `--suffix=SUFF`, `--suffix SUFF` | The trailing `X` run is followed by SUFF |

**Template resolution** (`ref`). The template defaults to `tmp.XXXXXXXXXX` (ten `X`). The temp directory
is: the `-p`/`--tmpdir` value when given, else `$TMPDIR` when `-t` or a bare `--tmpdir` is given, else
`/tmp`. A **given** template with no `/` stays relative to the cwd unless `-p`, `--tmpdir` or `-t` is
given — every other option (`-d`, `-u`, `-q`, `--suffix`, or none) keeps it relative (`ref`, cases
`l9b-s5/25` and `l9b-s5/27`; the §5.34 help text states the same rule): `mktemp foo.XXXXXX` and
`mktemp -d baz.XXXXXX` print `foo.AbC…`/`baz.…`, while the **default** template (no template word) is
placed in the temp directory, so plain `mktemp` prints `/tmp/tmp.…`. When the template contains a `/` it is
used as written and the temp directory does not apply (unless `-p` is given, which makes it
`<DIR>/<template>`). Only under `-p`/`--tmpdir`/`-t` (or for the default template) does a template with
no `/` become `<tempdir>/<template>`. `-t` strips any directory part from the template (`unverified`). What is
printed is the path as constructed (relative stays relative). The temp directory is **never created**:
with no `/tmp` in the volume, plain `mktemp` fails (`ref`).

**Failures** (status 1, suppressed text under `-q`): a second template word is diagnosed as
`mktemp: too many templates` with no quoted word (`ref`, case `l9b-s5/25`). A template (after suffix removal) whose final
component does not end with a run of at least three `X`:
`mktemp: too few X's in template '<template as typed>'`. A suffix containing `/`:
`mktemp: invalid suffix '<suffix>', contains directory separator`. Creation: try up to
`maxLoopIterations` minted names (that profile value is only the attempt count here — exhaustion is
this status-1 failure with reason `File exists`, the exec continues, and §5.32 row 11 does not apply
to `mktemp`) with `VfsAccess::create_exclusive(path, 0o600, false)`
for a file (the `directory` argument of the kernel call), `VfsAccess::mkdir(path, false, Some(0o700))`
for `-d`; `Exists` retries with fresh draws, any
other code (or exhaustion) gives `mktemp: failed to create file via template '<template as typed>':
<reason>` (`directory` for `-d`), the §4.2 reason words, status 1; when no template word was given the
quoted name is the default `tmp.XXXXXXXXXX` (`ref`, case `l9b-s5/26`: `mktemp -p missing`). With `-u` one name is minted and
printed with no creation and no existence check. On success the printed name plus `\n` is the only
output.

### 5.26 `cp` (S6)

Usage: `cp [OPTION]... SOURCE... DEST`. The transfer itself is `VfsAccess::copy(src, dst, recursive)`
once per source, `recursive` being the `-r`/`-R` flag as given, on **literal keys**: `VfsAccess`
makes each path absolute against the cwd and lexically normalizes it (`.` dropped, `..` pops, `//`
collapses — the §5.29 step-1 normalization), and kernel `transfer` (`kernel/src/fs.rs`) then reads
and writes exactly those map keys without following any symlink component. Its contract, which this
command neither widens nor repairs (`P-L9b-17` for the directory rows), is:

- A file, link or lazy source is copied as that kind with its mode and `mtime_ms` preserved and a new
  inode; `mv` moves the node itself. A missing destination parent is created (`0o755`, mtime 0).
- A directory source onto a missing destination creates fresh directory nodes (`0o755`, mtime 0) —
  source directory mode and mtime are **not** preserved, for `mv` as for `cp`. Onto an existing
  directory or symlink node it **merges**: that destination node (its mode and mtime included) is kept
  untouched and destination-only descendants stay. Onto an existing file it fails `Exists`.
- A non-directory source replaces the destination *node at its exact key* (a destination symlink is
  replaced itself, never followed); descendants of a replaced directory node stay in the map. Nothing
  is ever replaced wholesale as a subtree.
- Entries are placed in key order, directory before descendants; a failure mid-transfer keeps the
  placements already made (a copy is not atomic), which the `fs` diff of section 6 records.

`-p` is accepted and adds nothing to this contract: files keep mode/mtime with or without it, and it
does not preserve directory metadata (§9.2, row `P-L9b-17`). The command owns destination
construction, the rejections below, the traversal pre-flights of §5.32 row 12, and the messages.

Scan (`ref`): `--help` rule first; left to right, options and operands mixed, first `--` ends options;
bundles letter by letter. `-r` and `-R` (also `--recursive`) are the same flag with two coverage ids;
`-n` is no-clobber, `-v`, `--verbose` is verbose. Unknown options fail at once, status 1.

Operand shape, in this order (status 1, nothing copied, each `ref`):

| Shape | stderr |
|---|---|
| No operand, or one operand | `cp: missing destination file operand` (the same text for both shapes, with no `after '<operand>'` form; `ref`, case `l9b-s6/07`) |
| More than two operands and DEST does not resolve to an existing directory | `cp: target '<DEST as typed>' is not a directory` |

Per SOURCE (in order; later sources still run after a failure, final status 1 if any failed):

1. **Final destination**: when there are several operands, or DEST resolves to a directory
   (`stat(follow = true)` — classification only; the constructed path still names the literal
   `<DEST>/…` key), it is `<DEST>/<basename of SOURCE as typed>` — the operand minus trailing
   slashes, then the part after its last `/`, kept byte for byte; when that part is empty (SOURCE is `/`
   or ends in `/.` shapes) the destination is DEST itself (`unverified`). Otherwise DEST as typed.
2. `stat(follow = false)` SOURCE: fails → `cp: cannot stat '<SOURCE>': <reason>`. Rows 4-8 read this
   literal kind, exactly as `transfer` does: a symlink is copied or moved as a link node even with
   `-r`, and never triggers row 5. Row 3 is the one exception: its directory test reads the
   **followed** kind, so a symlink to a directory counts as a directory there (`ref`, case
   `l9b-s6/28`, both halves below).
3. SOURCE's followed kind is `Dir` and not recursive → `cp: -r not specified; omitting directory
   '<SOURCE>'`, skip (a symlink to a directory included, without `-r`; with `-r` that same source
   falls through and is copied as a link node, same case).
4. **Same file (literal keys)**: let `ks` and `kd` be SOURCE and the final destination made absolute
   against `ctx.cwd()` and lexically normalized as in the opening paragraph (no link is followed, no
   `real_path` call is made; the destination need not exist). When `ks == kd` byte for byte:
   `cp: '<SOURCE as typed>' and '<final destination as constructed>' are the same file`, skip (a
   failure; `P-L9b-13` for the constructed quoting and for this literal comparison where the
   reference compares resolved paths). Distinct keys are never the same file here — hard-linked names
   and a link versus its target included — because `transfer` would place the source node over the
   destination key in those cases.
5. **Into itself (literal keys)**: recursive, SOURCE is a `Dir` (row 2), and `kd == ks` or `kd` is
   `ks` plus a `/…` suffix (with `ks == "/"` every other absolute key qualifies):
   `cp: cannot copy a directory, '<SOURCE>', into itself, '<destination as constructed>'`,
   skip (`P-L9b-13`, same row). A destination under the source only through a symlinked component has
   a different literal key and does not trigger this row; `transfer` decides it by the same prefix
   test (`Invalid` where its own check fires first is then row 7's diagnostic, never a second text).
6. `-n` and the destination exists (`stat(follow = false)` succeeds): silent skip, not a failure.
7. For a `Dir` source, the traversal pre-flight of §5.32 row 12 on SOURCE (its limit failure ends the
   exec; it is not this row's diagnostic). Then `VfsAccess::copy(SOURCE, final destination,
   recursive)`; on error, one narrow exception first: a literal-`Dir` source failing with `Exists`
   (its final destination is an existing file) prints the reference's VFS leak
   `cp: cannot copy '<SOURCE as typed>': EEXIST: file already exists, mkdir '<kd>'` with `kd` the
   row-4 absolute lexically-normalized destination (`ref`, case `l9b-s6/25`). Every other copy error
   is `cp: cannot copy '<SOURCE>' to '<final destination>': <reason>` (a `fs_err`
   reason after a custom prefix — the one two-operand diagnostic shape of this slice, written inline,
   not via `diag`; `Code::NoSpace` is `fs_err::fail_of`, never this text, §4.2). Placements already
   made by a failed directory transfer stay (opening contract).
8. On success with `-v`: `'<SOURCE as typed>' -> '<final destination as constructed>'\n` on stdout
   (`P-L9b-13`: the reference prints the destination resolved absolute). Kernel `transfer` itself has
   no traversal counters; row 7's pre-flight is the only traversal bound on it (§5.32 row 12).

### 5.27 `mv` (S6)

`cp`'s shape with `VfsAccess::rename` and the same literal-key opening contract (directory merge and
fresh directory nodes included, `P-L9b-17`), minus recursion (a directory moves without any flag) and
minus `-r`/`-R`/`-p` (unknown options). Differences, each `ref` unless its row id says otherwise:
scan options are `-f` (accepted, no observable effect — `rename`'s `transfer` already replaces a
destination node or merges a directory as in §5.26), `-n` (silent skip when the final destination
exists; the SOURCE stays), `-v`, `--verbose`; the missing-word text is the one
`mv: missing destination file operand` for zero operands and for one operand alike (no
`after '<operand>'` form; `ref`, case `l9b-s6/11`); the per-source rows read: cannot-stat →
`mv: cannot stat '<SOURCE>': <reason>`; same literal key → a silent no-op with status 0: nothing is
renamed, nothing is printed and it is not a failure (`ref`, case `l9b-s6/10` step 0 — `mv a.txt a.txt`;
this silences the `kd == ks` part of row 5 for `mv`, and `P-L9b-13` covers only the comparison and
quoting of messages that are printed); into itself (literal proper prefix,
every `Dir` source) → `mv: cannot move '<SOURCE>' to a subdirectory of itself, '<destination>'`
(`P-L9b-13`); rename failure → `mv: cannot move '<SOURCE>' to '<destination>': <reason>`; verbose
success → `renamed '<SOURCE as typed>' -> '<final destination as constructed>'\n`. Rows 1, 2, 4, 5
(without its recursive condition and without its `kd == ks` part), 6, 7 (pre-flight for every `Dir` source, then `rename`) and 8 of
§5.26 apply with those texts.

### 5.28 `ln` (S6)

Usage: `ln [OPTION]... TARGET LINK_NAME` — exactly two operands (the one-operand and directory-target
GNU forms are rejected with diagnostics in the reference and stay rejected, §9.2). Scan (`ref`): `--help`
rule first; bundles; `-s`, `--symbolic`; `-f`, `--force`; `-n`, `--no-dereference` (accepted; the
destination is never dereferenced anyway, below); `-v`, `--verbose`. Missing words: `ln: missing file
operand` (none), the same with one operand (TARGET alone is not a form), and a third operand:
`ln: extra operand '<third>'`; all status 1 before any VFS call.

Per invocation:

The create-failure prefix splits by kind everywhere it appears below (steps 1, 2 and 4): a hard link
reads `ln: failed to create link '<LINK_NAME>': <reason>` and a symbolic link (`-s`) reads
`ln: failed to create symbolic link '<LINK_NAME>': <reason>` (`ref`, cases `l9b-s6/12`, `l9b-s6/14`,
`l9b-s6/15` and `l9b-s6/27`).

1. Without `-f`: `stat(LINK_NAME, follow = false)` succeeds → that create-failure text with
   `File exists` as its reason, status 1. (A hard-link target that is a directory is found in step 3.)
2. With `-f`: `VfsAccess::remove(LINK_NAME, recursive = false, force = true)` first; a failure other
   than `NotFound` is that create-failure text, status 1. This is what makes
   `-n` a no-op: the link node itself is removed, never its target directory's contents (`ref`).
3. Symlink: `VfsAccess::symlink(TARGET, LINK_NAME)` — the kernel call is
   `symlink(link_target, link_path)`: TARGET is stored byte for byte, never resolved, LINK_NAME is the
   link created. Hard link: `stat(TARGET, follow = false)`: missing →
   `ln: failed to access '<TARGET>': <reason>` (`ref`, case `l9b-s6/15`; neither a cannot-stat text
   nor a `failed to create hard link '…' => '…'` text is used); a `Dir` →
   `ln: '<TARGET>': hard link not allowed for directory`; else `VfsAccess::hard_link(TARGET, LINK_NAME)`
   — the kernel call is `hard_link(existing_path, new_path)` (content is shared until first write, L7a;
   its `Permission` answer maps to the create-failure text above).
4. Create failure: the kind-specific create-failure text above, status 1 (a `fs_err` reason after
   that prefix).
5. With `-v`: `'<LINK_NAME as typed>' -> '<TARGET as typed>'\n`, status 0.

### 5.29 `readlink` (S6)

Usage: `readlink [OPTION]... FILE...`. No operand: `readlink: missing operand`, 1. Scan: `--help` rule
first; `-f`, `--canonicalize` is the one mode flag; `-e` has a coverage id but is not accepted (it fails
as an invalid option, §5.33); every other letter (`-m -n -q -v -z` included) likewise. Unknown options
fail at once, status 1, nothing printed.

- **Plain** (per operand, in order): `VfsAccess::read_link(operand)`; on success print the stored bytes
  plus `\n`; on any failure print nothing for that operand, diagnose **nothing**, and remember the
  failure. Final status 1 when any operand failed (`ref`).
- **`-f`**: print the canonical path of each operand, computed by this loop and nothing else. It never
  fails on a missing final component and never resolves a non-final component (each `ref`:
  `dirlink/f.txt` keeps `dirlink`; a missing name prints its would-be absolute path; a link loop prints
  the path where the loop closes):
  1. `p` := the operand made absolute against `ctx.cwd()` and lexically normalized (`.` dropped, `..`
     pops a component, a leading `//` collapses to `/`; do not use `real_path` here — it resolves
     every component).
  2. Keep the visited absolute strings (at most `maxLoopIterations`, §5.32 row 11). Loop:
     `read_link(p)`: on failure, stop. On success, let `q` be the target made absolute against the
     directory part of `p` (when it is relative) and normalized; if `q` was visited, print `q` and
     stop; otherwise record `q`, set `p := q`, repeat.
  3. Print `p` plus `\n`. Status 0 per operand (the loop outcomes are all successes); the command
     status is 0 unless an internal limit fails.

### 5.30 `stat` (S6)

Usage: `stat [OPTION]... FILE...`. Always follows a final symlink (`stat(follow = true)`); there is no
link-itself mode. Scan: `--help` rule first; `-c FORMAT` (attached or separate; there is no `--format`,
which is an unrecognized option, `ref`) is the one working option and may repeat (the last wins); `-L`
has a coverage id but is rejected like every
other option letter (§5.33); a `-c` standing last with no word after it gives
`stat: option requires an argument -- 'c'`, status 1, before any operand check (`ref`, case
`l9b-s6/24`). No operand: `stat: missing operand`, 1.

Per operand: `stat(follow = true)`; on failure `stat: cannot stat '<operand>': <reason>` (with
`fs_err`), the others still print, final status 1. On success, with a non-empty FORMAT, one formatted
line per operand (FORMAT plus `\n`); with an empty FORMAT (`-c ''`) or with none, the default block
below (the empty form is `ref`, case `l9b-s6/20`, pinned through its three non-`Modify:` lines).

**Format directives**: only a `%` directly followed by a letter of the table below is a directive.
Any other `%` prints one `%` and the following byte is then scanned again from scratch — so `%%`
prints `%%` (it never collapses), `%%s` prints `%` plus the size, an unknown `%Q` prints `%Q`, and
width or flags between `%` and the letter make the whole thing print literally (`%05s`, `%-10n`); a
trailing `%` prints `%` (`ref`: case `l9b-s6/20` for `%%`, `%Q`, the width forms and the trailing
`%`; the `%%s` shape is from the S6 lane's black-box probes reported with that case):

| Directive | Prints |
|---|---|
| `%n` | the operand as typed |
| `%N` | the operand in single quotes: `'<operand>'` |
| `%s` | `Stat.size` decimal |
| `%a` | `Stat.mode` in octal, no leading zeros (so a mode stored from `chmod 12345` prints `12345`) |
| `%A` | `mode_fmt::mode_string` (10 bytes) |
| `%F` | `mode_fmt::kind_words` of the followed kind |
| `%U`, `%G` | the literal words `user` and `group` |
| `%u`, `%g` | the shell process info ids `ctx.fiber.shell.process_info.uid` / `.gid`, decimal (`Stat` carries no ids, §4.1; the defaults are 1000/1000) |

**Default block** (exactly four lines; the time is the one time-bearing field and is pinned only through
its shape in cases, §6.0 rule 3):

```
  File: <operand as typed>
  Size: <size>\t\tBlocks: <(size + 511) / 512>
Access: (<mode as %a, zero-padded to at least 4 octal digits>/<mode string as %A>)
Modify: <mtime_ms rendered UTC as YYYY-MM-DDTHH:MM:SS.mmmZ>
```

The year of the Modify line is zero-padded to four digits inside `0..=9999` and printed as a sign and six
digits outside (the JavaScript `toISOString` shape; `unverified` outside that range). Note the reference
supports **no time, block or link-count directive** in `-c` (`%Y %X %Z %W %h %b %B %o %i %d` all print
literally, `ref`), so scripts read times only from this block; and inode numbers never appear in any
output of the command, which §6.0 rule 1 relies on.

### 5.31 `ls` (S7, completion of the LA1 pilot)

Usage: `ls [OPTION]... [FILE]...`. The pilot (last-operand-only, `flags = &[]`, its own diagnostic text)
is replaced whole; its two direct cases of LA1 (plain names, one per line) stay green. Scan (`ref`):
`--help` rule first; bundles letter by letter; the long forms of the table are accepted; first `--` ends
options; unknown options fail at once with the usual two forms, status 1, nothing listed.

| Flag | Effect |
|---|---|
| `-a`, `--all` | List dot-entries, `.` and `..` first |
| `-A`, `--almost-all` | List dot-entries except `.` and `..` (the later of `-a`/`-A` wins, `unverified`) |
| `-d`, `--directory` | Operands themselves, not their contents |
| `-F`, `--classify` | Append an indicator to each printed name (`/` directory, `@` symbolic link, `*` an other kind with any execute bit, none otherwise) |
| `-h`, `--human-readable` | With `-l`: human sizes (below); without `-l`: no effect |
| `-l` | Long format (below) |
| `-r`, `--reverse` | Reverse each sorted sequence |
| `-R`, `--recursive` | Recurse into subdirectories |
| `-S` | Sort by size, largest first |
| `-t` | Sort by modification time, newest first |
| `-1` | One entry per line (already the plain layout; accepted, no effect) |

**Classification (pass 1).** With no operand there is one operand: `.`. Each operand is
`stat(follow = true)`-ed (so a symlink operand is its target, and a dangling symlink is an error):
failures are diagnosed — `ls: cannot access '<operand>': <reason>` with `-d`, else
`ls: <operand>: <reason>` (two forms, `ref`) — and set the final status to 2; `NoSpace` is `Fail::Mem`.
With `-d` every remaining operand is one printed item. Without it, operands split into *files*
(anything but `Dir`) and *directories*, each class sorted by the order below on the operand as typed;
files print first as one block, then each directory's listing in that order. A directory gets a header
`<operand as typed>:\n` when more than one operand was **given** (a failed operand still counts, `ref`),
and under `-R` every directory block — operands included, alone or not — is headed. Blocks are
separated by one empty line (after the files block and between directory blocks, never before the
first block). An empty operand names the cwd (§4.3 rule 2). Exit: 2 when any
operand failed, else 0 (usage errors are 1 — the one place the two statuses split).

**Entries (pass 2).** A directory's entries come from `VfsAccess::read_dir(dir, plus = true)`; the
*names* are entries' names; hidden filter: names starting with `.` are dropped without `-a`/`-A`; with
`-a`, the two pseudo-entries `.` and `..` (the directory itself, and its parent — the root's parent is
itself) are prepended before sorting (they sort first naturally). Indicators (for `-F` and for `-l`'s name part) use
the entry's own node kind from the `plus` stat (a dangling link is `@`); sorting keys and sizes/times
for `-S`/`-t` also come from the entry node stat (a symlink's size is its target length, its time is its
own, `unverified` against a probed alternative — §9.3 item 5). Recursion (`-R`): after a directory's own
entries, each sub-**directory entry by followed kind** (`stat(follow = true)` of the entry: `Dir`)
recurses with header `<display path>:\n` where a display path is built byte-wise: an operand's display
path is the operand as typed (`sub/` keeps its slash, and its children then show `sub//deep`), a child's
is `<parent display>/<entry name>`, and the default operand's is `.`; one empty line precedes each
recursed block; the operand itself is followed like any entry. Descending **below** a directory reached through a symlink
works (`GNU`, `P-L9b-14`: the reference errors `<path>: No such file or directory` on the second level).
Traversal is bounded by the S7 frame's own counters (§5.32 row 12: entries and work as the pilot
counts them, depth by operand-relative recursion level, all summed over the invocation and never
truncated — an overflow ends the exec before any stdout, under the whole-output shape below). The
pseudo-entries `.` and `..` are listed under `-a` but never recursed into and never counted.

**Order.** Name order is the pilot's comparator, kept (`ls.rs` `name_less`: compare the valid-UTF-8
names by UTF-16 code units, then by raw bytes; an invalid-UTF-8 name compares as empty): printable
evidence is `Å < é < 😀 < ﬀ < z` (`ref`, UTF-16, not byte order). `-S`: by descending size, ties by name;
`-t`: by descending `mtime_ms`, ties by name; when both are given the later flag wins (`unverified`);
`-r` reverses the finished sequence (ties included).

**Plain layout**: one name per line, indicator appended under `-F`.

**Long layout (`-l`)**: for a directory listing, first one line `total <number of listed entries>\n`
(a count, not blocks, `ref`); never for file/operand items. Each item line is

```
<mode string> 1 user user <size field> <date> <name><indicator under -F>\n
```

- Mode string: `mode_fmt::mode_string` of the **followed** stat — for an operand or an entry, `ls -l`
  always shows the target (a symlink line shows its target's kind, mode, size and time and
  **no `-> target` part, ever**), except a **dangling** one, which falls back to kind `File`, mode
  `0o644`, size 0 and time **0 ms** (each `ref`; the reference prints a constant `-rw-r--r--`/`drwxr-xr-x`
  mode per kind instead of the true bits — showing the true bits through `mode_string` is `GNU`,
  `P-L9b-15`, so a mode-0000 file shows `----------`).
- The link-count, owner and group fields are the constants `1 user user` (`ref`).
- Size field: the decimal size, right-aligned in at least 5 columns (growing with the number). With
  `-h`: below 1024 the number itself; else divide by 1024 per step while the value is at least 1024,
  units `K M G T P E` (the last unit clamps), formatted with one decimal (`fmt_f64_fixed(v, 1)`) below
  100 and zero decimals at or above 100, unit appended — 1024 → `1.0K`, 1999 → `2.0K`, 123456 → `121K`,
  1048575 → `1024K` (`ref`). Rounding of a `.x5` tail follows `fmt_f64_fixed` (JS `toFixed`).
- Date: two forms over the UTC civil time of `mtime_ms` (`civil_from_timestamp`, offset 0): the
  *recent* form `%b %e %H:%M` (`Jan  2 03:04`) and the *old* form `%b %e  %Y` (`Jan  2  2020`), English
  month abbreviations, blank-padded day. The form is **recent iff `now_ms - mtime_ms < 15_778_476_000`**
  (half of 31 556 952 s, GNU's six months, one-sided: the reference shows the recent form also years in
  the future, `ref`), where `now_ms` is the `date` rule (§5.8.0: granted wall clock else `virt_ms()`),
  taken once per invocation. With the virtual clock at 0 the recent window opens at 1969-07-03; §6.0
  rule 3 designs the cases around that (`sandbox`, `S-L9b-2`).

**Whole-output shape.** Everything is computed and checked under rule 5 except that diagnostics appear
as they are found in pass 1 (snapshot fields are separate, rule 6 is satisfied by printing stdout after
the classification diagnostics list is built: collect diagnostics, print stdout, then the diagnostics in
classification order).

### 5.32 Limits (each: ends the exec, exit code 126, nothing of the command's stdout is written unless the row says so)

| # | Scope | Text and trigger (with `N` the profile value of the limit named) | Mechanism |
|---|---|---|---|
| 1 | Whole input of S3 and `base64` (L9b-1 §5.7, aggregate input row) | `bash: <cmd>: aggregate input size limit exceeded (N bytes)` with N = `maxInputBytes`, hit when the file operands read so far plus the next one exceed it (stdin is not counted; it was bounded when the exec started) | `support::Inputs` (unchanged; `paste` replicates it, §5.17.2) |
| 2 | Computed output | No command of this lot adds a command output cap of the L9b-1 §5.7 kind. A computed stdout is checked once with `ctx.fiber.out_len_ok(total)` before its first write (rule 5) and the channel then bounds it; `seq` and the S3 filters rely on this row alone | `Fail::Output` (existing text). Exceptions: `cat`/`tee` stream (channel only), `yes` row 10, `date` row 6, `base64` rows 7-8, `mktemp`'s name output is small by construction |
| 3 | Work units (L9b-1 §4.1 rule 4, §5.7 work row) | the existing `Fail::Work` text; S3 line work follows §4.2 (`index_lines`/`text_and_bom` 1 unit per `BYTE_CHUNK` piece, `line_bytes` 1 per call plus 1 per piece), `paste` charges 1 per output row on top of its read charges, `cat`/`tee` 1 per chunk | `ctx.charge_work` (through the `work` callbacks of §4.2/§5.9) |
| 4 | String length of an evaluated expression | as on `main` | kernel (`Fail::StringLength`), unchanged |
| 5 | `date` strftime iteration | `bash: strftime: iteration limit exceeded (N)` with N = `maxLoopIterations`, when `format_strftime` returns `StrftimeIterations` (its operation counter passed `maxLoopIterations`; `ref`, case `l9b-s2/07`). `printf %(fmt)T` is **not** this row: it keeps the pilot's mapping (`Fail::StringLength`/`Fail::Output`), §5.11 | `support::limit(ctx, "strftime", "iteration", N, false, "maxLoopIterations")`; a `charge_work` failure inside the call wins as `Fail::Work` (§5.8.2) |
| 6 | `date` output | `bash: strftime: output size limit exceeded (N bytes)` with N = `min(maxOutputSize, maxStringLength) - 1` (the cap passed to `format_strftime`, §5.8.0; one byte is reserved for the trailing newline — `ref`, case `l9b-s2/33`: 24 bytes under a 25 cap), when it returns `StrftimeOutputSize`; the limit name is `maxOutputSize` when it is the lower or equal value, else `maxStringLength` (the `slice.rs` rule) | `support::limit(ctx, "strftime", "output size", N, true, <that name>)` |
| 7 | `base64` encode gates, in kernel order | `bash: base64: wrapped line limit exceeded (N)` (N = `maxArrayElements`, newline **count**), then `encoded size limit exceeded (N bytes)` (N = `maxStringLength`, encoded length without newlines), then `output size limit exceeded (N bytes)` (N = `maxOutputSize`, total with newlines) — formulas of §5.9, checked before the flattening copy and again by the kernel | `support::limit` per the §5.9 table (`WrappedLineLimit`/`EncodedSizeLimit`/`OutputSizeLimit`) |
| 8 | `base64` decode gates, in kernel order | `bash: base64: decoded size limit exceeded (N bytes)` (N = `maxStringLength`), then `output size limit exceeded (N bytes)` (N = `maxOutputSize`), over the kernel's decoded-length estimate; never precomputed by the command | `support::limit` per the §5.9 table (`DecodedSizeLimit`/`OutputSizeLimit`) |
| 9 | `seq` generation | `bash: seq: iteration limit exceeded (N iterations)… maxLoopIterations` when the loop would take a (`maxLoopIterations` + 1)-th step; stdout of the whole invocation stays empty | `Fail::CmdLimit` label `iteration`; counted by the frame per generated value |
| 10 | `yes` line longer than `C` (§5.12) | `bash: yes: output size limit exceeded (N bytes)… maxOutputSize` with `N` = maxOutputSize (the label and fallback of `support::limit`, `ref`) | `Fail::CmdLimit` label `output size` |
| 11 | `readlink -f` chain | `bash: readlink: iteration limit exceeded (N iterations)… maxLoopIterations` per followed link. `mktemp` is **not** this row: its `maxLoopIterations` is only an attempt count and exhaustion is status 1 (§5.25) | `Fail::CmdLimit` label `iteration` |
| 12 | `cp`/`mv` directory transfer, `chmod -R`, `ls` (incl. `-R`) traversal | The pilot's traversal failure for the exceeded name (`maxTraversalEntries`, `maxTraversalDepth`, or `ls`-only `maxTraversalWork`); ends the exec. For `cp`/`mv`/`chmod` the current operand contributes no stdout and no mutation (earlier operands keep theirs); for `ls` no stdout at all. Nothing is ever silently truncated at depth | Command-layer procedure below (kernel `transfer` has no counters and kernel `walk` alone truncates depth — neither is used unbounded) |

**Row 12 procedure (binding).** Let `D` be `maxTraversalDepth` and `E` be `maxTraversalEntries`, each
read from `ctx.limits()` by `limits::index_of` and saturated into `u32`. A traversal failure is
`Fail::Mem(MemError::Limit(limits::id_of_index(index)))` with `index` of the exceeded name (the pilot
`ls.rs` shape). For a directory root (`cp`/`mv` literal-`Dir` source, §5.26 row 2; `chmod -R`
followed-`Dir` operand, §5.24) the command first obtains `base = walk(root, D, E)` and
`probe = walk(root, D + 1, E)` (saturating; `probe` is `base` when `D == u32::MAX`). Kernel `walk`
yields descendants only, a direct child counting as depth 1, in key order. A `Code::TooLarge` from
either walk is the entries failure; `Code::NoSpace` is `fs_err::fail_of`; any other walk code is the
command's ordinary per-operand diagnostic for that root with no transfer/chmod for it. Otherwise
`probe.len() > base.len()` is the depth failure (entries are therefore always judged first; a
depth-only test keeps its tree under `E`). The command then charges one work unit per `base` entry
(row 3) and only then mutates: `chmod` processes root plus `base` keys (§5.24), `cp`/`mv` call the
single `copy`/`rename` — safe without `transfer` counters because this exec is the only writer of
its fiber (§4.3), so the tree `transfer` visits is the tree the pre-flight just bounded. For `ls`
there is no walk: the S7 frame carries the pilot's counters across every operand and directory —
entries per entry examined (hidden-filtered ones included, `.`/`..` excluded), work per scanned key
plus the pilot's per-name ordering charge, and depth per recursion level below its operand (operand
= 0; descending to `D + 1` fails before that directory is listed) — each against its profile value,
with the same failure shape.

Exec output cap (§5.32 row 2's channel side) and the recorded snapshot compare on **limitName**: every
row above carries the `limit` name of its `Fail` as built (`maxInputBytes`, `maxStringLength`,
`maxOutputSize`, `maxWorkUnits`, `maxLoopIterations`, `maxTraversalDepth`, `maxTraversalEntries`,
`maxTraversalWork`).

### 5.33 Coverage

The hit rule is L9b-1 §5.8 unchanged (the VM dispatch emits `cmd:<name>` and, per executed simple
command, one `cmd:flag:<name>:<flag>` per exact flag word found in its words). Each command table below
is the `SPEC.flags` array, in its stored order (counted in §2.3). It was fixed behaviourally: with an
oracle probe every row's flag as an exact word (`mkdir -m 755 d` produces no `cmd:flag:mkdir:-m`; the
words must be exact). Two entries deliberately exist for words the command rejects: `readlink: -e` and
`stat: -L` (`ref`).

- S1: `dirname &[]`, `printenv &[]`, `which &["-a", "-s"]`, `whoami &[]`, `hostname &[]`, `clear &[]`
- S2: `seq &["-w", "-s"]`, `date &["-d", "-u", "-I", "-R"]`, `base64 &["-d", "-w"]`, `sleep &[]`,
  `printf &["-v"]`, `yes &[]`
- S3: `uniq &["-c", "-d", "-u", "-i"]`, `tac &[]`, `rev &[]`, `nl &["-b", "-n", "-w", "-s", "-v", "-i"]`,
  `paste &["-d", "-s"]`
- S4: `cat &["-A", "-b", "-e", "-n", "-s", "-t", "-v"]` (not `-E`, `-T`, `-u`), `tee &["-a"]`
- S5: `mkdir &["-p", "-v"]`, `rmdir &["-p", "-v"]`, `rm &["-r", "-f", "-v"]`,
  `touch &["-a", "-c", "-d", "-m"]` (not `-r`, `-t`, `-h`), `chmod &["-R", "-v"]`,
  `mktemp &["-d", "-u", "-q", "-p", "-t"]`
- S6: `cp &["-r", "-R", "-n", "-p", "-v"]`, `mv &["-f", "-n", "-v"]`, `ln &["-s", "-f", "-n", "-v"]`,
  `readlink &["-f", "-e"]`, `stat &["-c", "-L"]`
- S7: `ls &["-a", "-d", "-l", "-r", "-t", "-S", "-R", "-A", "-1", "-F", "-h"]` (the help order)

### 5.34 `--help` texts

The texts below are exact (each recorded byte for byte from the reference). Each is the content of its
command file's `const HELP: &str` (§4.1) — `SPEC` has no `help` field — printed with status 0 through
`support::help` when the `--help` row of its command applies. Commands not listed define no `HELP` and
never print one (§5.0): `whoami`, `hostname`, `mkdir`, `rm`, `touch`, `seq`, `tac`; the reference's own
`help` builtin has no topic for any of the seven either. Two notes: the `printf` text is new with
§5.11 (the pilot on `main` has no `HELP` and answers no `--help`), and the `yes` text is the only one
that documents a limit (§5.32 row 10 derives from it). A help text that promises what the command does
not do (the `paste` "With no FILE" line) is still printed verbatim: the help is data, the sections
above are the behaviour.

`dirname`:

```
dirname - strip last component from file name

Usage: dirname [OPTION] NAME...

Options:
      --help       display this help and exit
```

`printenv`:

```
printenv - print all or part of environment

Usage: printenv [OPTION]... [VARIABLE]...

Options:
      --help       display this help and exit
```

`which`:

```
which - locate a command

Usage: which [-as] program ...

Options:
  -a         List all instances of executables found
  -s         No output, just return 0 if found, 1 if not
  --help     display this help and exit
```

`clear`:

```
clear - clear the terminal screen

Usage: clear [OPTIONS]

Options:
      --help display this help and exit
```

`date`:

```
date - display the current time in the given FORMAT

Usage: date [OPTION]... [+FORMAT]

Options:
  -d, --date=STRING   display time described by STRING, not 'now'
  -u, --utc           print Coordinated Universal Time (UTC)
  -I, --iso-8601      output date/time in ISO 8601 format
  -R, --rfc-email     output RFC 5322 date format
      --help          display this help and exit
```

`base64`:

```
base64 - base64 encode/decode data and print to standard output

Usage: base64 [OPTION]... [FILE]

Options:
  -d, --decode    decode data
  -w, --wrap=COLS wrap encoded lines after COLS character (default 76, 0 to disable)
      --help      display this help and exit
```

`sleep`:

```
sleep - delay for a specified amount of time

Usage: sleep NUMBER[SUFFIX]

Description:
  Pause for NUMBER seconds. SUFFIX may be:
    s - seconds (default)
    m - minutes
    h - hours
    d - days

  NUMBER may be a decimal number.

Options:
      --help display this help and exit
```

`printf`:

```
printf - format and print data

Usage: printf [-v var] FORMAT [ARGUMENT...]

Options:
      -v var     assign the output to shell variable VAR rather than display it
      --help     display this help and exit

Notes:
  FORMAT controls the output like in C printf.
  Escape sequences: \n (newline), \t (tab), \\ (backslash)
  Format specifiers: %s (string), %d (integer), %f (float), %x (hex), %o (octal), %% (literal %)
  Width and precision: %10s (width 10), %.2f (2 decimal places), %010d (zero-padded)
  Flags: %- (left-justify), %+ (show sign), %0 (zero-pad)
```

`yes`:

```
yes - output a string repeatedly

Usage: yes [STRING]...

Description:
  Repeatedly output a line with all specified STRING(s), or 'y'.

Options:
      --help  display this help and exit

Notes:
  Real yes writes until its reader goes away. Pipelines here are not
  streaming — a stage runs to completion before the next one starts — so
  yes stops on its own after executionLimits.maxLoopIterations lines, or
  earlier if the repeated line would exceed the output size limit.
  `yes | head -3` therefore behaves as expected; an unbounded consumer
  sees a finite stream.
```

`uniq`:

```
uniq - report or omit repeated lines

Usage: uniq [OPTION]... [INPUT [OUTPUT]]

Options:
  -c, --count        prefix lines by the number of occurrences
  -d, --repeated     only print duplicate lines
  -i, --ignore-case  ignore case when comparing
  -u, --unique       only print unique lines
      --help         display this help and exit
```

`rev`:

```
rev - reverse lines characterwise

Usage: rev [file ...]

Description:
  Copies the specified files to standard output, reversing the order of characters in every line. If no files are specified, standard input is read.

Examples:
  echo 'hello' | rev     # Output: olleh
  rev file.txt           # Reverse each line in file
```

`nl`:

```
nl - number lines of files

Usage: nl [OPTION]... [FILE]...

Description:
  Write each FILE to standard output, with line numbers added. If no FILE is specified, standard input is read.

Options:
  -b STYLE     Body numbering style: a (all), t (non-empty), n (none)
  -n FORMAT    Number format: ln (left), rn (right), rz (right zeros)
  -w WIDTH     Number width (default: 6)
  -s SEP       Separator after number (default: TAB)
  -v START     Starting line number (default: 1)
  -i INCR      Line number increment (default: 1)

Examples:
  nl file.txt              # Number non-empty lines
  nl -ba file.txt          # Number all lines
  nl -n rz -w 3 file.txt   # Right-justified with zeros
  nl -s ': ' file.txt      # Use ': ' as separator
```

`paste`:

```
paste - merge lines of files

Usage: paste [OPTION]... [FILE]...

Description:
  Write lines consisting of the sequentially corresponding lines from
  each FILE, separated by TABs, to standard output.

  With no FILE, or when FILE is -, read standard input.

Options:
  -d, --delimiters=LIST   reuse characters from LIST instead of TABs
  -s, --serial            paste one file at a time instead of in parallel
      --help              display this help and exit

Examples:
  paste file1 file2       Merge file1 and file2 side by side
  paste -d, file1 file2   Use comma as delimiter
  paste -s file1          Paste all lines of file1 on one line
  paste - - < file        Paste pairs of lines from file
```

`cat`:

```
cat - concatenate files and print on the standard output

Usage: cat [OPTION]... [FILE]...

Options:
  -A, --show-all         equivalent to -vET
  -b, --number-nonblank  number nonempty output lines, overrides -n
  -e                     equivalent to -vE
  -E, --show-ends        display $ at end of each line
  -n, --number           number all output lines
  -s, --squeeze-blank    suppress repeated empty output lines
  -t                     equivalent to -vT
  -T, --show-tabs        display TAB characters as ^I
  -u                     (ignored)
  -v, --show-nonprinting use ^ and M- notation, except for LFD and TAB
      --help             display this help and exit
```

`tee`:

```
tee - read from stdin and write to stdout and files

Usage: tee [OPTION]... [FILE]...

Options:
  -a, --append     append to the given FILEs, do not overwrite
      --help       display this help and exit
```

`rmdir`:

```
Usage: rmdir [-pv] DIRECTORY...
Remove empty directories.

Options:
  -p, --parents   Remove DIRECTORY and its ancestors
  -v, --verbose   Output a diagnostic for every directory processed
```

`chmod`:

```
chmod - change file mode bits

Usage: chmod [OPTIONS] MODE FILE...

Options:
  -R      change files recursively
  -v      output a diagnostic for every file processed
      --help display this help and exit
```

`mktemp`:

```
mktemp - create a temporary file or directory and print its name

Usage: mktemp [OPTION]... [TEMPLATE]

Description:
  Create a uniquely named temporary file (or directory with -d) and write
  its name to standard output. TEMPLATE must end in at least three 'X's,
  which are replaced with random characters; it defaults to tmp.XXXXXXXXXX.
  Without -p/-t/--tmpdir a bare TEMPLATE is relative to the current
  directory, while the default template is placed in $TMPDIR (or /tmp).
  Files are created with mode 0600 and directories with mode 0700.

Options:
  -d, --directory        create a directory, not a file
  -u, --dry-run          do not create anything, merely print a name
  -q, --quiet            suppress diagnostics about creation failure
      --suffix=SUFF      append SUFF to TEMPLATE (must not contain a slash)
  -p DIR, --tmpdir[=DIR] interpret TEMPLATE relative to DIR
                         (defaults to $TMPDIR, or /tmp when unset)
  -t                     interpret TEMPLATE as a single file name
                         component, relative to the temporary directory
  -h, --help             display this help and exit
      --version          output version information and exit

Examples:
  mktemp
  mktemp -d
  mktemp /tmp/build-XXXXXX
  mktemp --suffix=.txt fileXXXXXX
```

`cp`:

```
cp - copy files and directories

Usage: cp [OPTION]... SOURCE... DEST

Options:
  -r, -R, --recursive  copy directories recursively
  -n, --no-clobber     do not overwrite an existing file
  -p, --preserve       preserve file attributes
  -v, --verbose        explain what is being done
      --help           display this help and exit
```

`mv`:

```
mv - move (rename) files

Usage: mv [OPTION]... SOURCE... DEST

Options:
  -f, --force       do not prompt before overwriting
  -n, --no-clobber  do not overwrite an existing file
  -v, --verbose     explain what is being done
      --help        display this help and exit
```

`ln`:

```
ln - make links between files

Usage: ln [OPTIONS] TARGET LINK_NAME

Options:
  -s      create a symbolic link instead of a hard link
  -f      remove existing destination files
  -n      treat LINK_NAME as a normal file if it is a symbolic link to a directory
  -v      print name of each linked file
      --help display this help and exit
```

`readlink`:

```
readlink - print resolved symbolic links or canonical file names

Usage: readlink [OPTIONS] FILE...

Options:
  -f      canonicalize by following every symlink in every component of the given name recursively
      --help display this help and exit
```

`stat`:

```
stat - display file or file system status

Usage: stat [OPTION]... FILE...

Options:
  -c FORMAT   use the specified FORMAT instead of the default
      --help  display this help and exit
```

`ls`:

```
ls - list directory contents

Usage: ls [OPTION]... [FILE]...

Options:
  -a, --all            do not ignore entries starting with .
  -A, --almost-all     do not list . and ..
  -d, --directory      list directories themselves, not their contents
  -F, --classify       append indicator (one of */=>@) to entries
  -h, --human-readable with -l, print sizes like 1K 234M 2G etc.
  -l                   use a long listing format
  -r, --reverse        reverse order while sorting
  -R, --recursive      list subdirectories recursively
  -S                   sort by file size, largest first
  -t                   sort by time, newest first
  -1                   list one file per line
      --help           display this help and exit
```

## 6. Oracle cases

The builder of each slice writes these cases and records them (§1). Group A is strict (empty diff, no
local key); Group D records the same snapshot, keys it locally by its `P-L9b-<n>`/`S-L9b-<n>` id, and
proves §5 by the positive per-step assertions of §2.4 item 5 (unaffected steps by snapshot equality);
the limit cases carry `engine.executionLimits` and also get a direct `limitName` assert (§7 gate 4).
Case ids are `l9b-s<n>/NN-<slug>`. Two listed ids are an exception in kind: `l9b-s2/25-virtclock`
(`S-L9b-1`) and `l9b-s7/13-ls-recent-window` (`S-L9b-2`) are *direct-only* — no case file is written,
no snapshot is recorded, no local key exists, and no snapshot-based negative control is possible or
required; each is proved only by the exact direct assertions of §7 gate 3, transcribed from §5. No
other id may claim this exemption.

### 6.0 Case-design rules (binding on every list below)

1. A case never compares a reference "now", a minted random name, an inode number or a host timezone
   effect against a literal: `date` without `-d` and the relative keywords are asserted only by
   booleans inside one step (comparing two `date` outputs of the same exec) or in direct tests against
   the virtual clock; `ls -l` strict cases fix every listed mtime first (rule 3).
2. Scripts use only what is on `main` (`echo printf cat head tail wc cut grep egrep fgrep env basename
   pwd` and the shell's builtins) plus the slice's own commands — except S7's two fixture needs
   (`touch -d` of S5 for mtimes, `ln -s` of S6 for link entries), whose cases carry the pending key
   (§2.4 item 6). In particular no case pipes through another slice's command to observe bytes (S3
   never uses S2 `base64`; byte outputs are compared as snapshot bytes and by `wc -c`). A second `-`
   after stdin was drained never appears (except `paste`, whose shared queue is the point of §5.17.2).
3. Mtimes are fixed only by `touch -d '<datetime string>'` — never by `-d @N` (`P-L9b-11` makes `@`
   differ). For strict `ls -l` the datetime is before 1969-07-03 (the *old* form on both clocks) and in
   the middle of a day (`1965-03-04 12:00:00`) so the UTC day both engines render is the same. `stat`'s
   Modify line is never snapshot-compared: the block case drops it with `grep -v '^Modify:'` and direct
   tests assert it exactly.
4. `mktemp` steps run in a subshell `( … )`, print only shapes (prefix with the random tail removed by
   expansion, lengths, existence booleans), and those cases set `"capture": { "fs": false }`. Mode,
   charset and draw order are direct-test subjects. The same subshell wraps any step that would leave a
   now- or random-bearing variable in the step environment (the replay compares whole step envs).
5. Each slice opens with `01-help` (`--help` of every command that has one, plus the rejection row of
   those that do not) and a `02-coverage` case with `"capture": { "coverage": true }` whose steps use
   each flag of §5.33 for the slice once as that exact word.
6. Snapshot Group D isolation: a case keyed in the local map lists its divergent step indices (in the test file
   and the report); every other step of that case is asserted by snapshot equality (§2.4 item 5). A
   builder who cannot state the indices splits the case so the strict steps become their own Group A
   case within the slice's tail ids — whole-case skip without per-step proof is forbidden.
7. Direct-only isolation: the two direct-only ids of the §6 introduction have no divergent indices,
   no snapshot equality and no negative control. Their direct tests assert exact `stdout`, `stderr`
   and `exitCode` for every listed step (§7 gate 3); a boolean-only or shape-only check does not meet
   this rule.

### 6.1 Slice S1 (22 cases)

Shared files (a case adds what it names): none by default; `12`/`13` add `mytool` (mode 493) and
`notexec`; `17` has `d/f`.

| Id | What (steps in order) |
|---|---|
| 01-help | `dirname --help`, `dirname /a/b --help`, and one `--help` step per other S1 command |
| 02-coverage | coverage capture: `which -a cat`, `which -s cat` |
| 03-dirname-plain | the §5.1.2 rows one per step: absolute, relative, `a`, `a/`, `a//b//`, `''`, `.`, `..`, `./a`, `../a`, `-`, three operands at once, backslash bytes, `//a//b` |
| 04-dirname-roots | Group D `P-L9b-1`: `dirname /`, `dirname //`, `dirname /a` |
| 05-dirname-scan | Group D `P-L9b-1`: `dirname -z /a/b /c` (NUL bytes), `dirname --zero a/b`, `dirname -- -a/b`, `dirname --bogus x`, `dirname -x /a`, bare `dirname` |
| 06-printenv-list | case env `{MYA:1, MYB:two}`: full listing, `printenv MYA MYB`, `printenv HOME`, `printenv ''`, `printenv A=1` |
| 07-printenv-missing | `printenv NOPE` (1), `printenv MYA NOPE MYB` (prints two, 1), `C=3 printenv C` (prefix prints) |
| 08-printenv-export-set | Group D on the `env` row `P-L9b1-1` (§9.3 item 1): `U=3; printenv U; echo $?` prints nothing and 1, `U=3; printenv` has no `U=`, `export U=3; printenv U` prints 3, `export U=3; printenv` lists it |
| 09-printenv-scan | Group D `P-L9b-2`: `printenv -0 MYA` (NUL bytes, stdoutKind), `printenv --null MYA MYB`, `printenv -0` listing, `printenv --bogus`, `printenv -x HOME`, `printenv -- MYA` |
| 10-which-basic | `which cat`, `which cat ls`, `which nosuchcmd` (1), `which cat nosuchcmd ls`, `which` alone |
| 11-which-all-silent | `which -a cat` (two paths), `which -a grep`, `which -s cat`, `which -s nosuchcmd`, `which -as cat` |
| 12-which-path | fixture files: `which mytool` (not found), `PATH=/home/user:/usr/bin:/bin which mytool`, `PATH=:/usr/bin which mytool`, `PATH= which cat`, `unset PATH; which cat`, `which cd` (1), `which echo`, `which printf` |
| 13-which-slash | Group D `P-L9b-3`: `which /home/user/mytool`, `which ./mytool`, `which /usr/bin/cat`, `which /usr/bin/nosuchcmd`, `which -- ./mytool` |
| 14-which-scan | `which --bogus cat`, `which -x cat`, `which -- cat` |
| 15-whoami-hostname | bare, with words, with `-x`/`--bogus`, step envs `USER=alice`, `HOSTNAME=myhost`, one `replaceEnv` step with both empty |
| 16-clear | bare (bytes), with words, with `-x`, `TERM` empty, `TERM=dumb` |
| 17-cwd-relative | cwd `/home/user/d`: `dirname ../d/f`, `dirname f`; Group D step: `which ../mytool` |
| 18-pipeline | `dirname /a/b/c \| cat`, `printenv MYA \| wc -c`, `which cat \| head -n 1` |

Ids 19-22 are the sharpening repeats the table in §2.3 allows: `which` with ten mixed programs, `dirname`
of `-z` on five operands, `printenv` of ten mixed hit/miss names, and `whoami`/`hostname`/`clear` inside
command substitution and a pipeline. The builder names and fills them; their behaviours are all pinned
by the rows above.

### 6.2 Slice S2 (34 cases)

Shared files: `short.txt` (`hello\n`), `sixty.txt` (60 times `a`), `bin.dat` (base64 of
`00 ff 0a 61 80 ff 0a`), `enc.txt` (`AAEC\n`), `d/k.txt`.

| Id | What |
|---|---|
| 01-help | one `--help` step per command; `seq --help` records its number error |
| 02-coverage | exact words: `seq -w 1`, `seq -s , 1`, `date -d @0 +%s`, `date -u +%s` replaced by `date -u -d @0 +%s`, `date -I -d @0`, `date -R -d @0`, `base64 -d short.txt`, `base64 -w 4 short.txt`, `printf -v v x` |
| 03-seq-basic | `3`, `2 4`, `1 2 7`, `5 -1 1`, `0`, `-3`, `3 1`, `2 2`, `0 0`, `10 -2 0` |
| 04-seq-decimals | `1.5 3`, `0.1 0.1 0.3`, `0.3 -0.1 0.1`, `1 0.01 1.03`, `1.50 2.5`, `1e-2 3e-2`, `1e-7 2e-7`, `0.000001 0.000002`, `1 2 5.5`, `-0.5 0.5`, `007 9`, `+1 +3`, `5.`, `.5 2`, `1e2 \| wc -l` |
| 05-seq-width-sep | `-w` rows: `8 10`, `99 100`, `-100 -99`, `-1 1`, `100 -1 98`, `1.5 2.5`; separators: `-s , 3`, `-s ', ' 3`, `-s '' 3`, `-s, 3`, `-s '\n' 3` (literal), options between operands (`seq 1 -w 3`, `seq 1 -s , 3`), `seq -- 3` |
| 06-seq-errors | bare, `a`, `1 a 3`, `3abc`, `0x10` (empty), `1e` (prints 1), `''`, `' 3'`, zero increments (`1 0 5`, `1 0.0 5`, both quoted as the parsed `0`, E19), fourth word ignored, `--separator=: 3`, `-f %g 3`, `-s` last word |
| 07-seq-limit | `maxLoopIterations: 1000`: `seq 9999999999999998 10000000000000000` (nothing on stdout, 126), `seq 2000 \| wc -l` (126), `seq 1000 \| wc -l` (1000) |
| 08-date-epoch | `date -u -d @0` default plus `'+%F %T %s'`, `'+%a %b %e %j %u %w %Z %z'`, `'+%c'`, `'+%D %r %R'`; `@-1`, `@1700000000`, `@253402300799`, `--date=@86400 +%F`, `--date @86400 +%F` |
| 09-date-grammar | strict (day-safe values): `2024-01-02T03:04:05Z`, `2024-01-02T03:04:05+02:00`, `2024/01/02`, `01/02/2024`, `2024-01-02`, `2024-01-02 12:00` (naive, `'+%F'`), `Jan 2 2024`, `2 Jan 2024` |
| 10-date-invalid | `garbage`, `''`, `@0.5`, `@ 5`, `2024-13-01`, `2024-01-32`, `2024-01-02T23:59:60Z`, `2024-01-02 25:00`, `-d` with no word, `@99999999999999999999` |
| 11-date-rollover | `2024-02-30` → `2024-03-01`, `2023-02-29` → `2023-03-01`, `2024-02-31` → `2024-03-02`, `2024-04-31` → `2024-05-01`, `2024-01-02T24:00:00Z` → next day (all with `-u '+%F %T'`) |
| 12-date-forms | `-I`, `--iso-8601`, `-R`, `--rfc-email` on `@0`; bare `+`; `+a +%Y` last wins; `'+%Q %% %'` literals |
| 13-date-scan | `date -x`, `date --bogus`, `date -Iseconds`, `date -s x` (bundle `s`), `date foo` with a boolean same-day check, `TZ=EST5 date -d '2024-06-15 12:00:00' '+%F'` |
| 14-date-relative | booleans in-step: `now` same `%F` as no `-d`; `today` same; `tomorrow` different; `yesterday` different; statuses of `next day`, `+1 day`, `1 day ago`, bare `03:04:05` (invalid dates) |
| 15-base64-encode | stdin via `printf`, `short.txt`, empty stdin (`; echo end`), `sixty.txt` default wrap, `-w 0` (no trailing newline), `-w10`, `--wrap=10`, `--wrap 10`, `-w 1.5` |
| 16-base64-decode | `aGVsbG8K`, embedded newline and space, `!!!` (empty), `====` (empty), `YWI` → `ab`, `YQ` byte count, `enc.txt` byte count through `wc -c`, `-d bin.dat`-style binary round trip (`base64 bin.dat \| base64 -d \| base64`) |
| 17-base64-operands | missing file, directory operand `d`, two files = one stream, file then missing file (no stdout), `-` stdin operand, `-- short.txt` |
| 18-base64-scan | `-w abc`, `-w -1`, trailing `-w`, `-i`, `--ignore-garbage`, `--decode short.txt` (works), `-x`, `--bogus`, `-dw0` bundle on stdin |
| 19-sleep-basic | `sleep 0`, `sleep 0.01`, `sleep 0.01 0.02`, suffixes `0.01s`, `0.0001m`, each `; echo ok` (never a real-second assert) |
| 20-sleep-grammar | bare, `abc`, `-1`, `1x`, `0.01S`, `0.01sm`, `Infinity`, `''`, bare `s` (invalid); `.5`, `1e-3`, `+0.01`, `0.`, `00.10` (legal, each `; echo ok`); bad second word after good first |
| 21-printf-v-basic | the five §5.11 happy steps: assign+echo, value reuse inside a later `-v`, exported stays exported (`env \| grep '^ev=new'`), newline inside value counted by `wc -c`, `_underscore` and `A1` names |
| 22-printf-v-scope | array untouched (`${a[0]}`/`${a[1]}`/`$a`), function local not leaked, function new variable, `declare -i` literal `2+3`, pipeline stage assignment invisible afterwards, nameref step (`declare -n r=target; target=old; printf -v r newval`, then print `$r`, `$target` and `declare -p r` — §5.11) |
| 23-printf-v-errors | missing var word (1), `1bad` (2), `a-b` (2), `-v v` no format (2), read-only variable (1) |
| 24-printf-forms | `printf -- '-%s\n' x`, `printf '-%s' x` (format), `printf -x`, `printf '%s' --help` (help), `printf -v v -- 'q'`, bare `printf` (2) |
| 25-virtclock | Direct-only, no snapshot and no negative control (§6 introduction; no oracle recording is possible against a real clock): exact direct assertions in a fresh shell (§7 gate 3) — `date -u` at epoch, `sleep 3661` then `date -u` and `printf '%(%H:%M:%S)T' -1` both at `01:01:01` while `printf '%(%H:%M:%S)T' -2` stays at `00:00:00` (shell start, §5.11), in a separate fresh shell `sleep 90; echo $SECONDS` → 90, a bad interval after a good one advances nothing (`S-L9b-1`) |
| 26-yes-basic | `yes \| head -n 3`, `yes abc \| head -n 2`, `yes a b c \| head -n 1`, `yes '' \| head -n 2`, `yes -- x \| head -n 1` |
| 27-yes-scan | `yes -n \| head -n 1` (the dash-quoting message), `yes --bogus \| head -n 1` (unrecognized), `yes -- abc \| head -n 1` |
| 28-yes-loopcap | `maxLoopIterations: 5`: `yes`, `yes hello`, `yes \| wc -l` |
| 29-yes-outputcap | `maxOutputSize: 25` (`yes abcdefghij` two lines, `yes x \| wc -c` = 24), `maxOutputSize: 5` (126 row), `maxStringLength: 25, maxOutputSize: 1000` (two lines) |

Ids 30-34: `date` civil corners (leap day 2000 vs 1900, `@-86400`, year padding `%Y` of 999 and 10000
through grammar row 4) plus the Group D `P-L9b-16` steps (JS-valid strings outside §5.8.1 — an RFC/GMT
form and a six-digit fraction — answering "invalid date"), `base64` limit cases with
`engine.executionLimits` (encoded size, wrapped-line newline count at small `maxArrayElements`, output
size on encode, decoded and output size on decode — the §5.9 table's texts, 126, no stdout), `seq`
output behaviour under `maxOutputSize: 25` (records whichever answer the reference gives and amends
§5.32 row 2's `seq` mention if needed), `sleep` saturations (`sleep 1e3` legal and immediate-virtual,
`sleep 100000000d` likewise), and one shared mixed pipeline case per command. The builder names them at
record time.

### 6.3 Slice S3 (26 cases)

Shared files: `dup.txt` (`a a b a c c c b`), `case.txt` (`A a B b`), `nonl.txt` (`x x y` no final newline),
`lines.txt` (blank-line mix), `f1.txt` (4 lines), `f2.txt` (2 lines), `f3.txt` (3, no final newline),
`uni.txt` (`héllo`, `☃ab`), `bin.dat` (base64 of `61 ff 62 0a 63 80 0a`), `e.txt` (empty), `many.txt`
(12 times `q`, then `z`), `sect.txt` (nl delimiter shapes as data).

| Id | What |
|---|---|
| 01-help | `--help` per command (tac records its missing-file answer) |
| 02-coverage | exact words: `uniq -c`, `-d`, `-u`, `-i`; `nl -b a`, `-n ln`, `-w 3`, `-s :`, `-v 2`, `-i 2`; `paste -d ,`, `-s` — one step each on `dup.txt`/`f1.txt` |
| 03-uniq-basic | plain, stdin, `-i case.txt`, `nonl.txt`, empty input, empty stdin with `-c` |
| 04-uniq-count-filter | `-c` (width 4, count 12 in `many.txt`), `-d`, `-u`, `-dc`, `-du`, `-ud`, `--count`, `--repeated`, `--unique`, `--ignore-case`, `-i -c` on `a/A` |
| 05-uniq-operands | Group D `P-L9b-4`: `uniq dup.txt out.txt; cat out.txt` (fs diff), `uniq a b c` (extra operand), `uniq in.txt in.txt` in place, `uniq in.txt d` (write error), `uniq - out.txt` with stdin, missing input |
| 06-uniq-scan | `-x`, `--bogus`, `-D`, `-f 1`, `-s 1`, `-w 1`, `uniq -- -c` (file named `-c` missing) |
| 07-tac-basic | one file, no-final-newline file, empty file, stdin (`1 2 3` and unterminated), `tac -` |
| 08-tac-multi | Group D `P-L9b-5`: `tac f1.txt f2.txt` (both reversed in order), missing middle file (`f1 nope f2`, status 1, both printed), `tac -s : f1` (file `-s`), `tac -- f1` (file `--`) |
| 09-rev-basic | files, unicode lines, blank lines, unterminated, empty, stdin unterminated |
| 10-rev-text-vs-bytes | strict: combining-mark line as direct snapshot bytes (scalar order in the recorded stdout; no other slice's command); Group D `P-L9b-7`: `rev bin.dat` as direct snapshot bytes plus `rev bin.dat \| wc -c` (length unchanged — bytes preserved, never `base64`); `\r\n` line as a plain `rev` step |
| 11-rev-operands | Group D `P-L9b-6`: missing file (operand-as-typed message), `f1 nope` (first still prints), `-x` invalid, two files concatenated in order |
| 12-nl-styles | default, `-ba`, `-bt`, `-bn`, `-b a` attached/separate, blank-line field spaces, `sect.txt` (delimiters as data) |
| 13-nl-format | `-n ln/rn/rz`, `-w 2`, `-w 1 -ba`, width overflow (`-v 9998` across two files), `-s ': '`, `-s ''`, `-ba -w3 -s:`, stdin unterminated |
| 14-nl-numbers | `-v 10`, `-i 5`, `-v -3`, `-i 0`, counter carries across `f1 f2`, `rz` of a negative start |
| 15-nl-errors | `-b xyz`, bare `-b`, `-n xx`, `-w abc`, `-w 0`, `-x`, `--bogus`, `-h a`, `-p` (all invalid) |
| 16-nl-operands | Group D `P-L9b-6`: missing middle file keeps numbering of the printed ones; missing only (nothing on stdout, one diagnostic) |
| 17-paste-parallel | two files unequal lengths, three files, empty side `e.txt` left and right, unterminated side `f3`, single file |
| 18-paste-delims | Group D `P-L9b-8`: `-d,`, `-d ',:'` cycle, `-d ''`, `--delimiters=,`, escape rows `-d '\n'`, `-d '\t'`, `-d '\\'`, `-d '\0'`, two-delimiter cycle over three files, UTF-8 delimiter `é` |
| 19-paste-serial | `-s` one file, `-s` two files, `-s -d,`, `-s -d ',:'` cycle restart per file |
| 20-paste-stdin | `paste - -` (4 stdin lines paired), `paste - - -` (5 lines), `paste -s - -` (dealt 1,3,5 / 2,4), `paste f1.txt -` with stdin, no FILE (usage line, 1) |
| 21-paste-errors | missing file cancels output, middle missing (`f1`), `-d` with no word, `--bogus`, `-x`, `paste -- f1.txt` |
| 22-limits-input | `maxInputBytes: 12`: `uniq`/`tac`/`rev`/`nl`/`paste` on a 13-byte file — stderr `bash: <cmd>: aggregate input size limit exceeded (12 bytes)`, `limitName` `maxInputBytes`, 126, no stdout (§5.32 row 1); plus a two-file 7+6-byte step proving the aggregate (not per-file) count |

Ids 23-26: folded-case-only difference under `-i` with non-ASCII letters (records the `unverified` of
§5.13 and amends it), `rev` of a 300-byte single line, `nl` with `-w 20` and a 25-digit start attempt
(`-v` overflow rows of §5.16), and one mixed pipeline per command. Named at record time.

### 6.4 Slice S4 (16 cases)

Shared files: `a.txt` (`one`, two blanks, `four`), `b.txt` (`b1 b2` unterminated), `e.txt` (empty),
`tab.txt`, `ctrl.dat` (bytes 00-0f), `high.dat` (bytes 80 81 82 9f a0 c3 a9 fe ff 0a), `all.dat`
(bytes 0-255), `d/k.txt`.

| Id | What |
|---|---|
| 01-help | `cat --help`, `tee --help` |
| 02-coverage | exact words `-A -b -e -n -s -t -v` on `a.txt`, `tee -a` once |
| 03-cat-plain | files in order, blank squeeze state off, `b.txt` then `a.txt` concatenation mid-line, stdin, `-` operand, `a.txt - < b.txt` |
| 04-cat-number | `-n`, `-b`, `-n -b` and `-b -n` (both give `-b`), numbering across two files, unterminated last line numbered |
| 05-cat-squeeze-show | `-s` incl. across operand boundary (first file ends blank), `-E` (incl. unterminated: no `$`), `-T tab.txt`, `-e`, `-t`, `-A` on `tab.txt` |
| 06-cat-visible-bytes | `-v ctrl.dat`, `-v high.dat`, `-A all.dat \| wc -c`, underline: full 0-255 byte table is asserted by length and by the two small files exactly |
| 07-cat-operands | missing middle (others print, 1), directory `d`, empty operand `''`, `-- -n` (file named `-n` absent), `empty e.txt` with `-b` |
| 08-cat-scan | `-x`, `--bogus`, `--number`, `--squeeze-blank`, bundles `-ns`, `-vn`, `-u` accepted — an unknown option prints **nothing** (stdout empty though operands exist) |
| 09-tee-basic | `printf 'hi\n' \| tee f1.txt` (stdout + fs), two files, then overwrite vs `-a` across steps, `--append` |
| 10-tee-empty | empty stdin creates the files (`wc -c` proves 0), `tee` alone = cat of stdin |
| 11-tee-dash | Group D `P-L9b-9`: `printf 'V\n' \| tee -` prints twice, creates nothing |
| 12-tee-write-errors | Group D `P-L9b-9`: `tee no/dir/f.txt` (diagnosed, stdout still full, 1), `tee d` (directory), one bad + one good file (good one written), `-a` on the bad path |
| 13-tee-scan | `-i`, `-x`, `--bogus` (nothing written, stdin not echoed — the scan fails first) |
| 14-streaming-big | a 3000-byte file through `cat` and through `cat -n` counted by `wc` (line numbers continue past 256-byte pieces) |

Ids 15-16: `cat -s` where the file *starts* with three blank lines, and `tee` in a three-stage pipeline
mid-position (`printf … | tee f | wc -c`). Named at record time.

### 6.5 Slice S5 (30 cases)

Shared files: `a.txt`, `d/f.txt`, `d/sub/g.txt`. mktemp cases set `"capture": { "fs": false }` and obey
§6.0 rule 4 (subshells, shapes only).

| Id | What |
|---|---|
| 01-help | `rmdir --help`, `chmod --help`, `mktemp --help`, and the `--help` rejections of `mkdir`, `rm`, `touch` |
| 02-coverage | exact words for §5.33 S5 (mktemp's inside subshells: `-d -u -q -p -t` against a fixture `td/` dir) |
| 03-mkdir-basic | create + fs, two at once, `-v` lines, trailing slash operand |
| 04-mkdir-errors | existing (1), missing parent, mixed good/bad order (third still made), no operand, `mkdir ''`, `mkdir .` |
| 05-mkdir-parents | `-p x/y/z`, `-p` existing ok, `-p` over a file, `--parents`, `-pv` one verbose line per operand (also when existing) |
| 06-rmdir-basic | empty removed, multi-operand with middle failure (others still run), `-v` lines, `--` form |
| 07-rmdir-errors | non-empty, missing, file operand (`Not a directory`), no operand |
| 08-rmdir-parents | `-p a/b/c` chain removed with three `-v` lines leaf-to-root; Group D `P-L9b-10`: `-p` with a file in the parent → the leaf goes, the parent reports `Directory not empty`, status 1 |
| 09-rm-basic | file, several, missing (1), `-f` missing (0), `--force`, `--` then a file named `-x` (created in script), empty operand, `.`, `..` |
| 10-rm-dirs | dir without `-r` (also empty dir), `-r` tree, `-rf` tree, `-R`, `--recursive`, `-v` one line per operand incl. the tree |
| 11-rm-scan | `-x`, `--bogus`, `-d`, `-i`, bare `rm`, bare `rm -f` (symlink operands need `ln`, an S6 command, so no oracle case uses one; they are covered by S5 direct tests through the JS `fs.symlink` API, §7 gate 3) |
| 12-rm-cwd | from cwd `d`: `rm f.txt`, `rm -r sub`, `rm ../a.txt`, then `rm .` and `rm ..` from inside (both the `Is a directory` row, nothing removed) |
| 13-touch-create | new file (fs, mode 0644), existing file content untouched, two operands, nested `dir1/sub/f.txt` (parents made), directory operand ok, empty operand ok |
| 14-touch-date-strings | `-d '1965-03-04 12:00:00'` and `-d @0` succeed and create (fs diffs carry no times, so the stored instants themselves are asserted in JS direct tests; no S2/S6 command is used to read them back) |
| 15-touch-ref-stamp | Group D `P-L9b-11` + `P-L9b-16` (direct-verified times): `-r ref.txt file` where `ref.txt` was `-d`-set (asserted in direct tests), missing reference diagnostic (oracle step), `-t 196503041200.30` (direct), `-t abc` diagnostic (oracle), `touch -d '<RFC/GMT form outside §5.8.1>' file` → `invalid date format`, status 1, nothing touched (`P-L9b-16`; the reference accepts and stamps) |
| 16-touch-flags | `-c` missing (silent), `--no-create` missing, `-a` only / `-m` only (mtime change asserted via direct tests; oracle steps pin statuses), no operand |
| 17-touch-scan | unknown `--bogus`, `-x`, `-h` (invalid), missing value row |
| 18-chmod-octal | `600`, `64`, `0644`, `4755`, `0000`, `12345`, `0` (fs modes), several files, directory operand |
| 19-chmod-symbolic | `u+x`, `go-w`, `a=r`, `+x`, `+w` (no umask), `u+s`, `o+t`, `u=rwx,g=rx,o=`, `a-rw`, `u+`, `=x` (fs modes) |
| 20-chmod-x | Group D `P-L9b-12`: `a+X` on a 0640 file (no x added), `a+X` on a 0755 directory, `a+X` after `a-x` on a directory |
| 21-chmod-errors | `xyz`, `999`, `u`, `q+x`, `g=u`, bare `chmod`, `chmod 600` (plain missing operand, E17), missing file, mixed operands continue |
| 22-chmod-verbose-recurse | `-v` same-mode wording, `-R` tree (dir+files fs modes), `--recursive`, `--verbose`; `--reference=` unrecognized |
| 23-chmod-scan | `-x` as MODE, `chmod -- 600 f`, options after MODE treated as files |
| 24-mktemp-default | shapes: default in a volume **with** `/tmp/` seeded by a fixture file; without it → the failed-to-create row; `-d` directory shape |
| 25-mktemp-template | `foo.XXXXXX` relative, `subd/zz.XXXXXX`, absolute template, `XXX` (3), no-X and 2-X failures, second operand row |
| 26-mktemp-dirs | `-p subd`, `-p missing` (fails), `--tmpdir=subd`, `--tmpdir subd` (subd is the template → too few), `-t zz.XXXXXX`, `TMPDIR` via `-t` and bare `--tmpdir` |
| 27-mktemp-suffix-dry | `--suffix=.txt` default and with template, suffix with slash, `-u` (does not exist afterwards), `-q` on a bad template (status, no stderr), two successive names differ (in the subshell as booleans) |
| 28-mktemp-meta | `mktemp --version`, `-h`, `--bogus` (unknown option rows of the GNU scan) |

Ids 29-30: `mkdir -p` onto a path whose parent is a file (VFS makes it — fs diff), and `rm -r` of `''`/`.`
from inside a fixture cwd. Named at record time.

### 6.6 Slice S6 (30 cases)

Shared files: `a.txt`, `b.txt`, `d/f.txt`, `d/sub/g.txt`, `modefile` (mode 384). Symlinks are made in
-case scripts with this slice's own `ln`.

| Id | What |
|---|---|
| 01-help | `--help` per command |
| 02-coverage | exact words: `cp -r -R -n -p -v`, `mv -f -n -v`, `ln -s -f -n -v`, `readlink -f -e`, `stat -c %s`, `stat -L` |
| 03-cp-basic | file→new, file→existing (mode becomes source's — fs), file→dir, file→`d/`, modes travel (`modefile` plain and `-p`) |
| 04-cp-multi | two files→dir, two files→file (target error), missing source among several |
| 05-cp-dirs | dir without `-r` (omitted line), `-r` tree fs, `-R` file, `-r d/sub` copy, `-r` file+dir mixed onto a new name (target error); Group D `P-L9b-17` steps: `-r` onto an existing dir with a destination-only file (merge: extra file stays — fs), dir onto existing file (`File exists`, earlier placements stay) |
| 06-cp-checks | same literal key incl. `./`/`..` spellings (D `P-L9b-13`), into-itself literal (D), file onto its own symlink (link node replaced, not same-file), symlink-to-dir with `-r` (link copied, no into-itself), `-n` existing (silent, content kept), `-n` fresh, auto-parent destination `no/dir/f` |
| 07-cp-verbose-scan | `-v` one file and `-v` into a dir (D quoting), `--verbose`, `-a`/`-f` invalid, `--bogus`, bare `cp`, one operand, `--` |
| 08-cp-symlink | link copied as link (fs kind+target), tree with an inner link (`readlink` proves it) |
| 09-mv-basic | rename, move into dir, overwrite existing, mode travels, `-f` plain |
| 10-mv-checks | same file (silent no-op, a strict step, E23), into own subdir (D), `-n` existing leaves both, auto-parent dest, dir into dir (`e1`→`e2/e1`), two sources with a non-dir last |
| 11-mv-verbose-scan | `renamed …` forms (D), `--verbose`, missing operands texts, `--bogus`, `-x` |
| 12-ln-hard | create + content, append-to-original isolation (copy-on-write fs proof), existing dest (`File exists`), `-f` replace, `-v` line |
| 13-ln-sym | `-s`, byte-exact relative target via `readlink`, dangling target ok, absolute target, `--symbolic`, `-sv` bundle |
| 14-ln-force-deref | `-sf` replaces a link-to-dir itself (not inside), `-sn` without `-f` still `File exists`, long forms of §5.28 |
| 15-ln-errors | no/one/three operands, directory as LINK_NAME with two operands (`File exists`), missing hard target, dir hard target, `-x`, `--bogus` |
| 16-readlink-plain | symlink, regular file (silent 1), missing (silent 1), mixed operands (prints the links, 1) |
| 17-readlink-canon | `-f` plain file, `./a`, `d/../a`, chain a→b→file, intermediate dir-link **not** resolved, dangling final prints would-be path, missing prints absolute |
| 18-readlink-loops | self loop and two-cycle print the closing path, status 0 |
| 19-readlink-scan | `-e`, `-m`, `-n`, `-q`, `-v`, `-z` invalid; `--canonicalize`; no operand |
| 20-stat-fmt-common | `%n %s %a %A %F` on file/dir, `%U %G %u %g`, `%N`, literal `%Y %X %Z %W %h %b %B %o %i %d`, `%%`, unknown `%Q`, trailing `%`, `%05s` and `%-10n` literal, empty format |
| 21-stat-modes | mode strings for `4755 2755 1755 4644 1644 7777 0000 12345` (no s/t letters; set by `chmod` — an S5 command: use fixture `files` modes instead (case files carry the modes, no cross-slice command) plus one `chmod`-free `stat` of `modefile`) |
| 22-stat-links | followed symlink (`%F` regular file, target fields), dangling (`cannot stat`), link to dir |
| 23-stat-default | default block via `grep -v '^Modify:'` for file and dir; Blocks of 0/511/512/513/3000-byte fixtures in the same case |
| 24-stat-operands | missing middle (others print, 1), `.`, `/`, several with one format |

Ids 25-30: `cp` of a file onto an existing directory key (node replaced, descendants stay — fs,
`P-L9b-17`), `mv` of a directory over a non-empty directory (into-it/merge form), `ln` where
LINK_NAME's parent is missing, `cp`/`mv` traversal-limit cases with small
`maxTraversalDepth`/`maxTraversalEntries` (126, `limitName` asserted directly, §5.32 row 12), `stat`
of `/home` and `.` (kinds only), one pipeline per command. Named at record time. Directory mode
and mtime themselves (fresh `0o755` with mtime 0 vs merged mode and mtime kept, `P-L9b-17`) are
asserted exactly in JS direct tests through the `fs`
API for `cp` and `mv`, fresh and merged alike, because case `files` cannot fixture a directory mode
without S5 `chmod` and the `fs` diff carries no times (§7 gate 3).

### 6.7 Slice S7 (18 cases)

Shared files: `banana.txt`, `Apple.txt`, `cherry.txt`, `.dotfile`, `.dotdir/x`, `sub/inner.txt`,
`sub/deep/leaf.txt`, `exec.sh` (mode 493), `small` (1 byte), size fixtures for 10. Link fixtures come
from `ln -s` in-step; mtime fixtures from `touch -d '1965-03-04 12:00:00'`-style steps (§6.0 rule 3) —
exactly the cases whose scripts use those words (at minimum 07, 09, 10, 11, 12, 15) are pending under
`pending-fixtures-s5-s6` in S7's own test file until the post-S5/S6 replay gate (§2.4 item 6). Two of
them are pending Group D cases: case 12, Group D on true modes (`P-L9b-15`), and case 15, Group D
(`P-L9b-14`), because both need `ln -s` to build their fixtures. Before base `B` (§2.4 item 6) both
are *pending*, not passing, and neither is verified nor excluded on its row key, because for each of
them the row-key report, the §2.4 item 5 positive assertions and the §7 gate 2 negative control are
all deferred. At the post-S5/S6 replay gate each of cases 12 and 15 must meet those duties in full
under its own row key (case 12 under `P-L9b-15`, case 15 under `P-L9b-14`): it reports `excluded` on
that key, it passes the exact positive per-step assertions of §2.4 item 5 with unaffected steps by
snapshot equality, and it passes the confined negative control of §7 gate 2.

| Id | What |
|---|---|
| 01-help | `ls --help` |
| 02-coverage | exact words `-a -A -d -F -h -l -r -R -S -t -1` (eleven steps) |
| 03-ls-basic | bare, `.`, absolute dir, `sub`, `sub/`, one file, `sub/..` |
| 04-ls-hidden | `-a` (with `.`/`..` first), `-A`, `--all`, `--almost-all`, `-1` |
| 05-ls-multi | file+dir (headers, order by class), dir+file reversed input order, two dirs, one dir twice, missing among present (status 2), missing alone, `''` operand |
| 06-ls-sort | name order fixture incl. `Åland`, `é`, `😀`, `ﬀ`, `zzz` names made by fixture files; `-r` whole reversal |
| 07-ls-sort-size-time | `-S` with size ties, `-Sr`; `-t` after `touch -d` fixes at 100/200/300-second-spaced 1965 dates, `-tr` |
| 08-ls-dashd | `-d` dir, `-d` file+dir sorted as one list, `--directory .`, `-d` missing (`cannot access` form) |
| 09-ls-classify | `-F` dir/exec/plain, `-F` with link entries (`@`, dangling `@`), `--classify` |
| 10-ls-long-files | `-l` of touched-1965 files only (old form), one file operand (no `total`), size-field minimum width with a 123456-byte file, dir operand `total` = entry count, empty dir `total 0` |
| 11-ls-long-human | `-lh` over the size fixtures 1023/1024/1536/1999/1048575/1048576/123456/3000 (times touched to 1965 first) |
| 12-ls-long-links | Group D part on true modes (`P-L9b-15`): entries that are links (followed fields, no arrow), dangling entry (fallback fields, `Jan  1 00:00`), `-l` operand link to dir (lists it), `-ld` operand link (target line), mode of a `chmod`-free fixture with mode 0 (`----------`) |
| 13-ls-recent-window | Direct-only, no snapshot and no negative control (`S-L9b-2`, §6 introduction): exact direct `ls -l` line assertions (§7 gate 3) — an untouched (epoch-0) file renders `Jan  1 00:00`, mtimes fixed by the JS `fs.utimes` API to 1969-12-01 render recent and to 1969-01-01 render the year, in a direct test (no `touch` needed) |
| 14-ls-recursive | `-R`, `-R sub`, `-R .` (headers `./sub`), `-R` with a file operand too, `-Ra sub` |
| 15-ls-recursive-link | Group D `P-L9b-14`: `-R` on a symlink-to-dir operand descends two levels |
| 16-ls-errors-scan | unknown long/short options (`--format=long`, `-x`, `-s`, `-i`, `-L` — all unrecognized/invalid with status 1), `--` then operand `-l` (a file), `-l` missing + present (status 2) |

Ids 17-18: `-l` with two directory operands (block separation and per-dir `total`), and a deep `-R`
three-level tree with a failing operand in front. Named at record time.

## 7. Exit gates (each slice, binary)

1. `make check` green (clippy zero warnings on the slice's files), and the lane's size and R4 reports
   delivered (§8).
2. `node --test test/parity/l9b-s<n>.test.mjs`: every Group A case diffs empty with no local key
   loaded (S7 only: its pending set of §2.4 item 6 — Group A and Group D cases alike, cases 12
   (`P-L9b-15`) and 15 (`P-L9b-14`) included — may instead report *pending* before base `B`; at the
   post-S5/S6 replay gate there the Group A cases must diff empty and each formerly pending Group D
   case (cases 12 and 15) must meet (a), (b) and the
   negative control below in full); every other snapshot Group D case (a) reports `excluded`
   under its row key — never counted as a pass — and (b) passes the exact positive per-step
   assertions of §2.4 item 5 in the same file, unaffected steps by snapshot equality; and, as a
   negative control quoted in the report, strict replay of that case with its row key removed **fails**
   with every diff path inside the listed divergent steps/fields (a diff on an unaffected step fails
   this gate). A pending S7 Group D case counts for none of (a), (b) or the negative control before
   `B`. The two direct-only ids of §6 are exempt from this gate in full — no snapshot, no (a), no
   snapshot part of (b) and no negative control — because no recording exists to replay; gate 3
   below is their whole proof. The global replay over every existing lot stays at zero divergence.
3. The slice's direct tests `node --test test/l9b-s<n>*.test.mjs` cover, file by file: every exit code of
   §5 (1 and 2 where they exist), every `unverified` the slice recorded (now pinned by the snapshot,
   with only the narrow amendment of §3 when the recorded text differs), and the subjects its cases
   cannot record (`S-L9b-1` for S2, case 25, by exact direct assertions in a fresh shell — exact
   `stdout`, empty `stderr` and `exitCode` 0 at each step unless stated: `date -u` is
   `Thu Jan  1 00:00:00 UTC 1970\n`; after `sleep 3661`, `date -u '+%H:%M:%S'` and
   `printf '%(%H:%M:%S)T' -1` are both `01:01:01` (with their §5 newline behaviour) while
   `printf '%(%H:%M:%S)T' -2` stays `00:00:00` at shell start; `sleep 90; echo $SECONDS` is `90\n`,
   and this assertion requires a separate fresh shell — it must not reuse the shell already advanced
   by `sleep 3661` above, because in that shell `$SECONDS` would not be 90;
   a bad interval after a good one is status 1 with the §5.10 diagnostic and advances nothing (a
   following clock read is unchanged); for S5 — touch's actual stored ms through `Bash`'s `fs.stat`, mktemp's modes
   0600/0700, charset `A-Za-z0-9_`, draw order, collision retry and status-1 exhaustion at a small
   `maxLoopIterations` (never 126), and symlink operands made with the JS `fs.symlink` API (never S6
   `ln`): symbolic `chmod -R` asserting the target's resulting mode, `rm` removing the link itself,
   `touch` on a dangling link creating its target;
   for S6 — directory metadata through the JS `fs` API with exact mode and mtime assertions
   (`(await fs.stat(p)).mode` and `(await fs.stat(p)).mtime.getTime()`, `P-L9b-17`), in all four
   combinations: `cp` onto a missing destination and `mv` onto a missing destination each create
   fresh directories (destination root and one nested fresh subdirectory asserted at mode `0o755`
   and mtime `0`, although the source directories carry different known values); `cp` onto an
   existing destination directory and `mv` onto an existing destination directory each merge (the
   test first sets that destination directory to known distinctive mode and mtime values by the JS
   `fs` API, with source values different again, and asserts both are unchanged exactly after the
   transfer, with a destination-only file still present); for S7, case 13 (`S-L9b-2`), by exact direct
   `ls -l` line assertions (full-line `stdout`, empty `stderr`, `exitCode` 0): an untouched epoch-0
   file shows `Jan  1 00:00`; a file whose `mtime_ms` the test sets by the JS `fs.utimes` API to
   1969-12-01T00:00:00Z shows `Dec  1 00:00` (recent); the same file set to 1969-01-01T00:00:00Z
   shows `Jan  1  1969` (old) — each with the §5.31 mode, link-count, owner, group and size fields
   for that fixture).
4. Limits: each §5.32 row claimed by the slice asserts its `limitName`+126 pair directly; `seq`/`yes`
   total-stdout-empty checks hold; `base64` checks run against a fresh `Bash` (never the shared one).
   Row 12 is asserted with one limit small at a time — `chmod -R` (S5) and `cp`/`mv` (S6) depth and
   entries on fixture trees (the current operand's tree unmutated on failure), `ls` (S7) entries,
   depth and work — because entries are judged before depth (§5.32).
5. `getCommandNames()` and `coverageFeatures()` in the updated JS assertions equal the registry the
   slice builds (counts recomputed, never copied from this spec), and `bash.getCommandNames()` of
   `options.commands` including one new name returns only that name.
6. LA1 acceptance for S4 and S7: the LA1 parity cases for `cat` and `ls` demo flows still pass byte for
   byte (`ls -A /` cases included), and for S2 the `printf` L8b cases pass with `flags: &["-v"]`.
7. Determinism (S2): a fixed script over `date`/`sleep`/`printf %(…)T` gives identical output in two
   fresh shells, and `make fuzz-diff` (600 iterations) is green on the branch.
8. Size: the gzip delta of `dist/js/kernel/kernel.core.wasm` against the slice's base is at or under
   its cap of §2.3 (a core-delta stop line, `HELP` bytes included and split out in the report); SZ
   family fit is not a slice gate — the slice reports its names and their `size-budget.json` classes,
   and the conductor checks family fit when it registers the names.
9. R4: no new panic site (`unwrap`/`expect`/`panic!`/`assert!`/indexing panic path named by the SZ
   rules) outside `#[cfg(test)]` in the slice's diff; the test-code delta is reported, not hidden.
10. Scope: `git diff --stat` against the base touches only the slice's allowed paths (§3), and any
    `spec/lots/L9b.md` hunk is inside the narrow amendment of §3; any extra is removed before review,
    not justified after the fact.

## 8. Builder reports

Each slice's PR description carries, in this order (the conductor rejects a PR without them):
(1) the gzip delta against its cap, with the `HELP` literals' raw bytes split out (and the per-command
split when the rest is over half the cap);
(2) the R4 delta split production/test; (3) per `P-L9b-`/`S-L9b-` row it ships: for a snapshot
Group D row, the Group D case id,
its divergent step indices, the positive-assertion test that proves §5, the negative-control diff
paths of §7 gate 2, and the rollback switch taken from §9.1's table (what to flip if the conductor
refuses the row); for a direct-only row (`S-L9b-1`, `S-L9b-2`), in place of the case id, indices and
diff paths: the direct test file and test name, the exact literals it asserts (quoted from §7
gate 3), an explicit "no snapshot, no negative control (direct-only)" line, and the same rollback
switch; (4) every `unverified` it pinned and the narrow spec lines it amended (§3);
(5) the unverified remainder in plain words (what no case and no test exercised: for example `renamed`
into the sandbox root, a 25-digit `nl -v`, `cp` of `/`); (6) any case it had to exclude and why, with
the exclusion id it requests.

## 9. Decisions, proposed divergence rows and open points

Row ids here are this spec's (`P-L9b-<n>`, `S-L9b-<n>`); no `V` numbers exist yet — the conductor maps
each accepted row to a `V` number of `DIVERGENCES.md` at merge time, and lanes key their test-file
exclusions by the `P-`/`S-` ids (§2.4 item 5). The rule of choice is L9b-1 §9.1's: a GNU row is proposed
only where the reference silently returns other data on a valid GNU invocation (or destroys data);
everything else keeps parity (§9.2). `P-L9b-16` and `P-L9b-17` are deliberate exceptions in kind (a
closed grammar where the reference is open-ended; the L7a literal-key transfer model where a VFS
change is out of scope), proposed because reproducing a JavaScript `Date` parse is out of scope for a
leaf lot and every rejected string fails with a diagnostic, never with other data.

### 9.1 Proposed rows

| Row | Command(s) | Proposed (`GNU`/`sandbox`) behaviour; reference behaviour (rollback) |
|---|---|---|
| `P-L9b-1` | `dirname` | GNU scan with `-z`/`--zero`, `--`, unknown-option rejects, and `/` for all-slash names (§5.1). Rollback: drop-dash-words scan, `.` for `/` |
| `P-L9b-2` | `printenv` | `-0`/`--null` separators and unknown-option rejects (§5.2). Rollback: drop option words, newline always |
| `P-L9b-3` | `which` | A slashed program resolves against the cwd (§5.3). Rollback: absolute operands only |
| `P-L9b-4` | `uniq` | Second operand is OUTPUT (written after full read), third is an extra-operand error (§5.13). Rollback: every operand is an input |
| `P-L9b-5` | `tac` | Every operand reversed, errors per operand (§5.14). Rollback: first operand only |
| `P-L9b-6` | `rev`, `nl` | Unreadable operands diagnosed as typed, others still print (`nl` numbering unaffected) (§§5.15-5.16). Rollback: whole-stdout cancel with a resolved-path `ENOENT` message (also an S7 leak) |
| `P-L9b-7` | `rev` | Bytes inputs reverse byte for byte (§5.15). Rollback: lossy UTF-8 round trip |
| `P-L9b-8` | `paste` | `-d` reads `\n \t \\ \0` escapes (§5.17.1). Rollback: raw characters |
| `P-L9b-9` | `tee` | Write failures diagnosed with status 1 (no parent auto-create, no directory replacement); `-` is a second stdout (§5.19). Rollback: `auto_parents = true`, drop the directory pre-check, ignore failures, `-` is a file name (cannot reproduce the directory replacement through `VfsAccess` — that part stays different and is documented here, not emulated) |
| `P-L9b-10` | `rmdir -p` | Ancestor failures (incl. not-empty) diagnosed, status 1 (§5.21). Rollback: stop silently at the first failing ancestor |
| `P-L9b-11` | `touch` | `-d` uses §5.8.1 (so `@N` is epoch), `-t` parses stamps, `-r` reads the reference file, with their error rows (§5.23). Rollback: `-r`/`-t` consumed and ignored, `-d` keeps reference texts only where its JS-year read is also ours — there is no cheap exact rollback for the `@` forms; refusing this row keeps `touch -d` on the §5.8.1 grammar minus `@` (invalid) |
| `P-L9b-12` | `chmod` | `X` conditional (dir or already executable) (§5.24). Rollback: `X` is `x` |
| `P-L9b-13` | `cp`, `mv` | Same-file and into-itself compare literal normalized keys (never `real_path`), all two-path messages quote the constructed destination, never a resolved absolute path (§§5.26-5.27), and the into-itself diagnostics keep the §5.26-5.27 kernel wordings (`cp: cannot copy a directory, '<SOURCE>', into itself, '<destination>'`; `mv: cannot move '<SOURCE>' to a subdirectory of itself, '<destination>'`) where the reference prints `cannot copy '<SOURCE>' into itself, '<resolved destination>'` and `cannot move '<SOURCE>' into itself, '<resolved destination>'` (cases `l9b-s6/06`, `l9b-s6/10`). Rollback: resolved-path comparison and printing (mismatches literal-key `transfer` on link cases) |
| `P-L9b-14` | `ls -R` | Descends below symlinked directories (§5.31). Rollback: error on the second level below any operand reached through a symlink |
| `P-L9b-15` | `ls -l` | Prints true permission bits via the shared mode string (§5.31). Rollback: constant per-kind strings via `mode_fmt` flag |
| `P-L9b-16` | `date`, `touch -d` | The `-d` grammar is the closed table of §5.8.1 with its probed field bounds (day 1-31, no second 60, hour 24 only as `24:00`); strings the reference's JavaScript `Date` parse accepts outside it (RFC/GMT forms, loose spacing, over-long fractions) answer "invalid date" (§§5.8.1, 5.23, 6.2, 6.5). A reverse (kernel-accepts/reference-rejects) string a §6 recording finds does not join this row by itself: it stops the lane (§1, §5.8.1) and joins only with architect approval recorded in the report. Rollback: widen `parse_date_ms` row by row toward the JS grammar (no cheap exact rollback; refusing this row blocks `date -d` on those forms in a later lot instead) |
| `P-L9b-17` | `cp`, `mv` | Directory transfers merge into an existing directory/symlink node (its metadata and extra entries kept), create fresh `0o755`/epoch directories otherwise, and replace only the exact destination node — directory metadata is never preserved and no subtree is replaced wholesale (§5.26). Rollback: a VFS `transfer` change preserving directory metadata and replacing subtrees wholesale (out of scope here; refusing this row blocks the S6 directory cases until that lot) |
| `S-L9b-1` | `date`, `sleep`, `printf` | "Now" is the virtual clock unless granted (§§5.8.0, 5.10, 5.11) — EVOL D9/S11, a `sandbox` row by design, no rollback inside the sandbox |
| `S-L9b-2` | `ls -l` dates | The recent/old window is measured against the same virtual now (§5.31); a consequence of `S-L9b-1` registered separately because scripts can observe it without `date` |
| `S-L9b-3` | `mktemp` | Names are deterministic per shell (fixed seed generator, §5.25); `sandbox` (S11 entropy is virtual). Uniqueness within the volume is enforced by exclusive create, not by entropy |

### 9.2 Parity kept on purpose (no row proposed)

- Accepted-though-GNU-rejects inputs (leniency parity, L9b-1 rule): `seq` ignores operands after the
  third and parses prefixes; `whoami`/`hostname`/`clear` ignore all words; `date` ignores non-`+` words;
  `base64` concatenates any number of files into one stream; `ls ''` lists the cwd; the option words the
  reference *silently accepts* only where §5 says so command by command (never as a family rule — the
  three drop-dash-words commands that lose real operands are rows `P-L9b-1`/`P-L9b-2`, plus `mkdir`/`rm`'s
  plain unknown-option behaviour which already matches GNU's shape).
- Features rejected **with** a diagnostic in the reference (parity absence): `paste` with no FILE, the
  `ln` one-operand and directory-target forms, `uniq -D/-f/-s/-w`, `nl` sections and `-h/-f/-d/-p`;
  `stat`'s missing time directives; `cat`'s `-E/-T/-u` having no coverage ids.
- Reference renderings that differ from GNU but lose no data: `uniq -c` width 4; `chmod -v` "changed to"
  even for an unchanged mode; `stat %A` without `s`/`t` letters; `ls -l total` as an entry count; the
  `ls` dangling-entry fallback fields; `readlink -f` resolving only the final component and printing the
  loop-closing path; `which`'s existence-only test (no execute bit); `sleep`'s `Number`-plus-one-suffix interval grammar (§5.10);
  `cp` file mode/mtime preservation with or without `-p` (the file row of kernel `transfer`, §5.26;
  directories are row `P-L9b-17`, not this list).
- The `printf` format-kernel messages and statuses (L8b territory, e.g. `%n` ⇒ `[sprintf] unexpected
  placeholder`, status 1) — S2 changes nothing there.

### 9.3 Cross-lot notes and open points

1. **`printenv` and the already-registered `env` row.** The exported-set correction for `printenv` is
   the same defect as `P-L9b1-1` (`env`'s listing); whether it shares that row's `V` number or gets a
   sibling is the conductor's call. The spec keeps the two commands' listed sets identical by
   construction, so neither outcome changes code.
2. **Host-timezone portability of recordings.** The oracle host's local zone leaks into naive
   `date -d` inputs and into `ls -l` times of un-fixed fixtures. Rules 1-3 of §6.0 make every strict
   case zone-free; if a future oracle runs under another zone and a Group A case changes, that case was
   mis-designed, not the engine — raise it against §6.0.
3. **Through-link writes (`utimes`, `chmod`, `touch` on links) follow the existing L7a row V15**; this
   lot adds no row for them. Correspondingly `stat` and `ls -l` on links follow (reference agrees), and
   only `rmdir`, `rm` and the link node operations of `ln` address the link itself.
4. **Pilot replacement (`cat`, `printf`, `ls`).** S4/S7/S2 rewrite LA1 files; the LA1/L2/L8b direct
   tests that assert the pilots' plain behaviour must stay green without editing the tests — a failing
   one means the completion changed a behaviour this spec marked `ref`, and is fixed in the command,
   not in the test.
5. **Sort keys of symlinks in `ls`** (size = target-string length, time = link time, from the entry's
   *node* stat) are marked `unverified` in §5.31 because the reference could follow the link for the
   sort key instead; S7 case 07/09 records it one way or the other under the narrow amendment of §3,
   which names this item explicitly (its §5.31 sentence, its §6.7 case line and this entry).
6. **`printf -v` in a function that hides the name behind a `local`** is asserted by case 22 as a gate;
   the fallback candidate of §3 stays unbuilt unless that gate fails.
7. **`env` command form** remains L9b-1's gated S4 and is deliberately absent here; `printenv` has no
   command form in either engine.
8. **Open `unverified` points** are tagged inline where they live, and this list is exhaustive for
   §5 (values of `nl` START/INCR errors and WIDTH `2.5` (§5.16),
   `mktemp` `--suffix` separate form and `-t` directory strip (§5.25),
   `date -I` vs `-R` precedence, hour-24 with a zero fraction and `tomorrow`/`yesterday` time of day
   (§§5.8.1-5.8.2), `touch` `-r` attached bytes (§5.23), `chmod`
   options-after-MODE (§5.24),
   `ls` `-a`/`-A` order and `-S`/`-t` order (§5.31; symlink sort keys are item 5), `uniq -i`
   non-ASCII folding (§5.13), `rev`'s `-xy` quote and absent `--` (§5.15), `paste` serial
   empty-operand line (§5.17.2), `rmdir` symlink-operand row and `-p` chain stop (§5.21),
   `cp` basename empty-part rule and its `mv` counterpart (§5.26 row 1, §5.27),
   stat's Modify year outside `0..=9999` (§5.30), `dirname` inner-slash
   composition (§5.1.2), `printf -v` on a nameref (§5.11, where a chasing snapshot stops the lane
   under §1 instead of being amended)). §3 authorizes a narrow amendment for each point it names
   here and in item 5. Each owner slice pins its own by recording (§7 gate 3);
   none changes a slice boundary.

