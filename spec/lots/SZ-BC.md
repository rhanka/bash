# Lot SZ-BC — Feasibility test of the bytecode core, built on spike C0 (`sh2`)

Revision 8 proposes a shorter route to a decision on the C0 interpreter (PR #95, `sh2`).
This experiment ships no code. B1 (PR #93, Rust families) remains a separate experiment.
The authorities are `rules/MASTER.md`,
`spec/lots/SZ.md` ("SZ": budget tree of section 2, interpreter paths of section 6, gates of section 8,
spikes of 6.4 and 9.2);
`spec/SPEC_EVOL_BASH_SANDBOX.md` ("EVOL": D4, D7, D20, D21, D22, Annex H); the size map of lane
`perf/sz-map` ("SZ-MAP", measured 2026-12-10 at `b284057ffe32`); the branch files and lane reports of
`spike/sz-c0` (read at `0ffed7a6b4`) and `spike/sz-b1` (read at `91329a8b3c`). Where this document and SZ
differ, section 11.2 lists the amendment. Nothing in SZ is amended before the owner decides on the verdict.

- **Owner decision (10/12, 20:20).** The size target stays: `P_total` <= 176,000 B gzip (0.5x of just-bash
  3.6.0 at 353,000 B) and `P_cold` <= 87,500 B. A feasibility test runs before any decision to rewrite the
  core as a small Rust substrate that executes compact bytecode and tables for shell semantics and builtins.
- **What revision 2 changed.** No new prototype crate: the experiment extends `kernel/src/fiber/sh2.rs` and
  measures what PR #95 left open. The verdict is given per track (interpreter, programs).
- **What revision 3 changed.** Every size in a threshold is the gzip size of a whole module that passes its
  corpus, or a difference of two such sizes: no stubbed module and no floor enters a threshold (5.2 to 5.4).
  Program builds are compared with retained-native builds on the same interpreter (4.8). Compilation is
  resumable and every counted effect is tested before it happens (4.4, 4.5). A checkpoint gives a
  preliminary stop, not a verdict, and a `go` states component-level feasibility only (6.4).
- **What revision 4 changed.**
  - The stage D saving `SAVE_D` leaves the verdict: Z1 fails only on a projection that the hold-out
    confirms (5.4, 6.2).
  - The program chain keeps the whole shared machinery in every build and reduces its six modules with
    one map (4.8, 5.2).
  - The work bound covers command polls, and the work limit is tested before a quantum runs (4.5).
  - Heap readings come from one sampler that reads the allocator and the budget together, from one
    baseline (5.7).
  - A track stopped at a checkpoint has no verdict (7.3). The fit modules are byte-identical at the
    freeze tag, or the hold-out is void (5.4). The adversarial set sits under the judges tag (7.1).
  - The program hold-out has denominator rules and charges every primitive it adds (6.5).
- **What revision 5 changed.**
  - The work limit is tested per quantum and per command charge, never per poll. A command stops at
    its first positive yield check (4.5).
  - Byte identity of the nine fit modules has no fallback (5.4, PT19).
  - The projection has four states. Z1 fails only on a hold-out confirmed on both sides; a projection
    that reads the core too high can pass Z1 and cannot fail it (5.4, 6.2).
  - The shared probe executes the shared opcodes only. `KCOUNT` is tested in the `wc` builds (4.8).
  - The heap sampler runs after every update of the allocator counter or of the budget counter, and
    separates the bytes that the exec owns from the net growth of the heap (5.7).
  - `dF` of the program hold-out is a difference of two modules reduced with one map (6.5).
- **What revision 6 changed.**
  - The freeze tag and lot BC-10 depend on the tracks that are complete, not on a fixed list of lots. A
    track is `complete`, `stopped` or `not run`; every lot that does not run has a record (7.4).
  - A checkpoint stops the tracks of its row only. The program track can reach a verdict on the stage C
    loop with the interpreter track `stopped`, and the interpreter track can reach one with the program
    track `stopped` or `not run` (6.1, 6.4, 7.3).
- **What revision 7 changed.** An owner stop decision can give an unmerged lot the `abandoned`
  disposition. The freeze can proceed when no complete track depends on that lot, and the record
  preserves the failed exit gate and its evidence (7.4).
- **What revision 8 changes.** Check the cost of retention and calibrate the current VM before
  extending the machine. Measure a working replacement at A before paying for B. Defer timing and
  heap work, and move the pack and B1 probes off the verdict path (7.2). Section 6 keeps its verdict
  thresholds. The new spending limits and stops require owner ratification and an append-only update
  to the BC-0 plan before use (7.1, 11.1). Local pilots confer no gate or merge status.
- **Outcome.** One verdict table (section 6), backed by CI measurements. No byte of the shipped package
  changes.
- **Branch.** Integration branch `spike/sz-bc`, started from `spike/sz-c0`; one branch per builder lot
  (section 7). Spikes are not merged into `main` (SZ 9.1); measurements are archived in the PR and in Track.
- **Builder / review.** Assigned by the conductor per lot. Review: full PR review of each lot.

Tags as in SZ: **(M)** measured in CI, or read from the source at the stated commit; **(L)** measured on
a lane machine, not in CI: an input to the design, never gate evidence (SZ 8.1); **(E)** estimated from
measured numbers, derivation given; **(U)** unverified assumption, with the lot that verifies it. No
threshold of section 6 passes on an (L), an (E) or a (U) alone.

## 1. Lane rules

1. Clean room. No reference source is read; `tmp/refs/` and `tmp/bench-engines/` are never opened by a lane.
   The reference runs only as a black box through its public API, in CI (SZ 8.1, EVOL D20).
2. Zero third-party dependency. Tools use Node built-ins only. No Python, no Docker. Temporary files go under
   the git-ignored `tmp/`, never `/tmp`.
3. Isolation (section 8). `sh2` is compiled only under a cargo feature that is off by default. The default
   build of every lot is byte-identical to the build of its base commit.
4. Commits through `make commit`, in English, at most 150 changed lines each, without attribution trailers.
   A lot stays under its cap of 7.2 (counting rule in 7.1).
5. Sizes are gzip level 9 from Node `zlib`, the measure of `tools/size-gate.mjs` (`measureFile`), taken on
   whole optimized files. Raw bytes and function-body bytes are diagnostics only.
6. Evidence is a GitHub-hosted CI run on the spike branch. Lane-machine numbers are development feedback.

## 2. Position

### 2.1 Numbers that motivate the test

The table is the historical SZ-MAP baseline. Refresh the package ledger on one pinned base (5.5).

| Quantity | Value | Tag and source |
|---|---:|---|
| Shipped core wasm, gzip-9 | 399,392 B | M, SZ-MAP headline |
| JS browser graph (eager 22,334 + lazy 9,510) | 31,844 B | M, SZ-MAP |
| Family allocations / reserve | 74,500 B / 5,000 B | `size-budget.json` |
| Projected gate total at SZ-MAP | 510,736 B | M plus the caps above, SZ-MAP |
| Growth of the approved parity work (about 25 commands) | about +65,000 B | E, conductor |
| Projected gate total at parity, current architecture | 575,736 B | E, sum of the rows above |
| Target `P_total` / `P_cold` | 176,000 B / 87,500 B | owner |
| `fiber/**` plus `fiber.rs`, named code bodies | 525,692 B raw, 49.4 % of code | M, SZ-MAP |
| Same, gzip-equivalent at the shipped ratio 0.4045 | about 212,600 B | E |
| Budget of the new interpreter (SZ 2.2, SZ P2) | 101,000 B raw = 41,410 B gzip at 0.41 | allocation |
| Budget of the rest of the core (SZ 2.2) | 59,000 B raw = 24,190 B gzip at 0.41 | allocation |

At the BC-0 base (`d3935fab0a`, PR #158), the optimized default measured 535,459 B and the loader
532,446 B with Node gzip-9 (L). The BC-2b pilot (`926e263f3b`) reports 389,032 B after reducing only
`A_old` on 56 hand cases. Its 806,765 B comparator is the named input `Kn`, before stripping and
optimization. Neither the ratio 48.2 % nor the difference measures an interpreter saving. The pilot
includes 16 `unsupported` cases and varies the work limit. Replace it at KA. No `N[A]` exists yet.

An offline check on `926e263f3b` (L) gave 532,411 B without retention and 538,345 B with it
on the same stripped, optimized named build. The 5,934 B delta exceeds 1 % of either local
release reading (535,459 or 535,495 B). Test this first in CI. The optimized `A_old` stub with
retention was 316,531 B. This motivates a separate inventory of the remaining bytes at KA.
The stub gives no bound on a working implementation.

### 2.2 What exists: spike C0, the `sh2` interpreter (PR #95, not merged)

| Fact | Value | Tag |
|---|---|---|
| Source | `kernel/src/fiber/sh2.rs`, 894 lines, 773 outside its test module | M (read) |
| Front end | own lexer (18 token kinds, stored in the existing `lexer::Token`); recursive-descent emitter; depth cap 64 | M (read) |
| Bytecode | 15 opcodes; one opcode byte and 32-bit little-endian operands; absolute jump targets; one string pool | M (read) |
| Loop | `Vm::run`: one work charge and one yield test per instruction, dispatch by `match` | M (read) |
| Stage B file delta, `sh2` linked next to the current interpreter | +21,015 B raw, +8,931 B gzip-9 | L, base `34531ea91d`, before five rework commits |
| Projection inputs | `W_full` 514,400, `W_A` 283,000, `W_B` 360,100, `F` 11,560 B raw | E: function lists, no named build |
| Projection of a full interpreter (SZ 6.4 formula) | 25,100 B raw against the 101,000 B raw budget | E |
| Backtest, stage A formula applied to stage B | -9.8 % | E |
| Tests | 4 unit tests, 12 scripts | L |
| Named-build rules after the rework | r1 36/49, r3 41/61, r5 0/6, r6 21/21, r4 3,596/3,599, r10 266/266 | L |

Two corrections to the figures quoted from PR #95:

- **Units.** The PR body gives "25,100 B gzip against about 101,000 B for the current one". The lane report
  gives both numbers in raw code-plus-data bytes, and 101,000 B is the SZ 2.2 budget of the *new*
  interpreter. The current interpreter is `W_full` (514,400 B raw, E). At the ratio 0.41 the projection is
  about 10,300 B gzip against a budget of 41,410 B. This spec uses the lane report's units.
- **Basis.** `W_A` and `W_B` are whole-function lists: stage B is credited with 70 % of the current
  interpreter because it touches those functions, while it implements one arm of several of them
  (`eval_arith_core` is counted in full for `+` and `-` on two operands). The scale factor
  `W_full / W_B` = 1.43 therefore says that the whole language costs 43 % more than stage B. The 25,100 B
  figure is a low reading, and section 5 replaces its denominator by a measured one.

### 2.3 What exists: spike B1, Rust families on the core's memory (PR #93, not merged)

| Fact | Value | Tag |
|---|---|---|
| Per-module overhead (file minus code minus data) | `dev` 160, `re` 511, `fs` 271, `tp` 256 B raw; SZ P3 allows 1,500 | L |
| Core delta for the `k.*` exports | +177 B raw, +133 B gzip | L |
| Core delta for the table dispatch of `grep` | +4,680 B raw, +1,993 B gzip | L |
| `kapi_proj` | 354 B | L; computed while 11 of the 13 `k.*` services are stubs: SZ P8 stays (U) |
| B1 pilot Wasm sum (reported as `P_total` in PR #93) | 446,839 B = core 419,705 + pilots 27,134 | L, gzip-9; includes test-only `tp` |
| Call cost, M4 `grep -c`, split against monolith | one sample: 0.221 ms against 0.209 ms | L, info only |
| M2 with families, M1c, RSS, browser | not measured | — |
| Second Rust target `wasm32-unknown-unknown` | required by the link | L (OD2) |

B1 shows that the link works and that a module costs a few hundred bytes. The pilot sum includes the full
regex engine in `re` and a second copy in the core. The measurement script sums the core and the four Wasm
pilots. The SZ package budget also counts JS and covers the full parity command set (5.5).

### 2.4 What PR #95 leaves unmeasured, and the cause found in the spike

| Not measured | Cause (M, read at `0ffed7a6b4`) | Supplied by |
|---|---|---|
| Speed M1, M2, M3a, M3b, M5 | No script reaches `sh2`: `Fiber::spawn` calls `sh2_keep()` behind a flag that is always false. The bench rows of the PR comment time the current VM | 4.2, 5.6 |
| Replay of 120 parity cases | `CmdSvc` has two implementations, a test mock and an empty one; the 120 ids sit in a git-ignored file | 3.7, 4.6 |
| Live heap | No entry point; `OP_STR` and `OP_VAR` copy each string twice and the pool only grows during a run | 4.3, 5.7 |
| Named-build rules on a wired interpreter | The counts of 2.2 are lane-machine counts on the retained build | 5.8 |
| Size at the branch tip | Measured before five rework commits; an `#[inline(never)]` now keeps `exec_step` under the R6 size | lot BC-0 |
| Resumable dispatch | The loop returns at an instruction boundary, but `exec_inner` owns and drops the `Vm`, `$(...)` runs a nested `Vm` by native recursion, and `CmdSvc::exec` is synchronous | 4.3 to 4.5 |
| Behaviour of stages A and B | Thirteen gaps against the frozen stage definition (N1 to N13 in 4.7) | 4.7 |

The last row matters for the size reading too: `S_B` was measured on an interpreter that does less than the
stage it is credited with.

### 2.5 Hypotheses under test

- **H1, interpreter density (SZ P2).** The whole shell language on the `sh2` design fits the interpreter
  budget of 41,410 B gzip. It is tested as a saving on the whole core file (5.4, row Z1).
- **H2, bounded fixed part.** Lexer, emitter, loop, frames and arena stay small when stages are added.
- **H3, speed (SZ P14).** `sh2` is not slower than the current VM, and the Annex H positions hold.
- **H4, builtins as programs.** A command written as a program for the same loop, with per-byte work in
  generic Rust primitives, takes at most 0.35 of today's compressed bytes for the same behaviour and stays
  inside the speed bands. This is the alternative that SZ 4.6 rejects on an estimated speed risk and that the
  owner decision puts under measurement.

H1 to H3 are the open exit criteria of gate G-C0 (SZ 6.4), re-specified with a measured basis. H4 is new.
Gate G-B1 keeps its own criteria in PR #93; section 5.5 states how the two spikes add up. The verdict has
two tracks: the interpreter track (H1 to H3) and the program track (H4).

### 2.6 Facts of the current core that bind the design (M, read from `kernel/src` at `9a3a1fab6`)

- **Execution model (EVOL D4).** One `Fiber` per exec; `run(fuel)` returns `done`, `out-of-fuel` or
  `host-call`; the host answers with `resume(epoch, outcome)`; a stale epoch is rejected. The kernel has no
  import and never calls out.
- **Interpreter.** The parser builds an arena AST in one pass (`Ast::parse`, 23 parse-frame kinds); the VM
  interprets that AST through an explicit stack of 31 `Frame` variants.
- **Pipelines.** Stages run one after another in one fiber. The output of a stage is fully buffered in the
  kernel before the next stage starts, and each stage runs on a saved copy of the shell state.
- **Builtins.** A kernel command is a `CommandSpec` with a `start` function and a `CmdFrame::resume` state
  machine. It reads buffered standard input, writes to buffered output, and waits on the host only for paths
  under a host mount or lazy files. Fourteen command names exist: `basename`, `cat`, `cut`, `echo`, `egrep`,
  `env`, `fgrep`, `grep`, `head`, `ls`, `printf`, `pwd`, `tail`, `wc`.
- **Budgets.** Fuel bounds one `run` slice and is not an error. `maxWorkUnits`, `maxCommandCount`,
  `maxLoopIterations`, `maxStringLength`, `maxOutputSize` and `maxLiveBytes` are hard limits: the exec ends
  with exit status 126, status `LimitExceeded` and the limit name.
- **Measurement tooling.** `bench/` runs in CI only and has M1, M2, M3a and M1c. It has no M3b, M4 or M5
  workload. `tools/wasm-sections.mjs` lists the function bodies of a named build. The pinned optimizer is
  binaryen 132 with the flags of `tools/components.json`.

### 2.7 What is decided afterwards

The owner decides at decision point DP-BC, on the verdict table only (options in section 11). A `go` does
not start a rewrite by itself: it opens a design lot for the rewrite plan and the SZ amendments.

## 3. Stages and corpus

### 3.1 Stages

| Stage | Status | Content | Role |
|---|---|---|---|
| A | exists, with gaps (4.7) | as frozen in the branch file of `spike/sz-c0`: simple commands, pipelines, lists with `!`, `if`, `while`, `for`, scalar assignment, `$NAME`, `${NAME}`, `$?`, `$#`, `$0` to `$9`, quoting | fit point |
| B | exists, with gaps (4.7) | A plus `$(...)` one level, `>`, `>>`, `<`, `${NAME:-WORD}`, `$((A+B))` and `$((A-B))`, `[[ A == B ]]`, `echo -n -e -E` | fit point |
| C-exec | new, no new syntax | execution: wiring, suspension, accounting, real commands, the corrections of 4.7 | makes A and B measurable |
| C-lang | new | redirections on every command, here-documents, nested evaluation, functions, `case`, groups, subshells, `until`, `break`, `continue` (3.2) | fit point |
| D | new, hold-out | arithmetic, `[[ ]]` operators, parameter operators (3.3) | validates the extrapolation; never used to fit |
| P | new | `wc` and `cut` as programs on the `sh2` loop (3.4) | H4 |

Stage builds are cumulative: A inside B inside C inside D. Stage C is C-exec plus C-lang; A and B are
measured after C-exec. P is built on C.

### 3.2 Stage C-lang (additions to the frozen grammar of A and B)

```
command      = simple | compound { redirect } | function_def
compound     = if_clause | while_clause | until_clause | for_clause | case_clause
             | "{" list "}" | "(" list ")"
function_def = NAME "(" ")" { NEWLINE } compound
case_clause  = "case" word "in" { [ "(" ] pattern { "|" pattern } ")" list ";;" } "esac"
simple       = { assignment | redirect } [ word { word | redirect } ]
redirect     = [ NUMBER ] ( ">" | ">>" | "<" ) word  |  [ NUMBER ] ">&" NUMBER
             | "<<" [ "-" ] DELIM NEWLINE body DELIM
```

- **Nested evaluation.** `$(...)` at any depth up to the depth limit: inside double quotes, in a `for` word
  list, in an assignment, in a here-document body. It runs on a copy of the shell state; nothing leaks back
  except the exit status; trailing newlines are removed.
- **Functions.** Definition, call with positional parameters, `"$@"`, `$*`, `return [N]`, `local NAME[=WORD]`.
  Recursion ends at the configured depth with a limit result.
- **`case`.** The word is matched against each pattern with today's glob matcher, called as an engine; the
  first match runs; `;;` only.
- **Groups and subshells.** `{ }` shares the shell state; `( )` runs on a copy.
- **Redirections.** On simple and compound commands, applied left to right and undone after the command;
  descriptors 0, 1 and 2; files on the VFS or under a host mount, so a redirection can wait on the host.
- **Here-documents.** Expanded body, literal body (`<<'DELIM'`), and `<<-`.
- **Loops.** `until`, `break [N]`, `continue [N]`.

### 3.3 Stage D, the hold-out

Stage D is fixed here and is implemented only after the fit parameters of 5.4 are frozen. It is chosen in the
files where today's code sits in large functions (M, SZ-MAP: `fiber/arith.rs` 34,003 B, `fiber/param.rs`
35,827 B, `fiber/cond.rs` 11,969 B), the least favourable region for a small interpreter.

- **Arithmetic.** `$(( ))` and `(( ))`: 64-bit integers; decimal, octal and hexadecimal literals; variables;
  `+ - * / %`, comparisons, `&& || !`, `& | ^ ~ << >>`, the conditional operator, `=` and the compound
  assignments, `++` and `--`, parentheses; division by zero as today.
- **`[[ ]]`.** `==` and `!=` with patterns, `<`, `>`, `-z`, `-n`, the six integer comparisons, `-e`, `-f`,
  `-d`, `!`, `&&`, `||`, parentheses. `=~` stays out: it belongs to the regex engine.
- **Parameter operators.** `${v:=w}`, `${v:+w}`, `${v:?w}`, `${#v}`, `${v#p}`, `${v##p}`, `${v%p}`,
  `${v%%p}`, `${v:o:l}`.

### 3.4 Stage P: two builtins as programs

| Builtin | Surface (today's core, complete) | Why |
|---|---|---|
| `wc` | `-l -w -c -m` and their long forms, alone or combined; standard input; file operands; the `total` line; today's column width; a missing file prints an error and the status is 1 | counting sits in one dedicated primitive: prices a kernel-backed command |
| `cut` | `-d`, `-f`, `-c`, `-s` and `--only-delimited`, attached and separate option arguments, `--help`, file operands and `-`; today's messages for a missing list, an invalid list and an unknown option | work per record and per field with no dedicated kernel: the least favourable case, and the binding one |

Stage P has retained-native builds and program builds on the same interpreter (4.8). Outside stage P, `wc`
and `cut` are today's commands, called through the interface of 4.6.

### 3.5 Limits

`sh2` enforces `maxLoopIterations`, `maxCommandCount`, `maxOutputSize`, `maxStringLength` and
`maxLiveBytes` with the observable result of today's core: exit status 126, a limit status and the limit
name. No counted effect happens beyond its limit: the test precedes the effect (4.5). `sh2` bounds one `run`
slice by fuel and the whole exec by `maxWorkUnits`, which its count never exceeds (4.5). The exact point at
which the work cap fires is not compared with today's core: the unit differs by design (risk K9).

### 3.6 Rejection contract

Input outside the stage that a build implements ends the exec with status 2 and the single line
`sh2: unsupported` on standard error, before any command of that statement runs. There is no fallback to
the current VM: a measured run never mixes the two interpreters.

### 3.7 Corpus

A case is a script, optional standard input, an optional filesystem fixture and optional limit overrides.
Its result has two parts, and both are compared:

- **Streams.** Standard output, standard error, exit status and limit name.
- **Side effects.** The final tree of the host-mount fixture (path, kind, bytes); the ordered list of the
  mutating host requests (kind, path, payload); the set of paths read through the host; and the final tree
  of the in-kernel VFS, read after the exec through the existing `vfs.op` calls `all-paths` and
  `read-file` (point PT14). No export is added.

Each case belongs to one class:

| Class | Content | Requirement on `sh2` | Used for |
|---|---|---|---|
| `ok` | input inside the stage, status 0 or a plain non-zero status | equals the expected result | baselines, timing, verdict |
| `err` | input inside the stage that is erroneous: syntax error, unknown command, missing file, invalid option of a command, each limit | equals the expected result | baselines, verdict |
| `unsupported` | input outside the stage | rejection contract of 3.6 | verdict only; never in a baseline, never timed |

An invalid option is always class `err`: every command of the corpus is either today's command behind the
interface or a program that implements the complete surface of 3.4.

- **Replay set.** The 120 case ids frozen by spike C0, committed by lot BC-0, with their committed
  expectations. The report also classifies every committed case of `test/cases/l2` to `l5` as pass, fail or
  `unsupported`, per stage build.
- **Hand-written set.** For each of A, B, C, D and P: at least 40 cases, of which at least 20 % are
  class `err`. A further 40 cases are class `unsupported`.
- **Generated set G.** 2,000 scripts per stage from a seeded generator over the stage grammar. The generator
  and its seed are committed; the scripts are not.
- **Fresh-seed set G'.** 2,000 scripts over the stage D grammar and the stage P surface, from a seed that no
  builder lane selects or can know: the numeric id of the CI run that executes the set, started by the
  conductor after the tag `sz-bc-freeze` (7.1). The rule of 6.1 (EV5) applies to its result (risk K15).
  The set covers the complete tracks only (7.4): 2,000 scripts over the stage D grammar alone, or 2,000
  over the stage P surface in the stage C grammar alone, when one track is complete.
- **Expected results.** The committed expectation where one exists; otherwise today's core at the base
  commit, through the public facade, for streams and side effects alike. just-bash stays the parity
  authority for the product.
- **Filesystem.** File cases run with the working directory on a host mount backed by one first-party
  in-memory JS object, so file operations reach the host as requests with either interpreter (point PT3).
- **Stage corpora** are cumulative, like the stage builds.

## 4. What stage C adds to `sh2`

### 4.1 Principles

1. **One loop.** A single dispatch loop executes compiled scripts and, in stage P, shipped routines. It is
   the only resumable code (SZ R6).
2. **No continuation in Rust.** Between two quanta (4.5) the native stack is empty and all state is in the
   machine. Nothing recurses natively: neither execution nor the front end, which keeps its nesting in an
   explicit stack (4.4). This is stricter than SZ 6.3, and its bytes are part of what is measured.
3. **Accounting in the loop.** Fuel, work, loop, command, output and memory charges follow the rules of 4.5.
4. **No per-byte interpretation.** Bytecode iterates over tokens, words, records and chunks. Loops over
   bytes are Rust.
5. **Commands are not ported.** Today's commands run unmodified behind one interface (4.6).
6. **Fail closed.** Every operand is checked when used; a malformed instruction is a kernel error.

### 4.2 Build and selection

- **Feature.** A cargo feature `sh2` of the kernel crate compiles the interpreter. It replaces the retention
  flag of the spike (`ENABLED`, `sh2_keep`, `Noop`), which is removed. Without the feature the core is
  byte-identical to the base build (sha256 printed by `tools/build.mjs`).
- **Stage features.** `sh2` alone is stage A; `sh2-b`, `sh2-c`, `sh2-d` add the stages, each implying the
  previous one; `sh2-p` implies `sh2-c`, and `sh2-p-wc` and `sh2-p-cut` imply `sh2-p` (4.8). All stage
  builds come from one commit. `sh2-mem` adds the paired sampler of 5.7 and serves the heap rows only.
- **Selector.** In a feature build both interpreters are linked. A reserved environment entry of the exec,
  `SENTROPIC_INTERP=sh2`, selects `sh2`; the fiber reads it at spawn and removes it from the variable store.
  No ABI, WIT or host file changes (point PT11). The default is the current VM.
- **Loading.** Feature builds and reduced modules load through the facade's internal kernel option, the
  mechanism of `test/kt.mjs`.

### 4.3 Machine state

| Part | Stage C requirement | In the spike today |
|---|---|---|
| Ownership | the `Vm` lives in the fiber for the whole exec | created and dropped inside `exec_inner` |
| Frames | one frame stack: code chunk, program counter, value-stack base, output and state scope; used by functions, `$(...)`, subshells and routines | none; `$(...)` creates a nested `Vm` |
| Values | an executed constant is a reference into the pool | copied into a fresh buffer and into the pool at each execution |
| Arena | strings made during execution are released at a mark taken per simple command and per loop iteration | the pool and the value vector only grow |
| Variables | the shell's variable store, so that commands and `env` see them | a private pair of vectors, scanned linearly |
| Streams | per-stage input and output buffers, the sequential model of 2.6; a descriptor table for redirections | one output; `OP_PIPE0` does nothing |
| Meters | the fiber's fuel and the configured limits | fixed caps `MAX_WORK`, `MAX_DEPTH`, `MAX_SRC` |

The encoding stays the builder's choice (32-bit operands or LEB128). The opcode count per stage is reported:
its growth from A to D is the first reading of H2. No handler exceeds 6,000 B of body in the named build,
and none relies on `#[inline(never)]` to stay under that size.

### 4.4 Compilation runs inside `run` and is resumable

`exec` stores the source and returns. Compilation happens in `run(fuel)`, one top-level statement at a time:
compile the statement, execute it, release its chunk unless a function or a loop still refers to it.

- **Explicit state.** The spike's recursive-descent emitter becomes a state machine. It keeps one compile
  frame per open construct (kind, state, patch list) on a stack in the machine, bounded by the configured
  depth limit. The lexer keeps its cursor and its quoting state in the machine.
- **Compile quantum.** One compile step consumes at most 8 tokens and scans at most 2 KiB of source. A token
  longer than 2 KiB is scanned in several steps. A step charges one tick per token and one per 256 source
  bytes scanned, so at most 16 ticks (4.5).
- **No per-statement cap.** A statement of any length is compiled over as many steps, and as many `run`
  calls, as its size needs. `maxWorkUnits`, `maxStringLength`, `maxLiveBytes` and the depth limit bound it
  like any other work.
- **Storage.** The chunk, the pool and the compile stack are charged to `maxLiveBytes` before each growth.
- A syntax error prints today's message for the corpus cases of class `err` and ends with today's status.

### 4.5 Quanta, command steps, suspension and accounting

- **Quantum.** The loop runs quanta. A quantum is one execution of an instruction handler or one compile
  step. Its native work is bounded: it charges at most `T_q` = 16 ticks, where a tick stands for one
  dispatch, one token, or at most 256 bytes read, written, compared or copied. A handler over bulk data
  processes at most 3,840 bytes per quantum, keeps its cursor in the machine and returns `more`.
- **Outcome of a quantum.** `next` (advance), `more` (progress made, run the same instruction again),
  `host` (a request is pending) or `fail(code)`.
- **Tick meter.** One 64-bit counter for the exec, never reset. Every addition to it, and to every other
  meter, is a checked addition: an overflow is the limit result of that meter (`maxWorkUnits` for ticks).
  The end of a slice is the count at the entry of `run` plus 16 ticks per fuel unit, saturating.
- **Loop order: reserve, then run.** Before every quantum the loop reserves `T_q` ticks. (1) If the count
  plus 16 exceeds `maxWorkUnits`, the exec ends with that limit result. (2) If the count plus 16 exceeds
  the slice end, `run` returns `out-of-fuel`. (3) Otherwise the quantum runs and charges what it used.
  Both tests precede the work, whatever the previous outcome: after `next`, after `more` and after a
  compile step. A `run` with at least one fuel unit executes at least one quantum or enters one poll.
- **Command step.** A command does not run in quanta: today's commands are not modified (4.6). A step is
  the work of a command between two consecutive calls of `should_yield`, or between such a call and the
  start or the end of the command. The command's code and its input define the steps. A `poll` boundary
  is not a step boundary. The charge of a step has no constant bound: `cut` charges its whole output
  buffer in one call, before it flushes that buffer in chunks (M, read: `cmd/cut.rs`), a size that
  `maxOutputSize` bounds. The step is the same code with either interpreter.
- **Admission of command work.** No reservation precedes a poll, and a poll charges nothing by itself.
  Three tests apply, and none reads a poll boundary.
  - *Entry.* The loop starts or continues a poll only if the count is below the slice end. Otherwise
    `run` returns `out-of-fuel`. This test does not read `maxWorkUnits`.
  - *Charge.* `charge_work(n)` tests `count + n <= maxWorkUnits` before it adds, as today's
    `Fiber::charge_work` does (M, read). A refused charge adds nothing and ends the exec with the limit
    result. This test does not read the slice end.
  - *Yield check.* With `sh2` selected, `should_yield` is true exactly when the count has reached the
    slice end, or when an observability buffer is full, as today. It charges nothing and changes no
    state. Today it consumes one fuel credit per call (M, read: `CmdCtx::should_yield`, `Fiber::tick`);
    the driver hook of `fiber.rs` replaces that (point PT20).
- **Yield discipline.** At the first `should_yield` that returns true, the command stores its state and
  its poll returns `yield`. Between that call and the return it makes no charge, no counted effect and no
  host request. A poll returns `yield` in no other case. The next poll continues at the same point. A
  positive check therefore only cuts the sequence of charges and effects of a command between two polls:
  the sequence itself is the same under every slicing. Every `should_yield` site of `cmd/cut.rs` has this
  form (M, read). For every entry in the pinned command registry the feature driver records a charge, a
  counted effect or a host request that follows a positive check inside the same poll, and a `yield`
  without a positive check. A command that breaks the discipline is listed like a command-step miss
  (question Q12).
- **Work bound, composite.** For every `run(fuel)`, command polls included: ticks added
  `<= 16 x fuel + s_last`. `s_last` is the charge of the command step in progress when the count reaches
  the slice end, and 0 when there is none. At most one step per `run` crosses the slice end: the entry
  test refuses a poll at or beyond it, and the command stops at the first positive check. A `run` that
  polls no Rust command adds at most `16 x fuel` ticks. This includes the compiler, preflight and
  every primitive of stage P. None may set `s_last`. Resume long scans inside the same construct.
- **Hard limit.** The count never exceeds `maxWorkUnits`: a quantum is reserved before it runs, and a
  command charge is tested before it is added. The reservation reads the count before the quantum; the
  charge test reads the count and the amount. Neither reads the slice end or a poll boundary, and the
  sequence of quanta and charges is the same under every slicing. The limit therefore fires at the same
  point of that sequence and at the same count. A quantum fires it when fewer than 16 ticks remain; a
  command charge fires it when the charge does not fit, so a command can use the last 15 ticks. One
  overshoot remains, in native work and not in the count: a command may work before it charges, by at
  most one step. It is today's behaviour with either interpreter, and the experiment keeps it only with
  the owner's approval (question Q12).
- **Test before effect.** A counted effect is an output append, a command start, a loop iteration, a live
  allocation or a string growth. Its amount is known before it happens. The quantum tests
  `meter + amount <= limit` and only then applies the effect and adds the amount. If the test fails, no
  part of the effect is applied and the exec ends with that limit result. Today's `write_out` already
  behaves this way for output (M, read). No effect is deferred to a later quantum.
- **Exactly once.** Fuel is tested only between two quanta, at the entry of a poll and between two command
  steps, so slicing never changes the sequence of quanta and steps. Each one charges its ticks and its
  effects once, when it runs. A bulk cursor only moves forward.
- **Restart rule.** A quantum that needs the host stores the request, applies no counted effect, charges one
  tick and returns `host`; the program counter does not move. After `resume` the same instruction runs as a
  new quantum and consumes the reply once. A second `run` before the reply runs no quantum and returns the
  same request. A stale epoch is rejected. A `resume` with no pending request is a kernel error.
- **Command output.** The output of a command goes through the writers of the interface, which apply the
  test-before-effect rule. No command poll is exempt from a bound or from a test below.
- **Readings.** In a feature build with `sh2` selected, the result environment carries one reserved entry,
  `SENTROPIC_TICKS` (point PT15): the final count; the largest value, over the `run` calls, of "ticks added
  minus 16 x fuel minus `s_last`"; the largest step charge of each command; and the breaches of the
  yield discipline recorded for each command. The independent reading
  does not come from `sh2`: the instrumenter of 5.2, in counting mode, gives the native work `W` of each
  `run` call.
- **Tests required** on unit scripts through BC-4b and on every applicable corpus case from BC-5a on.
  - *Slicing invariance.* For every case of class `ok` or `err`, the result (streams and side effects)
    and the final tick count are equal with fuel 1, 7, 4,096 and unbounded.
  - *Limit invariance.* Each limit fires at the same tick count and with the same partial output under those
    four slicings.
  - *Poll-boundary invariance.* A test command behind the interface of 4.6, in the test module of `sh2`,
    runs three steps of 10 ticks each; `c` is the count when it starts. With `maxWorkUnits` = `c + 30`
    the three charges are accepted and the command returns `done` at the count `c + 30`. With
    `maxWorkUnits` = `c + 29` the third charge is refused at the count `c + 20`, with the limit result.
    Both hold under the four slicings, whatever the poll in which each step falls: under fuel 1 the
    command yields between two steps, and the charge that follows is tested like the others.
  - *Yield discipline.* On every corpus case under fuel 1 and 7, the driver hook records no violation
    for any command.
  - *Effect bound, seen from the host.* For every limit case, the harness counts output bytes, commands
    started and host requests on its own side: none exceeds its limit.
  - *Tick bound.* For every case and each fuel of 1, 7 and 4,096, on every `run`, command polls
    included: ticks added `<= 16 x fuel + s_last`. In every limit case the final count is at most
    `maxWorkUnits`.
  - *Work bound, independent reading.* The generated registry of BC-2b has 52 entries (L), compared
    with the historical 14 of 2.6. Record the pinned list and exercise actual work, including command
    arguments such as `cut -d, -f2`. An option error alone cannot cover a bulk operation.
    `t` is the number of ticks that one `run` adds and `W` its native
    work. `lambda` is the largest `W / max(t, 1)` over the calibration cases: each bulk handler on a
    64 KiB operand, and each command of the corpus on 64 KiB of standard input, as one line and as
    one-byte lines. On the same shapes at 16 MiB, on the 1 MiB word and on the statement of 100,000
    tokens, every `run` has `W <= 1.05 x lambda x max(t, 1)`, under fuel 1, 7 and 4,096, command polls
    included. With the tick bound: `W <= 1.05 x lambda x (16 x fuel + s_last)`. `lambda` and the largest
    `s_last` of each command are reported.
  - *Command steps.* A Rust command that misses the work bound does native work that it does not charge.
    It misses it with the current VM too: the step is its own code. A command that breaks the yield
    discipline is in the same position. Each one is listed with the measurement and goes to the owner
    (question Q12); it is not repaired inside the experiment, where `kernel/src/cmd/` is read-only.
  - *Resumable compile.* The statement of 100,000 tokens and the 1 MiB word compile under fuel 1 with the
    two bounds above, and give the same result as with unbounded fuel.
  - *Overflow.* With the tick counter preset within 8 of its maximum and unbounded fuel, the exec ends with
    the limit result `maxWorkUnits`; the same test presets the output meter.
  - *Suspension matrix.* Every instruction that can return `host`, with a successful reply, a failed
    reply, a stale epoch and a `resume` without request.

### 4.6 Command-call interface

The interface is the list frozen in the branch file of `spike/sz-c0`, completed with suspension: arguments,
descriptors, environment, working directory, budget, input chunks, output writers, `charge_work`,
`should_yield`, and a poll result `done(status)`, `pending(request)` or `yield`. It names no interpreter
type and is a subset of the `k.*` services of SZ 4.2. The spike's current trait (`exec`, `write_out`,
`file_write`, `file_read`, `yield_now`) is replaced by it.

- An adapter calls today's `CommandSpec::start` and `CmdFrame::resume` behind the interface. No file under
  `kernel/src/cmd/` changes.
- `echo`, `true`, `false` and `pwd`, today matched by string comparison inside `sh2`, are called like every
  other command. Lookup is one sorted table (SZ R9).
- **Link with B1.** A family is reached from the same command entry: in spike B1 `cmd/grep.rs` hands the
  call to `kdispatch`. The optional BC-9 study can test this link on a merge of the two spikes.

### 4.7 Corrections to stages A and B (stage C-exec)

Each gap below is a difference between the spike and the frozen stage definition (M, read). The required
behaviour is today's core on the corpus.

| Id | Gap in the spike |
|---|---|
| N1 | A pipeline runs its stages in sequence on one output; no stage reads the previous one |
| N2 | `<` is accepted and ignored |
| N3 | A word made of several parts pushes several values and counts as one argument |
| N4 | An unquoted expansion is not split into fields |
| N5 | A `for` body is emitted once per word at compile time; the list is not expanded at run time |
| N6 | The exit jump of an `elif` branch is never patched and targets offset 0 |
| N7 | `$#` is the constant `0`; positional parameters are plain variable lookups |
| N8 | Four commands are hard-coded; `pwd` prints `/` |
| N9 | `>` and `>>` capture the output of the hard-coded commands only, and write the file after the command |
| N10 | Variables live outside the shell's store |
| N11 | A syntax error or an unsupported input returns a code with no message |
| N12 | Work, depth and source size use fixed caps instead of fuel and the configured limits |
| N13 | `$(( ))` accepts one `+` or `-` between two operands; the `(( ))` statement is absent |

### 4.8 Stage P: routines, image and primitives

- **Image.** Routines, a constant pool, option tables and a sorted name table, assembled into one read-only
  byte block. The block is generated by a first-party Node assembler from `*.bcs` sources, committed, and
  checked by a test that regenerates it. No build script and no file under `tools/` changes.
- **Routine.** A chunk of the same instruction set, run by the same loop on a frame of 4.3. Stage P adds at
  most 24 opcodes: call and return, integers, lists, and the primitives below.
- **Generic primitives.** `OPTS` (one `getopt` interpreter over a byte table, SZ R7), input acquisition
  (next operand or standard input; may return `host`), `RDREC` (next record), `SPLIT` (fields of a record by
  a one-byte delimiter), `RANGES` (a list such as `1,3-5,7-`), `SEL` (selected spans joined by a
  delimiter), character boundaries, `ITOA` with padding, `WR`, `ERRSTR`.
- **Dedicated primitive.** `KCOUNT`, for `wc` only: lines, words, bytes and characters over one chunk.
- **Two classes of opcodes.** A *shared* opcode is compiled by `sh2-p`: the routine machinery and the
  generic primitives. A *dedicated* opcode is compiled by one command feature: its handler and its
  dispatch arm exist only in the builds that hold that command's routine. Stage P has one dedicated
  opcode, `KCOUNT`, compiled by `sh2-p-wc`: it is absent from `NAT` and `P0`, and present in `P1a` to
  `P2`. In a build without it, its opcode byte is a malformed instruction (4.9).
- **Admission rule.** The lot report lists, for each primitive, the commands of the 84 names that would use
  it (E). A primitive with one user is dedicated: it is compiled by that command's feature, so its bytes
  fall into that command's cost (5.3), and it is listed as evidence for risk K3. `cut` may use generic
  primitives only.
- **Shared machinery.** Feature `sh2-p` compiles the routine machinery and every generic primitive, in the
  area `A_prog` (5.2), with the probe routine below. `sh2-p-wc` and `sh2-p-cut` add no function and no
  opcode to `A_prog`: each adds one routine to the image and maps the command name to it in the sorted
  table of 4.6, and `sh2-p-wc` adds `KCOUNT` in its own area. No file under `kernel/src/cmd/` changes: the
  Rust code of a replaced command leaves a module through the reducer, as the area `A_x` of its exclusive
  functions (5.2).
- **Probe routine.** One routine under the reserved name `sh2-probe`, present in the image of the five
  builds `P0` to `P2`, with the same bytes in each. It executes every shared opcode and every generic
  primitive, and prints a checked result. It contains no dedicated opcode. Its cases run on those five
  builds, and a unit test counts the opcodes that the probe executes: each shared opcode at least once.
  The shared machinery is thus reachable and working in `P0`, where no command uses it, so neither the
  compiler nor the optimizer can drop a part of it.
- **Coverage of a dedicated primitive.** It is tested only in the builds of its command. The `wc` cases
  of corpus P execute `KCOUNT` in `P1a` to `P2`, and a unit test under `sh2-p-wc` counts it at least
  once. A unit test without `sh2-p-wc` checks that the opcode byte of `KCOUNT` ends in a kernel error.
  Its bytes are thus in `m_wc` and in no other quantity (5.3): `P0` cannot hold them.
- **Builds.** All six have the stage C interpreter, the same ABI and, `sh2-probe` apart, the same command
  names. Each passes corpus P, streams and side effects, with `sh2` selected.

| Build | Command routines in the image | `wc` served by | `cut` served by | Rust code in the file |
|---|---|---|---|---|
| `NAT` | no machinery, no probe | Rust | Rust | `wc`, `cut` |
| `P0` | none | Rust | Rust | `wc`, `cut` |
| `P1a` | `wc` | routine | Rust | `wc`, `cut` |
| `P1` | `wc` | routine | Rust | `cut` |
| `P2a` | `wc`, `cut` | routine | routine | `cut` |
| `P2` | `wc`, `cut` | routine | routine | neither |

`NAT` is the retained-native build and `P2` the program-replacement build. Each step of the chain changes
one thing, so each cost and each saving of 5.3 is a difference of two working modules. Two rules of 5.2
keep everything else equal along the chain: the functions of `A_prog` are retained in the five builds
`P0` to `P2`, and the six modules are reduced with one map of `A_old`.

### 4.9 Security position

- **First party, immutable.** The image is built from this repository and embedded. No export loads
  bytecode. A script chunk is written only by the embedded front end.
- **Checked execution.** Operands, jump targets, pool and table indices are bounds-checked at use; a failed
  check is a kernel error and the fiber refuses further calls. No `unsafe` is added.
- **Default deny.** No import is added. The host sees the request kinds it sees today.
- **No panic machinery.** No `core::fmt`, no `unwrap` or `expect` outside tests (SZ R3, R4).
- **Adversarial set (committed by lot BC-1).** Nesting at and beyond the depth limit, a 1 MiB word, a
  statement of 100,000 tokens, 16 MiB of standard input through each command of the corpus (as one line
  and as one-byte lines), unterminated quotes and here-documents, NUL and invalid UTF-8 bytes, every
  class `unsupported` construct, a stale epoch, a reply of the wrong kind, and 10,000 random byte
  strings from a seeded generator. Required: no trap, no kernel error on any script input, memory
  under the configured limit. The fixed inputs, the generator, its seed and the assertions are committed
  by lot BC-1, before any stage C code, and sit under the judges tag (7.1). The set runs in every lot from
  BC-5a on. BC-10 runs it at the freeze tag and adds nothing to it.

## 5. Measurement protocol

### 5.1 Artefacts and engines

Every artefact is built from one commit with the compiler pin, the release profile, the `RUSTFLAGS` and the
`wasm-opt` arguments of the shipped core.

| Name | What it is | Use |
|---|---|---|
| `K0` | default build, no feature: the complete current module | must equal the base build byte for byte |
| `K`, `K[n]` | feature build with every stage; build of stage n; both interpreters | timed rows `sh2` against `cur` |
| `K[P]` | feature build of stage P with both routines mapped | timed program rows |
| `K[M]` | `K` with the paired sampler of 5.7 (feature `sh2-mem`) | heap rows only |
| `Kn` | named, pre-optimizer twin of a build (`buildNamedCore`) | input of the reducer |
| `K0u`, `K0r` | default `Kn` with no cuts, stripped and optimized as in 5.2, respectively without and with retention | matched control pair, `c_full` from `K0r` |
| `C[n]` | current module of stage n: `K0` with area `A_old` reduced to what corpus n executes | sizes; engine `cur-only` |
| `N[n]` | replacement module of stage n: `K[n]` with `A_old` reduced to what corpus n executes when `sh2` is selected, and `A_new` whole | sizes; engine `new-only` |
| `N*[n]` | `N[n]` with `A_new` reduced by the same rule | second reading; engine `new-only*` |
| chain of 4.8 | the six stage P builds: `A_old` reduced by the one chain map of 5.2, `A_new` whole | program sizes |
| `stub(X)` | a module whose functions of area X are replaced by `unreachable` | diagnostic only |

A **measured module** passes its corpus after optimization (streams and side effects), carries the
retention set of 5.2 and preserves the production ABI. The retention table is only for the judge.
Only measured modules enter size rows. KR also uses two uncut controls without retention, `K0`
and `K0u`. Both must pass the same cases as `K0r`. Neither replaces `K0r` in a row. Stubs are
diagnostics only.

| Engine | Module and selection |
|---|---|
| `sh2` / `cur` | `K`, with `sh2` or the current VM selected |
| `base` | `K0` |
| `new-only`, `new-only*` | `N[D]`, `N*[D]` |
| `cur-only` | `C[D]` |
| `nat` / `prog` | `K[C]` / `K[P]`, both with `sh2` selected: Rust `wc` and `cut` behind the interface, or the routines |
| `ref` | just-bash 3.6.0, installed by `installReference` from `bench/pins.json` |

`sh2` and `cur` are one module behind one facade: a difference between them is a difference between the
two interpreters. `nat` and `prog` run the same interpreter and differ only by the command table.

### 5.2 The reducer

1. **Instrument.** A first-party Node tool decodes every function body of `Kn` and inserts a one-byte store
   into a coverage map at each *leader*: the start of a body, the start of every `block`, `loop`, `if` and
   `else`, and the position after every `end` inside a body. It adds no import and changes no function index
   and no byte of memory 0 (point PT2). An unknown opcode aborts the tool. In counting mode the tool adds
   one 64-bit counter, the native work `W`: one per executed leader, plus the length divided by 256 of
   every `memory.copy` and `memory.fill`. The harness reads it between two export calls (4.5).
2. **Run.** The instrumented module loads through the internal kernel option (point PT1) and runs a corpus
   with one interpreter selected, three times under each condition in which the reduced module runs later:
   fuel 1, 7, 4,096 and unbounded. Log the actual `fiber.run` arguments and a case that yields
   under fuel 1. Keep the case's `maxWorkUnits` unchanged. Use the cumulative `ok` and `err` cases
   of 3.7, including G and eligible replays. Keep rejection tests outside the map and timings.
   Compare each run with its expectation, including effects. Union the twelve maps per case.
   Identify a leader within a build by function index and ordinal. Demangled names can collide.
3. **Reduce inside an area.** An area is a set of functions given by demangled path prefixes, frozen in the
   branch file. Inside the area, in each sequence, everything from the first leader that never ran up to
   the closing `end` or `else` becomes one `unreachable`, recorded in a side table (function, leader). This
   is type-correct because `unreachable` is stack-polymorphic. Functions outside the area are not touched.
4. **Retention set.** `R` is the set of functions of `K0` outside `A_old` and `A_new`. In every measured
   module each function of `R` is made a root for the optimizer by one construct, identical byte for byte
   in every module (point PT16); `K0` with that construct is written `K0r`. The commands, the engines and
   the ABI code are thus the same functions in all modules of a comparison, whatever each interpreter
   reaches. In a chain build, `R` loses the area `A_x` of each replaced command, and those functions are
   stubbed: the module passes corpus P, which shows that nothing reaches them. In the five builds `P0` to
   `P2`, `R` gains every function of `A_prog`: the shared program machinery is a root in each of them.
5. **Closure rule.** The reduced module must validate and give the expected results on its corpus under
   the four slicings. When a case fails:
   - a diagnostic twin stores the full cut identifier before each inserted `unreachable`. Test the
     distinction between IDs 1 and 257. An unidentified failure invalidates the run.
   - the case runs ten more times, alone, on the instrumented module;
   - if the leader runs at least once there, the execution is not deterministic: the cause is recorded,
     the leader joins a committed pin list, and steps 3 to 5 repeat;
   - if it never runs there, the reduced module and the instrumented one behave differently: a tool
     defect. The tool is repaired under a new judges tag (7.1).

   A module is valid after at most three repetitions and with at most 16 pinned leaders. Beyond either
   bound the module is `invalid`: no quantity that uses it exists, gate EV3 fails, and no stub stands in.
6. **Optimize and measure.** Strip the custom sections, run the shipped `wasm-opt` arguments, check the
   corpus again on the optimized module. The measure is the gzip-9 size of that file. A twin optimized with
   names kept must show the same functions of `R` in every module of a comparison (point PT7).
7. **Stub.** `stub(X)` is the reduction of area X with an empty map, with the retention set. It must
   validate and instantiate. It is a diagnostic.

Areas: `A_old` = `fiber/**` and `fiber.rs` without `fiber/sh2*`; `A_new` = `fiber/sh2*`; `A_prog` = the
part of `A_new` that holds the routine machinery and the generic primitives (`fiber/sh2/prog*`); `A_cmd` =
`cmd/**`; `A_x` = the functions of one command x that no other command uses; `A_eng` = `regex/**`,
`glob/**`, `fs.rs`, `format/**`, `num/**`; `A_abi` = `glue/**`, `bindings/**` and the `wit-bindgen` origin.

**One map for the chain.** The six builds of 4.8 share one reduction of `A_old`.

- **Union.** The instrumented twin of each build runs corpora C and P with `sh2` selected, under the four
  slicings; the five builds `P0` to `P2` also run the probe cases. The chain map is the union of the six
  coverage maps over `A_old`, keyed by unique function identity and leader ordinal. Check the mapping
  across builds using full symbols and leader sequences. Keep ambiguous matches whole and list them.
  Record the map in the lot report.
- **One reduction.** Every module of the chain is reduced with that map and with no other. The six modules
  keep the same leaders of `A_old`; a module keeps some that its own runs never reached.
- **Precondition, checked by the tool.** The six named twins hold the same functions of `A_old`, each with
  the same sequence of leaders. A function that differs between two twins is kept whole in the six modules
  and listed.
- **Closure.** The closure rule applies to each module under the common map. A pinned leader joins the map,
  so the six modules.

The reducer applies no proportional rule and attributes no data. Nothing is subtracted as a floor: read-only
data, the bytecode image and the retained Rust code stay inside every measured file.

### 5.3 Size quantities

Every quantity is the gzip-9 size of a measured module, or a difference of two of them. A lower-case name
is the size of the module of the same name.

| Quantity | Definition | Reading |
|---|---|---|
| `c_n`, n in A, B, C, D | size of `C[n]` | today's interpreter at stage n, in a whole core |
| `c_full` | size of `K0r` | the complete current core |
| `n_n` | size of `N[n]` | `sh2` at stage n, in a whole core |
| `G_n` | `c_n - n_n` | saving of the replacement at stage n |
| `s_AB`, `s_BC`, `s_CD` | `(n_B - n_A) / (c_B - c_A)`, and so on | bytes of `sh2` per byte of today's interpreter, per stage step |
| `F_P` | `p0 - nat` | the whole shared machinery: routine machinery, every generic primitive, probe routine; no command routine |
| `m_wc`, `m_cut` | `p1a - p0`, `p2a - p1` | cost of adding one program: routine, image bytes, table entry, dedicated primitive |
| `w_wc`, `w_cut` | `p1a - p1`, `p2a - p2` | bytes that leave the file with the Rust command |
| `G_P` | `nat - p2` | saving of the program replacement, as built |

- **Identity.** `G_P = w_wc + w_cut - m_wc - m_cut - F_P`, exactly: the six builds form one chain.
- **Attribution along the chain.** The five builds `P0` to `P2` hold the same functions of `A_prog`, checked
  on the twins optimized with names kept (point PT7), and the six modules hold the same leaders of `A_old`.
  A step of the chain therefore differs from the previous one by what it adds or removes, and by no
  difference of pruning. No shared primitive can fall into `m_wc` or `m_cut`: every generic primitive is
  already in `P0`, and `cut` uses no other. `F_P` contains the probe routine; its image bytes are reported
  and are not subtracted.
- **Denominators.** A ratio exists only if its denominator is large enough: at least 6,000 B for each of
  `c_B - c_A`, `c_C - c_B` and `c_D - c_C`; at least 1,500 B for `w_cut`; `c_full - c_D` above zero. A ratio
  that does not exist passes no row and fails no row (6.2).
- **No direction is claimed.** `N[n]` keeps all of `sh2`, while `C[n]` has lost the branches of today's
  interpreter that the corpus does not reach. Gzip is not additive, so this does not make a ratio a bound.
  The rows use `N[n]`; the report gives every quantity a second time with `N*[n]`.
- **Retention control KR.** Use the same named input, stripping, optimizer and Node gzip-9 for both
  files. Require `abs(gzip(K0r) - gzip(K0u)) <= 0.01 x gzip(K0)`. Report all three hashes and sizes.
  Rerun the control on the calibration corpus at KA. Check retained identities and multiplicities
  after optimization (PT7, PT16) on every rooted file. Table length alone cannot establish retention.
- **Diagnostics, never in a threshold or a gate:** raw code and data bytes; function-body bytes per area;
  stub readings (`c_full` minus the size of `stub(A_old)` as a reading of today's interpreter; the buckets
  of `A_cmd`, `A_eng`, `A_abi` by successive stubs); the function-list figure of SZ 6.4; bytes per non-test
  line of `sh2` (SZ 7).

**Calibration gate KA (end of lot BC-2c).** `c_A` to `c_D` and `c_full` come from the current VM, so they
are measurable before `sh2` changes. The lot publishes them with the diagnostics. The experiment continues
only if KR holds, each adjacent increment is at least 6,000 B, `c_full > c_D` and
`c_D - c_A >= 0.20 x (c_full - c_A)`, an extrapolation
factor of at most 5. Otherwise the conductor returns to the owner with the table (question Q3). The lot
also sets the stub reading of today's interpreter against the 212,600 B on which threshold Z1 rests (6.2).
A distance above 15 % goes to the owner before measuring a replacement (Q1). This review checks
the premise of Z1. The stub cannot pass or fail a size row.

### 5.4 Density, projection and hold-out

- **Stage density.** `r = (n_D - n_A) / (c_D - c_A)`, with `G_A` for the fixed part: the growth of the
  replacement from A to D per byte of today's growth, and the saving already present at stage A.
- **Fit.** `rho = (n_C - n_A) / (c_C - c_A)`. `rho_min` and `rho_max` are the smallest and the largest of
  `s_AB`, `s_BC` and `s_CD`.
- **Fit tag.** The CI run that closes lot BC-6 computes `rho`, `n_A` and `c_A`. They are committed in the
  fit file with the sha256 of the nine modules they come from (`C[n]`, `N[n]` and `N*[n]` for n in A, B
  and C), under the tag `sz-bc-fit`, before BC-7 or BC-8a starts.
- **Hold-out.** `n_D_pred = n_A + rho x (c_D - c_A)` and `e_D = (n_D - n_D_pred) / (n_D_pred - n_A)`.
- **Hold-out integrity.** Stages D and P are additive: every line of lots BC-7, BC-8a and BC-8b is compiled
  only under `sh2-d` or `sh2-p`, and no code of stages A to C changes after the fit tag. The proof is on
  the files. At the freeze tag the nine modules are built again, and the sha256 of each whole file must
  equal the one committed at the fit tag (point PT19). The values `n_A`, `n_B`, `n_C` and `rho` at the
  freeze tag are then the frozen ones. If one module differs by one byte, in any section and whatever the
  cause, the hold-out is void: `e_D` does not exist. No weaker comparison stands in: neither equal gzip
  sizes nor equal function bodies show that two modules are the same. A new hold-out needs an owner
  decision: a further stage, fixed before its code, and a new fit tag.
- **Projection of the whole core.** Central: `CORE_proj = n_A + rho x (c_full - c_A)`. Pessimistic:
  `CORE_pess = max(n_D, n_D_pred) + rho_max x (c_full - c_D)`, never below the central value. Savings:
  `SAVE_proj = c_full - CORE_proj` and `SAVE_pess = c_full - CORE_pess`.
- **Stage D reading.** `SAVE_D = c_full - n_D` is a difference of two measured files and involves no fit.
  It is not a bound on the saving of a complete interpreter, in either direction: gzip size is not
  monotonic when code is added or removed, and the stages after D can merge handlers that exist at stage
  D. It is a diagnostic only. It enters no row of section 6.
- **State of the projection.** Exactly one of four states, tested in this order.
  - `unstable`: a stage slope is zero or negative; or the central formula evaluated with `rho_min` and
    with `rho_max` gives savings that differ by more than `0.20 x SAVE_proj`.
  - `unproven`: the hold-out is void; or `e_D > +0.15`, the fit underestimates the hold-out.
  - `conservative`: `e_D < -0.15`, the fit overestimates the hold-out. `CORE_proj` and `CORE_pess` are
    then upper readings of the core, and the two savings are lower readings.
  - `confirmed`: `-0.15 <= e_D <= +0.15`. The hold-out agrees with the fit on both sides.

  The projection exists in the states `confirmed` and `conservative`. What each state can support differs
  (6.2). Only a `confirmed` projection can show that the saving is missed: a `conservative` one reads the
  saving too low, so a low value proves nothing. A `conservative` projection can show that the saving is
  reached, since its pessimistic reading is lower still.
- **Programs.** `rho_cut = m_cut / w_cut`, which exists only if `w_cut >= 1,500 B` and `m_cut > 0`.
  `rho_wc = m_wc / w_wc` is reported only, since `wc` relies on a dedicated primitive. The report also
  gives `G_P` and the break-even count `F_P / (w_cut - m_cut)`: the number of commands like `cut` that pay
  for the machinery.

### 5.5 How `sh2` and the families add up to 176,000 B

The budget identity of SZ 2.1 is the frame: 29,000 (JS) + 67,500 (core) + 74,500 (families) + 5,000
(reserve) = 176,000 B. The core is 41,410 (interpreter) + 24,190 (rest), plus 1,900 B left unallocated by
the removal of the snapshot (OD12).

| Term | Budget | Evidence so far | Measured by |
|---|---:|---|---|
| JS graph | 29,000 | 31,844 today (M) | probe A7p (flat ABI), not this lot |
| Interpreter | 41,410 | spike: 25,100 B raw projected, about 10,300 B gzip (E, low reading) | this lot: `SAVE_proj`, `SAVE_pess` (row Z1) |
| Rest of the core | 24,190 | no measure from C0 or B1 | not this lot: SZ-A, C7 and C13; the stub buckets are a diagnostic |
| Families | 74,500 | B1: at most 511 B raw per module (L), so 13 modules cost under 2,800 B gzip (E); the commands inside keep today's density | G-B1, trigger T1 (SZ P10), and the program track here |
| Reserve | 5,000 | — | owner |

- **What each spike contributes.** C0 can only lower the interpreter term. B1 moves bytes out of the core
  at a small fixed cost per module and shortens the cold path; it lowers no total. Neither reduces the
  bytes of the commands themselves: that is SZ P10, and the program track here.
- **Headroom.** `H_int = SAVE_pess - 171,000 B` (6.2). If the spike's projection held, `H_int` would be
  about 31,000 B (E). The report sets `H_int` against the known gaps of the other terms, first of all the `re`
  family: built from today's engine, the four pilots weigh 27,134 B gzip (L), almost all of it `re`,
  against a cap of 10,250 B.
- **Two readings of `P_total`, both reported. Neither is a threshold or a verdict condition (6.4).**
  - *Plan reading:* every term other than the interpreter at its SZ budget. It holds when row Z1 passes
    and every other SZ budget is met; this lot measures none of the others.
  - *Current architecture.* At KA inventory eager and lazy JS, loader, shipped families, remaining
    commands and reserve on the same base. Report measured sums separately from estimates. The
    65,000 B growth in 2.1 predates new commands. Reprice only missing parity work. Never charge a
    command in both the core and a future family allocation. Count real duplicates in shipped files.
    Show the gap to 176,000 B and the cold gap to 87,500 B. When a projection exists, also show the
    scenario with `CORE_proj` replacing the core, with its retention and packaging differences named.
    Only a parity build of the browser graph can establish the package result.
- **`P_cold`.** `P_cold` = eager JS + core. `sh2` is compiled Rust in the core: no part of it is assumed
  lazy. Program images are counted in the core, inside every measured file of the chain, unless the pack
  optional BC-8c study measures a lazy pack, its file size, the bytes duplicated between the eager
  image and the pack, and the first-use time. Without the probe, any lazy-pack saving reads `unproven`.
- **Combined build (optional BC-9).** On a merge of `spike/sz-bc` and `spike/sz-b1`, `grep` runs from `sh2` through
  the interface into the `re` family. Report the gzip-9 size of the combined core and each family file,
  with test-only `tp` identified, and M4 `grep -c`. For the SZ budget, sum the JS graph, the combined core and
  each shipped family once, then account for missing parity commands and reserve as separate terms. Count
  both regex copies for as long as both are linked. Record `unmeasured` until the owner commissions
  this study after DP-BC. Neither optional study affects an interpreter or program verdict.

### 5.6 Speed

Protocol of Annex H: Node built-ins only, `LC_ALL=C`, `TZ=UTC`, engines interleaved in one job, 20 discarded
warm-up iterations, interpolated median, and a workload is timed only when its output equals the expected
result.

- **Two timings.** `e`, end to end: the facade's `exec`. `k`, kernel time: the sum of the durations of the
  core export calls of that exec, taken by a wrapper that the harness installs through the internal kernel
  option, identical for every engine of this repository. Ratios between two such engines are gated on `k`:
  the host cost that both share inside `e` would pull a ratio towards 1. `ref` has only `e`.
- **Equal conditions.** Timed runs use unbounded fuel and limits that no engine reaches. For each cell the
  harness records the number of export calls, the host requests by kind and the bytes in and out. A row
  that compares two engines of this repository is valid only if these are equal. Fuel slices are measured
  apart (row Y).
- **Equal pruning.** A row on whole-module properties (start, RSS) compares modules reduced by the same
  rule on the same corpus: `new-only` and `new-only*` against `cur-only`. `cur-only / base` is reported
  beside them: it is the effect of pruning alone.
- **Cold start is measured directly**, in fresh processes, on real modules. Nothing is synthesized.

| Id | Workload | Engines | Quantity |
|---|---|---|---|
| M1 | fresh process: import, constructor, first `echo hi`; 30 processes x 3 seeds | `new-only`, `new-only*`, `cur-only`, `base`, `ref` | ms |
| M2 | warm `new Bash()`, method of `bench/` | as M1 | ms |
| M3a | `echo hi`, method of `bench/` | `sh2`, `cur`, `base`, `ref` | `k` and `e` |
| M3b | 1,000 iterations. Form F: `for i in <1,000 words>; do true; done`. Form W, once stage D exists: `while` with `$((i+1))` and `[[ != ]]` | `sh2`, `cur`, `base`, `ref` | `k` and `e` |
| M4g | lines of 40 bytes on standard input: `grep -c hit`, today's command behind the interface | `sh2`, `cur`, `ref` | `k` and `e` at 10,000 lines; slope per line from 1,000 and 10,000 |
| M4p | same input: `wc -l` and `cut -d, -f2` | `prog`, `nat`, `ref` | as M4g |
| M5 | RSS delta after the first exec, Annex H method | as M1 | bytes |
| L1 | script of `echo hi` lines, 100 and 1,000 | `sh2`, `cur`, `ref` | slope per command, compilation included |
| L2 | `v=a; echo "$v" \| wc -c`, repeated 100 and 1,000 times | `sh2`, `cur`, `ref` | slope per pipeline |
| L3 | `x=$(echo $(echo a))`, repeated 100 and 1,000 times | `sh2`, `cur`, `ref` | slope per nested evaluation |
| L4 | a function called in a loop, 1,000 and 10,000 calls | `sh2`, `cur`, `ref` | slope per call |
| Y | M3b form F with a fuel slice of 4,096 | `sh2`, `cur` | time per slice, reported |

`sed`, `awk` and `sort` of M4 do not exist in today's core: `N-A`. In M4p both engines run `sh2`: `prog`
serves the command by a routine and `nat` by today's Rust command. The current VM takes no part in the
program rows.

- **Rounds.** A CI job runs five rounds; a round times every cell once, in an order rotated per round. A
  cell has at least 1,000 samples and 2 s (200 samples for the 10,000-line cells). The job value of a row is
  the median of its five round values. The verdict value is the median of three jobs. The spread, largest
  minus smallest round value over the verdict value, is reported.
- **Valid slope.** For each engine and in every round, the time at the larger size is at least three times
  the time at the smaller size, and the spread of the row is at most 0.20. Otherwise both sizes are
  multiplied by four, once, and the job is rerun. A row still not valid reads `invalid`.
- **Controls.** `cur / base` on M3a and M3b, and `prog / nat` on M3a, lie within 0.95 to 1.05. The
  reference's value of M1, M2 and
  M3a lies within 0.6x to 1.25x of its recorded value (SZ 8.3); for the new workloads the judged run of lot
  BC-3 records the value. A run that misses a control is void and is rerun, at most three times.

### 5.7 Heap

Each script runs on a fresh instance of `K[M]`, once per interpreter. `K[M]` is `K` plus the feature
`sh2-mem`, which adds one paired sampler and nothing else. It gives no size and no timed row.

- **Two counters.** `a` is the `used` counter of the wrapper around the global allocator
  (`mem/ceiling.rs`, M, read). It sees every allocation of the instance, including the source text, the
  compile stack, the chunks, the pool, the frames and the buffers (point PT17). `b` is the `used` counter
  of the budget that `maxLiveBytes` caps for the top-level exec; a nested evaluation charges a child of
  it, so its bytes are in `b` too (M, read: `mem/budget.rs`). Neither counter belongs to an interpreter.
  `a` changes only in the four entry points of the wrapper, and a budget counter only in
  `Budget::charge` and `Budget::release` (M, read).
- **One baseline.** The harness calls the existing `usage()` immediately before the exec. In `K[M]` that
  call also arms the sampler. It returns `a0`; the budget of the exec does not exist yet, so `b0 = 0`.
  Every later value is a difference from that one instant: `da = a - a0` and `db = b`. Bytes allocated
  for the exec before its budget exists, such as its lifted arguments, are thus inside `da`.
- **Blocks of the exec.** `da` is the net growth of the heap, not the live bytes of the exec: an exec
  that releases a block allocated before the baseline lowers it. The sampler therefore keeps the set of
  the blocks allocated since arming, in memory that `a` does not count (point PT21). A release of a
  block outside that set is a release of earlier memory. A reallocation of such a block releases it and
  makes a block of the exec at the new size. Two sums follow:
  - `x`, the live bytes of the blocks allocated since arming: what the exec owns;
  - `p`, the bytes of earlier blocks released since arming.
- **Synchronized samples.** The sampler runs after every update of either counter: an allocation, a
  reallocation or a release in the wrapper, and every `Budget::charge` and `Budget::release` that changes
  `b`. One call reads `a`, `b`, `x` and `p` together and forms two gaps:
  - `u = x - db`, the live bytes owned by the exec that the limit does not count at that instant;
  - `u_net = da - db`, the same on the net growth.

  Every change of either counter is followed by a sample, so every value that the pair takes during the
  exec is sampled. The maxima below are exact, and they rest on no assumption about the order of a
  charge and its allocation. Where a charge precedes its allocation and a release follows its
  deallocation (M, read: `alloc_charged`, `free_charged`), the state in between reads lower. Where code
  does the reverse, or releases a charge while the block stays live, the gap exists at that instant and
  the sample taken after the budget update holds it.
- **Readings.** Over all samples of the exec: `A = max da` (gated), `X = max x`, `B = max db`,
  `U = max u` (gated) and `U_net = max u_net`, with the sample index of each maximum, and the final `p`.
  `U` is a maximum of synchronized differences, not a difference of two maxima. Since `x = db + u` at
  every sample, `X <= maxLiveBytes + U`: the limit bounds the live bytes that the exec owns up to `U`.
  Since `p >= 0`, `A <= X` and `U_net <= U`. When `p` stays 0 the two pairs are equal; otherwise both
  are reported, and the row uses `U`. The readings leave through a reserved entry of the result
  environment (point PT18).
- **Controls.** At every sample `da = x - p`. Whenever the exec raises the allocator's own `high-water`,
  that value minus `a0` equals `A`. The smallest `maxLiveBytes` at which the exec succeeds, found by
  bisection, equals `B` (point PT12). A script that misses a control has no heap row until the sampler
  is repaired.

The size of memory 0 after the exec is reported with them.

| Id | Script | Reading |
|---|---|---|
| MEM1 | one group `{ ...; }` of 1,000 distinct simple commands | one statement, so its whole chunk is live: stands for "live heap after compile" (SZ 6.3) |
| MEM2 | 200 function definitions, then one call | code that must stay live |
| MEM3 | M3b form F at 1,000 and at 10,000 iterations | growth per iteration |

### 5.8 Replay and named-build rules

- **Replay.** Classify the 120 ids under PT13 before KA. Require each one on `sh2` from its first
  eligible stage, including A in BC-5a and B in BC-5. Preserve the exclusion reasons and counts.
- **EVOL D4.** Its existing acceptance tests are replayed with `sh2` selected (SZ 6.3).
- **Rule counts.** `ruleCounts` and `countPanicSites` of the base commit run on the named feature build. The
  ceilings of `size-budget.json` hold (r1 49, r3 61, r4 3,599, r5 6, r6 21, r10 266), and no function of
  `sh2` appears in the r1, r3, r5, r6 or r10 lists.
- **Rules without a gate.** R2 by the existing `size_of` test; R7, R9 and R11 by the option and name tables
  of 4.6 and 4.8; R8 and R13 by review. The report lists the 15 largest functions of `sh2`.
- **Reproducibility.** Two CI builds from an empty cache give byte-identical `K0`, `K` and measured modules.

## 6. Verdict

BC-0 records the revision 7 thresholds. Keep the verdict rows unchanged. Before KR, record any
owner-approved checkpoint changes in a new version of the data file (7.1, Q1). No local pilot
establishes a verdict quantity.

### 6.1 Validity gates, per track

A track has a verdict only if it is complete at the freeze tag (7.4) and every gate of that track holds
there. A failed gate gives that track the outcome `invalid evidence`, which is neither `go` nor `no-go`:
the lot repairs the cause and measures again. After three void CI runs the conductor returns to the owner.
The gates of a track that is `stopped` or `not run` are not evaluated, and block nothing.

| Id | Gate | Interpreter track | Program track |
|---|---|---|---|
| EV1 | `K0` is byte-identical to the base build; builds are reproducible (5.8) | yes | yes |
| EV2 | `sh2` gives the expected result, streams and side effects, on every `ok` and `err` case, and satisfies the rejection contract on every `unsupported` case | corpora A to D, replay set | corpus P, on `NAT` and on `P2`; the probe cases on `P0` to `P2` |
| EV3 | every measured module is valid: closure rule, retention check and control (5.2, 5.3) | `C[n]`, `N[n]`, `N*[n]` | the chain of 4.8, under its one map, with `A_prog` retained |
| EV4 | every test of 4.5 passes, command polls included; a command-step miss or a breach of the yield discipline is listed, and passes only under an owner ruling on Q12 | corpora A to D | corpus P |
| EV5 | the adversarial set of the judges tag passes (4.9); the fresh-seed set shows no unexplained mismatch | stage D grammar | stage P surface |
| EV6 | every timed row is valid: equal conditions, valid slopes, controls (5.6) | its rows | its rows |
| EV7 | the rule counts of 5.8 hold | on `K` | on `K[P]` |
| EV8 | the thresholds file, the harness, the reducer and the corpus are those of the judges tag | yes | yes |

- **Dependence.** Programs run on the stage C loop, so the program track carries the stage A to C part
  of three gates as its own: EV2 on corpora A to C and on the replay ids inside stage C (PT13), EV4 on
  corpora A to C, and EV5 on the build `K[C]`. A failure there fails the program track. These parts are
  evaluated at the freeze tag whatever the state of the interpreter track. Nothing of stage D enters
  them: a gate that fails on stage D alone fails the interpreter track only. A failure of the program
  track leaves the interpreter track untouched.
- **Fresh-seed rule (EV5).** A mismatch is explained in two cases only: the script lies outside the stage
  and the rejection contract holds; or today's core gives two different results for the script in two
  runs, and the script is listed and left out. Any other mismatch, in streams or in side effects, is a
  defect of `sh2` and fails the gate. `sh2` is then repaired, a new freeze tag is set, every size and
  speed quantity is measured again at that tag, and a new CI run draws a new seed. After two such cycles
  the conductor returns to the owner. After any repair the nine fit modules are compared again with
  their fit-tag hashes. A repair confined to code under `sh2-d` or `sh2-p` is expected to leave them
  byte-identical; a repair of stage A to C code changes them. A module that differs voids the hold-out,
  with no fallback (5.4).

### 6.2 Size rows

A row is `fail` if its fail condition holds; otherwise `pass` if its pass condition holds; otherwise
`open`. The fail condition is tested first, so a row has exactly one state. A condition on a quantity that
does not exist (5.3, 5.4) is false: such a row can only be `open`.

| Id | Track | Quantity | `fail` if | `pass` if |
|---|---|---|---|---|
| Z1 | interpreter | saving on the whole core | the projection is `confirmed` and `SAVE_proj` < 171,000 B | the projection is `confirmed` or `conservative`, and `SAVE_pess` >= 171,000 B |
| Z2 | interpreter | stage density `r`, fixed part `G_A` | `r` > 0.40, or `G_A` < 0 | `r` <= 0.25 and `G_A` >= 0 |
| Z3 | programs | `rho_cut` | > 0.50 | <= 0.35 |
| Z4 | programs | fixed part `F_P` | > 10,000 B | <= 5,000 B |

States of Z1 by state of the projection (5.4):

| Projection | Z1 can be `fail` | Z1 can be `pass` | Otherwise |
|---|---|---|---|
| `confirmed` | yes, on `SAVE_proj` | yes, on `SAVE_pess` | `open` |
| `conservative` | no | yes, on `SAVE_pess` | `open` |
| `unproven`, `unstable` | no | no | `open` |

- A `fail` of Z1 rests on one thing only: a stable fit that the hold-out confirms within 15 % on both
  sides, and that still misses the saving. A hold-out error on one side alone never rejects.
- An `open` Z1 does not decide the track. The rule of 6.4 applies to all its rows: the track is `no-go`
  if another row is `fail`, and `inconclusive` otherwise.
- Report `SAVE_D` alongside the rows. It cannot determine a row or stop a complete track.

Derivation (E).

- **Z1.** The SZ 2.2 budget of the interpreter is 41,410 B, and today's interpreter weighs about 212,600 B
  in the file (2.1). Reaching the budget removes 171,190 B from the core, rounded to 171,000 B. The row
  tests that removal on whole files and needs the weight of neither interpreter alone. The 212,600 B is an
  estimate: KA sets it against the stub reading before any size of `sh2` exists (5.3, risk K19).
- **Z2.** The budget is about 0.20 of today's interpreter (41,410 B over 212,600 B). A replacement that
  grows by at most 0.25 B per byte of today's growth, and is no larger than today's code at stage A, is
  consistent with it; the owner's example value is kept.
- **Z3, Z4.** The seven families of plain commands (`fs`, `txa`, `txb`, `find`, `arch`, `hash`, `fmt`) are
  allocated 33,000 B. That allocation assumes SZ P10, half of today's density, so about 66,000 B in today's
  style. Programs cost `F_P + rho x 66,000`. With `F_P` = 5,000 and `rho` = 0.35 that is 28,100 B, under the
  allocation. With `rho` = 0.50, or with `F_P` = 10,000 at `rho` = 0.35, programs do no better than the
  families already assume. This arithmetic sets the thresholds. It is not a result: a single measured
  `rho_cut` does not give the density of seven families (6.4, 6.5). `re`, `sed`, `awk` and `jq` stay Rust
  engines at their allocations in both cases: no density is applied to them.

### 6.3 Speed and memory rows

Same rule: `fail` first, then `pass`, else `open`. Values are verdict values of 5.6: the median of three
CI jobs. No row is evaluated on a single job.

| Id | Track | Quantity | `fail` if | `pass` if |
|---|---|---|---:|---:|
| V1 | interpreter | M3a, `k`, `sh2 / cur` | > 1.30 | <= 1.00 |
| V2 | interpreter | M3b forms F and W, `k`, `sh2 / cur` | > 1.30 on either | <= 1.00 on both |
| V3 | interpreter | slopes L1 to L4, `k`, `sh2 / cur` | > 1.50 on any | <= 1.10 on each |
| V4 | interpreter | M4g, `k`, `sh2 / cur` (call path) | > 1.30 | <= 1.05 |
| V5 | interpreter | M1, M2, M5: `new-only / cur-only` and `new-only* / cur-only` | > 1.10 on any | <= 1.00 on each, and parts (a) and (b) of the SZ 8.3 rule hold for `new-only` |
| V6 | interpreter | MEM1, MEM2 and the growth per iteration of MEM3, reading `A`: `sh2 / cur`; synchronized gap `U` of `sh2` on MEM1 and MEM2, on the bytes that the exec owns (5.7) | a ratio > 1.50, or `U` above both the `U` of `cur` and 0.25 x `A` | each ratio <= 1.00, and `U` at most the larger of the `U` of `cur` and 0.10 x `A` |
| V7 | programs | M4p `cut`, slope per line, `k`, `prog / nat` | > 1.50 | <= 1.10 |
| V8 | programs | M4p `wc`, slope per line, `k`, `prog / nat` | > 1.50 | <= 1.10 |
| V9 | both | `e` against `ref`: M3a, M3b, L1 to L4 and M4g with `sh2` and `cur`; M4p with `prog` and `nat` | `sh2 / ref` or `prog / ref` > 1.00 | at most 1.10 x `cur / ref`, or 1.10 x `nat / ref` |

- V1 and V2 are the G-C0 criterion (SZ 6.4, 8.3). V4 is the call-cost criterion of G-B1. V3, V7 and V8 use
  the owner's example of 10 %.
- **Pre-existing breach.** A workload on which today's core is already slower than the reference
  (`cur / ref` or `nat / ref` > 1.00) is listed as a breach of today's core, and its V9 row is not
  evaluated: the bytecode is judged on that workload by its ratio inside this repository only. The same
  holds in V5 for a part of the SZ 8.3 rule that `base` already misses.
- In MEM3, when the growth per iteration of `cur` is zero, `fail` is a growth of `sh2` above 64 B per
  iteration and `pass` is zero.

### 6.4 Decision rule

Applied per track, at the freeze tag, in this order. It applies to a complete track only (7.4): stages A
to D for the interpreter track, stage P on stage C for the program track. A track that is `stopped`
(7.3) or `not run` (7.4) has no verdict of this section, and does not prevent the verdict of the other.

1. **`invalid evidence`**: a validity gate of the track fails (6.1).
2. **`no-go`**: a row of the track is `fail`. Interpreter rows: Z1, Z2, V1 to V6 and its V9 rows. Program
   rows: Z3, Z4, V7, V8 and its V9 rows.
3. **`go`**: every row of the track is `pass`.
4. **`inconclusive`**: otherwise, so at least one row is `open`.

| Interpreter track | Program track | Outcome |
|---|---|---|
| `go` | `go` | the interpreter component is feasible at its allocation; `cut` and `wc` are feasible as programs |
| `go` | any other | the interpreter component is feasible at its allocation; commands stay Rust families: path R of SZ 6.2 |
| `inconclusive` | any | owner decision on the table: extend the spike, or decide OD5 with the open rows named |
| `no-go` | any | the bytecode core fails, and programs have no loop to run on: OD5 options (I) or (c) |
| `invalid evidence` | any | no verdict: repair and measure again |
| `stopped` | `go` | `cut` and `wc` are feasible as programs on the stage C loop. That loop has no verdict: the bytecode core is neither shown nor rejected, and the owner decides with the stop record |
| `stopped` | `no-go`, `inconclusive` or `invalid evidence` | the program outcome alone, as the rule above states it; no statement on the interpreter |
| `stopped` | `stopped` or `not run` | no freeze tag and no verdict: preliminary rows and records only (7.4) |

In the five rows that start with a verdict of the interpreter track, "any" and "any other" include a
program track that is `stopped` or `not run`: the interpreter outcome then stands alone, and the table
of lot BC-10 names the state of the program track with its record.

The outcomes separate an architectural failure (`no-go`: a measured value in a fail band), evidence that is
valid but not strong enough (`inconclusive`), a defect of the experiment (`invalid evidence`), a stop
before the end (`stopped`, 7.3) and a track that the plan leaves out (`not run`, 7.4). The last two are
states, not verdicts. The verdict table lists, for every row: the value, its tag, the CI runs and the
commit.

**What a `go` states.**

- **Component level.** A `go` supports interpreter feasibility at the measured speed under the
  calibration of Z1. It measures a saving on whole files. The 41,410 B allocation remains an
  assumption about the split of those bytes. Package feasibility also depends on JS at 29,000 B,
  the rest of the core at 24,190 B, families at 74,500 B and reserve at 5,000 B.
- **Not the package targets.** `P_total` <= 176,000 B and `P_cold` <= 87,500 B are not verdict conditions.
  No outcome of this lot shows them. The report gives the distance (5.5).
- **Programs.** A `go` on the program track is established for `cut` and `wc`. It does not give the
  density of the seven plain-command families. No family allocation is recomputed from `rho_cut` and `F_P`
  before the hold-out of 6.5. With the interpreter track `stopped`, it holds on a loop whose size and
  speed have no verdict: no amendment of 11.2 follows from it before the owner decides on the
  interpreter.

### 6.5 Program hold-out, required before program packs are generalized

A lot outside this experiment and its caps, `SZ-BC-PH`, opened only by an owner decision at DP-BC.

- **Selection.** Two commands of today's core, from two families other than the family of `cut`, chosen by
  the owner after the freeze tag. The builder lanes of this experiment do not choose them.
- **Fixed means.** The loop and the routine machinery are those of the freeze tag. A new primitive is
  admitted only by the rule of 4.8. One with a single user among the 84 names is dedicated: its bytes fall
  into the `m_x` of that command. Any other is generic and enlarges the shared machinery. The added
  generic primitives are compiled by one more feature, `sh2-ph`, which implies `sh2-p`: without it, a
  build of the hold-out commit holds the shared machinery of the freeze tag.
- **Builds, from one commit.** All follow the rules of 4.8 and 5.2.
  - *Expanded chain.* `NAT`, then `P0'` to `P2'` with `sh2-ph`, then two more builds per command x.
    Every build from `P0'` on holds every generic primitive, the added ones included, and the probe
    executes them.
  - *Control.* `P0c`, the build `P0` without `sh2-ph`: the original shared machinery and the original
    probe. In its named twin, before reduction, the functions of `A_prog` have the names and the bodies
    that they have in `P0` at the freeze tag. If they differ, the control does not exist, and neither
    does `dF`.
- **One map.** The chain map of the hold-out is the union, over `A_old`, of the coverage maps of every
  build above, the control included. Each module is reduced with that map and with no other. The
  precondition and the closure rule of 5.2 apply to all of them, so `P0c` and `P0'` keep the same
  leaders of `A_old`.
- **Measure.** `F_P' = p0' - nat` and `F_Pc = p0c - nat` are the expanded and the original fixed parts in
  that one chain. `dF = F_P' - F_Pc = p0' - p0c` is the cost of the generic primitives that the
  hold-out added: a difference of two working modules that differ by those primitives and their probe
  code, and by no pruning. The `F_P` of the freeze tag was reduced with another map: it enters no
  formula of the hold-out. It is reported beside `F_Pc`, and their distance reads what the change of
  map moves. `m_x` and `w_x` come from the expanded chain, with `m_cut'` and `w_cut'`. The prediction
  is `m_x = rho_cut' x w_x`, with `rho_cut' = m_cut' / w_cut'` from the same chain; its error is
  reported.
- **Denominators.** The rules of 5.3 apply: the ratio of a command exists only if `w_x >= 1,500 B` and
  `m_x > 0`. A command without a ratio is not counted as a success: the owner names another one, or the
  condition below is not met.
- **Condition for generalizing.** All of the following hold. `dF` exists. Each `m_x / w_x` exists and is
  at most 0.50.
  `(m_x + m_y + max(dF, 0)) / (w_x + w_y)` is at most 0.35: every byte that the hold-out adds to the file
  is charged, to its command or to the pair. `F_P'` is at most 5,000 B, the pass band of Z4. The speed row
  of each command passes like V7. Otherwise program packs are adopted for no command beyond those
  measured, and the families stay Rust.
- **Allocations.** A family allocation is recomputed from `F_P'` and from the ratio of the pair with `dF`,
  never from `rho_cut` and `F_P` alone. The number of generic primitives added per command is reported
  (risk K3): a count that grows with each command means that the fixed part is not fixed.

## 7. Builder lots

### 7.1 Rules

- One PR per lot against `spike/sz-bc`; commits of at most 150 lines; the cap of the lot table.
- Charge every added or changed line, including scope, reports, cases, `*.bcs`, tools and tests.
  From revision 8 sum additions plus deletions by authored commit (`git show --numstat`). Include
  manual merge resolutions once. Exclude the BC-0 rebase, unchanged imports and ignored `tmp/`
  outputs. Keep the earlier reported counts and overruns beside this measure. No retroactive waiver.
- Before spending, append the owner's Q5 and Q7 choices, new caps and checkpoints to the track
  file (7.4). Pin the integration base, tool versions and command registry. A base change requires
  fresh calibration and new dependent measurements, including any fit and freeze.
- A lot that cannot fit its cap stops and reports; the conductor decides a split. The overrun is recorded as
  an authoring-cost reading.
- Gate of every lot: `make check` green on the default build, with `K0` byte-identical to the base; the
  gates named in the lot table; `make check-attribution ATTRIBUTION_RANGE=main..HEAD`.
- **Judges.** Before each first use, the conductor pins owner-reviewed judges on the spike branch.
  CI loads them by immutable commit, independently of the candidate (SZ 8.1). Pin KR and the
  thresholds in BC-2r. At BC-2c `sz-bc-size-judges` adds the corpus, expectations, adversarial
  inputs, generators, seeds, assertions, reducer and runner. BC-3 adds only timing judges and
  BC-3h adds the heap checks to form `sz-bc-judges`. If P is planned, include the exclusive-command
  analysis and common-map tools in the size judges before any replacement measurement. Verify
  preceding hashes at each addition and rerun earlier checks with the final judges. A change
  requires a new owner-reviewed tag and remeasurement of affected results. The only append-only
  exceptions are pins with causes (5.2) and failing fresh-seed scripts. Neither edits an existing case.
- **Fit tag.** The conductor sets `sz-bc-fit` when lot BC-6 closes, on the commit of the fit file (5.4).
- **Freeze tag.** The conductor sets `sz-bc-freeze` on `spike/sz-bc` under the conditions of 7.4, which
  depend on the tracks that are complete and not on a fixed list of lots. After it, no file of `sh2`
  changes. Every verdict quantity of the complete tracks is measured at that tag, the nine fit modules
  are compared with their fit-tag files (5.4), and the fresh-seed run starts after it. A repair of `sh2`
  needs a new freeze tag and a new measurement of every quantity.
- **Inherited work.** Review the original exit evidence before integration. Record each missing
  check and its successor from 7.2. A successor must pass that check before the input can count
  as complete for a freeze. A failed gate stays in the record (7.4).
- A lot report under `proto/bc/reports/` gives sizes, deviations from section 4 and answers to the points of
  section 9 that the lot meets.

### 7.2 Lot table

Keep the original work and the evidence of its cost. These are inputs, with **zero new lines**
allocated to repeating them. Import the reviewed commits once. Verify the common gates of 7.1
and the checks below on integration. Repairs belong to the named follow-up lots.

| Input | Revision 7 cap | Evidence to reuse | Integration check |
|---|---:|---|---|
| BC-0 | 300 | PR #158 through `0bd86bfc78`, including the BC0-EX1 record | default identity, feature tests, 120 ids, areas, tracks and thresholds |
| BC-1 | 900 | PR #156 (`177241438d`), already in the base | two identical current-VM runs including effects, generator, fixture, rejection and adversarial assertions |
| BC-2a | 600 | `1c6804eb32`, 593 lines | hand modules and exact work counts, together with the signed-immediate fix in BC-2b |
| BC-2b | 600 | `926e263f3b`, 684 reported (+84) | 14 tests including ID 64. The runner goes through BC-2f and the original corpus gate closes at BC-2c |
| BC-4a | 900 | split series `e825185700`, 1,583 reported in Rust (+683) | default identity and both feature suites. Integrate only after KA. The original independent work check closes at BC-4b |

The following caps cover **additional** work on those inputs. Each row needs its predecessors
merged with their exit checks passed. No dependent work starts across a stop. All size comparisons
use the same base and the protocol of section 5. Checkpoints are evaluated on valid results only.

| Lot | Starts after | Cap | Deliverable and exit check |
|---|---|---:|---|
| BC-2r | BC-0, BC-1, BC-2a, BC-2b and EX2 | 300 | Spike CI workflow, ratified thresholds and paired control. Pin the 40 eligible A hand cases. Check default identity, retention and both uncut files on them. KR |
| BC-2f | BC-2r | 450 | Fix the runner, function keys and closure diagnostics. Assert actual fuel, repeats, cumulative case IDs, distinct colliding names, a forced cut above 255 and the pin limits |
| BC-2c | BC-2f | 400 | Current VM only. Full 5.2 replay and closure, PT1–PT8, PT13, PT16, `K0u`, `K0r`, `C[A..D]`, optimized stub diagnostics and the 5.5 ledger. Test replacement modes on fixtures. KA |
| BC-4d | BC-2c, BC-4a | 450 | Prove the driver before expanding it. Through the facade select real `sh2`, run `echo`, suspend `cat` on a mount and resume. Prove PT10, PT11, PT15, PT20 and linked feature code |
| BC-4r | BC-4d | 600 | Bound preflight and long expansions, use configured limits and arena marks. Replay BC-0 rejections, 1 MiB word and 100,000 tokens at all fuels. Check overflow and zero non-command overrun |
| BC-4b | BC-4r | 750 | Complete 4.6, variable store and `grep`. Remove hard-coded commands. Check 4.5 including polls, epochs, suspension, counting-mode work, registry step table and Q12 |
| BC-5a | BC-4b | 650 | Close A gaps in 4.7 including mixed words, branches and runtime loops. Pass A and rejection tests, D4, 4.5 and feature rules. Measure `C[A]`, `N[A]`, `N*[A]`. KS |
| BC-5 | BC-5a | 600 | Close remaining A/B gaps N1–N13 within stage scope. Rerun A and B, eligible replays (PT13), D4, 4.5, feature rules and all six modules. Repeat KS and check B |
| BC-3 | BC-5 | 450 | Timing harness of 5.6 including equal conditions, slopes, controls and baseline table for `cur`, `base`, `ref`. Run V1 and V2 form F. KB |
| BC-3h | BC-3 | 500 | Paired sampler and block set of 5.7, all three controls on current VM, no change without `sh2-mem`. Close judges tag |
| BC-6a | BC-3 | 750 | C redirections, here-documents and nested evaluation. Check suspension and effects with A/B unchanged |
| BC-6 | BC-6a, BC-3h | 750 | Remaining C grammar of 3.2. Pass C, freeze the nine fit modules and parameters. KC |
| BC-7 | BC-6 | 1,200 | D only under `sh2-d`. Pass D, compare all nine hashes and report hold-out status, `e_D` when defined, and `SAVE_D` |
| BC-8a | BC-6, if P selected | 950 | Under `sh2-p`, assembler, image, shared machinery and probe. Check every shared opcode, absence of dedicated opcodes and P0 cases. Two builds cannot establish `F_P` |
| BC-8b | BC-8a | 900 | `wc`, `cut`, confirm exclusive `A_x` by call graph and run all six builds on one map. Pass P, probe and `KCOUNT` checks of 4.8, verify `A_prog` and the 5.3 identity |
| BC-10 | freeze (7.4) | 400 | Three CI jobs, fresh seed, adversarial set, rules, all gates and rows for complete tracks, records for all others |

Run BC-3h and BC-6a in parallel on disjoint sampler and grammar paths. Give cheap builders
the corpus inventory, reducer fixtures and CI table checks within the active lots. Keep one
integrator for the driver. Schedule P after D is measured or the interpreter stops on C. It
depends on C alone. BC-8c and BC-9 move to optional studies after DP-BC (5.5), outside these caps.

The ceilings from this point are 1,150 lines through KA, 3,600 through A, 4,650 through KB,
6,650 through C and 7,850 through D. Including BC-10, the interpreter alone costs up to 8,250
additional lines. P adds 1,850 for a maximum of 10,100. Release each stage only after its checks.
The existing lot reports remain part of the cost record (7.1).

**Sizing of the raised caps.** Revision 8 raises BC-6 (with BC-6a) from 1,000 to 1,500 lines, BC-7
from 800 to 1,200 and BC-8a/b from 1,400 to 1,850. The only measured cost ratio on this track is
the spike record above: BC-2b used 684 lines for a 600 cap (1.14x) and BC-4a used 1,583 for a 900
cap (1.76x). The raised caps apply about 1.3x to 1.5x to the revision 7 estimates, between those two
readings, because C, D and P repeat the A grammar pattern of BC-4a in smaller steps. They are
ceilings, not allocations: KB, KC and the per-lot exit checks still stop a track that overruns.

**Measured status (14/12).** BC-2r ran on the spike branch `spike/sz-bc2r` (`7044f114`, not
merged): `gzip(K0u)` 562,327 B, `gzip(K0r)` 568,708 B, paired cost 6,381 B against a 1 % allowance
of 5,623.67 B. **KR fails**, so both tracks hold until the control is repaired (7.3).

### 7.3 Checkpoints: preliminary stops

| Id | When | Stop if | Tracks stopped | Cumulative new cap |
|---|---|---|---|---:|
| KR | BC-2r | paired cost above 1 % of `K0` (5.3) | both, repair the control first | 300 |
| KA | BC-2c | KR fails on its repeat reading (5.3), any increment below 6,000 B, `c_full <= c_D` or coverage below 20 % (5.3) | both | 1,150 |
| KS | BC-5a | `G_A < 0` or `n_A >= c_full - 171,000` | both | 3,600 |
| KS repeat | BC-5 | A trips KS again, `n_B > c_B`, `n_B <= n_A` or `U_B <= 171,000 B` | both | 4,200 |
| KB | BC-3 | V1 or V2 form F ratio above 1.30 | both | 4,650 |
| KC | BC-6 | `n_C <= n_B` or `U_C < 171,000 B` on the frozen fit | interpreter | 6,650 |

- **Why KS and KC.** Z2 requires `G_A >= 0` for a pass. A usable projection requires positive slopes,
  so `CORE_pess >= CORE_proj > n_B > n_A` when the fit inputs persist. Reaching the Z1 pass band
  requires `CORE_pess <= c_full - 171,000`. These spending checks assume unchanged inputs. Remeasure
  all earlier stages together at each step. No monotonicity of gzip under later edits is assumed.
- **Upper bounds on the saving in 5.4.** Use the calibrated current-VM sizes through `c_D`.
  At C, `U_C = c_full - n_D_pred - max(s_AB, s_BC) x (c_full - c_D)`. The D term in `CORE_pess`
  is at least `n_D_pred` and the tail slope at least the larger fitted slope. Thus
  `SAVE_pess <= U_C <= SAVE_proj` for a usable projection. Equality at 171,000 can proceed.
  At B, `U_B = c_full - n_A - (n_B - n_A) x (c_D - c_A) / (c_C - c_A) - s_AB x (c_full - c_D)`.
  A positive B–C slope requires `n_C > n_B`, so substituting `n_B` for `n_C` in the prediction
  strictly understates that term. Hence `SAVE_pess < U_B` and equality stops at B.
  Compare without rounding. These are bounds on the formula with fixed inputs, never on the
  size of future code. Neither calculation uses a stub or the D implementation.
- **A stop is per track.** Before C there is no loop for P. After KC, P can proceed on C alone.
  Retire KD and KP. Once D or P is built, take the complete track through BC-10, including weak
  readings, to obtain the section 6 verdict. In particular `SAVE_D` cannot decide Z1.
- **Invalid evidence.** A missing control, failed check or missing measurement blocks dependent
  work until repaired within cap. Record the cause and apply 6.1 and 7.4. Never infer a row failure.
- **Same protocol as the verdict.** A timed condition uses the median of three CI jobs (5.6).
  A size condition uses measured modules (5.1), with the uncut controls only for KR (5.3).
- **A stop is not a verdict.** At a checkpoint the validity gates of 6.1 are not complete. The conductor
  publishes the rows measured so far, marked `preliminary`, and the track is `stopped`.
- **A stopped track stays `stopped`.** The rule of 6.4 is never applied to an incomplete set of stages:
  for the interpreter track, EV2 needs stages A to D, and rows Z1, Z2 and V2 need stage D; for the
  program track, every gate and row needs stage P. Completing the gates on the stages that exist does
  not turn a stop into a verdict. A track that is `stopped` does not block the verdict of the other.
- **Owner choice.** (a) Continue: only an owner decision restarts a stopped track. (b) Leave the track
  `stopped`, which is not a `no-go`. (c) Ratify a separate verdict contract, in writing and before any
  further measurement: the stages it covers, the gates and rows that apply to them, their thresholds and
  the wording of its outcomes. A result under such a contract carries the name of the contract. It is not
  a verdict of section 6.

### 7.4 Finalization per track

The freeze tag and BC-10 require the merged lots of each complete track and a disposition for every
remaining unmerged lot. Record the move of BC-8c and BC-9 out of this experiment as two skips.

- **Track file.** `proto/bc/reports/tracks.md`, committed by lot BC-0 and append-only afterwards. Its
  first entry preserves the original plan. An owner-approved revision 8 entry names the active tracks
  (Q5, Q7) and superseded stops. The interpreter is always planned. An omitted program track is
  `not run`. Under Q5 (c) or (d) record a stop for every active track at KB or KA respectively,
  even if the readings pass. Extension requires an owner restart with an explicit budget.
- **Stop record.** One entry per stop: the checkpoint, the tracks stopped, the condition with its
  measured values, their CI runs and the commit, and the lots omitted or halted. The owner choice of 7.3
  is appended when it is made. A decision to continue names the record and the tracks that it restarts;
  those tracks are in progress again. The owner can also stop a track outside a checkpoint, for instance
  on a lot over its cap (7.1): the record then names that decision in place of a checkpoint.
- **Skip record (`skipped`).** One entry per lot that never starts because of the plan or a stop record.
  It names the lot, the cause, the omitted feature code, and the gates and rows left unmeasured.
- **Abandonment record (`abandoned`).** One entry per started, unmerged lot whose work ends under an
  owner decision to leave its track `stopped`. It names the lot, the stop record and owner decision, and
  the unmerged commit if one exists. If the lot failed its exit gate, the entry preserves the failed gate,
  its observed results and the evidence (CI runs and commit, or the lot report for a non-CI gate). If the
  gate was never evaluated, the entry records that status. The disposition leaves the gate result intact
  and is eligible for the freeze only when no complete track depends on the lot, directly or transitively.
- **Reopening a lot.** When the owner restarts a track, the conductor appends a reopening entry for
  each `skipped` or `abandoned` lot that the track still needs. From that point the earlier disposition
  remains in the history and no longer counts for a freeze. The lot must pass its exit gate before merge.
- **Who writes.** The conductor, in a PR against `spike/sz-bc` that changes the track file only. No
  builder lane writes an entry, and the entries count against no cap.

| State of a track | Condition |
|---|---|
| `not run` | the plan leaves it out |
| `stopped` | a stop record names it, and no later owner decision restarts it |
| `complete` | neither of the above, and its closing lots are merged with their exit gates passed |
| in progress | otherwise |

| Track | Stages | Closing lots | Stopped by |
|---|---|---|---|
| interpreter | A to D | BC-7 | KR, KA, KS, KB, KC |
| programs | P on C | BC-6 and BC-8b | KR, KA, KS, KB |

Both tracks require all shared lots through BC-6. P also requires BC-8a and BC-8b. A restart
of P alone must still complete the shared lots and all inherited checks of 7.2.

- **Freeze tag.** The conductor sets `sz-bc-freeze` when the three conditions hold:
  1. every track of the plan is `complete` or `stopped`, and at least one is `complete`;
  2. every complete track has passed its exit checks, including all transitive dependencies and
     the checks transferred from inherited work;
  3. each unmerged pre-freeze lot has an active `skipped` or `abandoned` disposition and no
     complete track depends on it.

| Interpreter | Programs | Cause | Dispositions of unmerged lots | Merged before the tag |
|---|---|---|---|---|
| `complete` | `complete` | both reached | only the two optional skips above | BC-7, BC-8b |
| `complete` | `not run` | Q5 (b) or Q7 (b) | also skip BC-8a and BC-8b | BC-7 |
| `complete` | `stopped` | owner stops P after BC-8b fails | preserve BC-8b as `abandoned` | BC-7, BC-8a |
| `stopped` | `complete` | KC or P alone restarted before D | skip unstarted BC-7 | BC-6, BC-8b |
| `stopped` | `complete` | owner stops interpreter after BC-7 fails | preserve BC-7 as `abandoned` | BC-6, BC-8b |
| `stopped` | `stopped` or `not run` | no complete track, including Q5 (c) or (d) | record all omissions and abandoned lots | no freeze tag |

- **What the tag measures.** The gates of 6.1 and the rows of 6.2 and 6.3 of each complete track, and no
  verdict quantity of another track. The fresh-seed set draws its scripts for the complete tracks only
  (3.7). The comparison of the nine fit modules conditions the hold-out, so the interpreter track alone
  (5.4). With the interpreter track `stopped` it is still run and reported: it tells whether a later
  restart of that track keeps its hold-out.
- **Programs without the interpreter track.** The builds of the program track, `K[C]`, `K[P]` and the
  chain of 4.8, enable neither `sh2-d` nor any code of lot BC-7. The track carries the stage A to C
  gates itself (6.1). Its verdict is a verdict on `cut` and `wc` over the stage C loop, and states
  nothing on the core (6.4).
- **Lot BC-10** starts at the freeze tag. It applies 6.4 to each complete track. For every other track
  the verdict table gives the state, the record and the rows measured before the stop, marked
  `preliminary` (7.3). It computes no verdict row for such a track.
- **No complete track.** No freeze tag is set and lot BC-10 does not run. The conductor publishes the
  preliminary rows and the track file. The experiment has no verdict of section 6, and the owner chooses
  as in 7.3.
- **Restart after the tag.** A track that the owner restarts after the freeze tag adds code to `sh2`. A
  new freeze tag is set under the same three conditions, and every quantity of every complete track is
  measured again at it.

## 8. Isolation and allowed paths

```
BRANCH.md
kernel/Cargo.toml                    the [features] table only (exception EX1)
kernel/src/fiber/sh2.rs              interpreter, compiled only under the feature
kernel/src/fiber/sh2/**              its modules, the image block and the *.bcs sources
kernel/src/fiber.rs                  selector and driver hook, under cfg(feature = "sh2"); the budget
                                     registration of 5.7, under cfg(feature = "sh2-mem")
kernel/src/fiber/syntax.rs           the visibility change already recorded as BR78-EX1
kernel/src/mem/ceiling.rs            the sampler of 5.7, under cfg(feature = "sh2-mem")
kernel/src/mem/budget.rs             the sampler call after a budget update, under cfg(feature = "sh2-mem")
proto/bc/corpus/**                   cases, generator, fixtures, replay list
proto/bc/tools/**   proto/bc/test/** Node tools (reducer, harness, assembler) and node:test suites
proto/bc/reports/**                  lot reports, thresholds file, track file, fit file, verdict
.github/workflows/sz-bc.yml          lot BC-2r onward, only under exception EX2 (question Q2)
```

- **The default build is the proof of isolation.** Every kernel change is under `cfg(feature = "sh2")` or
  `cfg(feature = "sh2-mem")`, or is the `[features]` table. `K0` is compared with the base build in every lot.
- **Read-only use of repository code.** The tools may import `tools/wasm-sections.mjs`,
  `tools/size-gate.mjs`, `tools/lib.mjs`, `bench/fetch-engines.mjs`, `bench/speed-gate.mjs` and the facade
  under `host/`. They do not modify them. The reference is installed only by `installReference`, which
  refuses to run outside CI.
- **Everything else is read-only**, including `kernel/src/cmd/**`, `host/**`, `wit/**`, `tools/**`,
  `bench/**`, `test/**`, `types/**`, `size-budget.json`, `Makefile`, the root manifests and the existing
  workflows.
- **Exception EX1.** `kernel/Cargo.toml` is a manifest. The builder declares the `[features]` addition:
  reason, compile `sh2` without changing the default build; impact, none on `default = []`; rollback,
  remove the added lines.
- **Exception EX2.** `.github/workflows/**` is an owner-protected path (SZ 8.1, OD13). One new workflow
  supplies evidence only for pull requests into `spike/sz-bc` and for its draft PR. Use three jobs
  for timed checkpoints and the freeze verdict. The workflow disappears with the unmerged branch.
  Without owner approval the experiment stops before BC-2r.
- **Optional BC-9** uses a separate branch, `spike/sz-bc-b1`, a merge of the two spikes, under the scope of
  the B1 branch file. Nothing of B1 enters `spike/sz-bc`.
- **Not shipped.** `package.json` `files` is unchanged, so nothing under `proto/` can reach the tarball.

## 9. Points the builder must confirm and report

| Id | Point | Fallback if it does not hold |
|---|---|---|
| PT1 | The instrumented named core loads through the facade's internal kernel option | instrument a core built with `--no-wasm-opt` and map names by function index from the named build |
| PT2 | Node in CI accepts a module with a second memory for the coverage map | counters in appended mutable globals, read through one export added to the instrumented module only |
| PT3 | With the fixture mounted, file operations reach the host as requests with either interpreter | report the operations served in-kernel and keep them out of the timed rows |
| PT4 | The shipped `wasm-opt` arguments and the `wasm-tools validate` feature list accept reduced and stubbed modules | report the flag that differs; no other flag set is used for a gated number |
| PT5 | With the feature off, the core is byte-identical to the base: `cfg` leaves no trace | stop and report; the experiment has no isolation without it |
| PT6 | Two CI builds of `K0`, `K` and the reduced modules are byte-identical | report the differing section; gate EV1 fails until the cause is removed, and no size stands in for the two |
| PT7 | The twin optimized with names kept shows the same functions of `R` in every module of a comparison | list the functions that differ; the comparison is invalid (EV3) until the construct is repaired |
| PT8 | Before optimization, the body bytes kept by the block-level reduction are a subset of those kept when every function whose entry ran is kept whole. This is an inclusion of bytes, counted raw; the gzip sizes of the two are reported and no order between them is assumed | a block-level byte outside the function-level set is a tool defect: fix before KA |
| PT9 | `spike/sz-c0` rebases on `main` with conflicts confined to `fiber.rs` and `fiber/syntax.rs` | report the conflicts; the rebase stays uncounted only if `sh2.rs` is unchanged by it |
| PT10 | Today's commands can be driven through `CommandSpec::start` and `CmdFrame::resume` with no interpreter type in the interface | List the types that leak and stop at the first affected lot, BC-4d or BC-4b |
| PT11 | The reserved environment entry selects the interpreter with no ABI change | a first-line directive `#!sh2`, consumed by the fiber in feature builds |
| PT12 | The bisection of 5.7 is monotonic, an exec that succeeds at a limit succeeds at every larger one, and its result equals the sampled `B` | report the scripts for which it does not hold; they have no heap row (5.7) |
| PT14 | The final tree of the in-kernel VFS can be read after an exec through `vfs.op` (`all-paths`, `read-file`) from the harness | each file case names the paths to observe, read back by a second exec of `cat` with the current VM selected |
| PT15 | A reserved entry of the result environment carries the tick readings with no ABI change | a trace event of the feature build; the tick tests then run with tracing on |
| PT16 | binaryen 132 keeps every function referenced by an element segment of an exported table | one export per function of `R`, under generated names; the cost is reported by the control of 5.3 |
| PT17 | On a fresh instance, `usage()` gives `high-water` and `used` that cover every allocation of the exec | wrap the allocator entry points with the instrumenter of 5.2 and count live bytes in the instrumented module |
| PT18 | In `K[M]`, `usage()` arms the sampler and a reserved entry of the result environment carries its readings, with no ABI change; the top-level budget of the exec can be registered from `fiber.rs` | arm the sampler at the first allocation after `usage()` returns; carry the readings in a trace event of the feature build |
| PT19 | A stage build is byte-identical at the fit tag and at the freeze tag when only code under `sh2-d` or `sh2-p` was added in between | none: the hold-out is void (5.4). The lot reports the first section that differs, as a diagnostic for the owner decision on a new hold-out |
| PT21 | In `K[M]` the sampler keeps the set of the blocks allocated since arming in memory that the counter `a` does not see, and `Budget::charge` and `Budget::release` call the sampler | keep the set and the two calls in the instrumented module of 5.2, as in the fallback of PT17; a script whose identity `da = x - p` fails has no heap row |
| PT20 | With `sh2` selected, implement the free yield test of 4.5 in `fiber.rs` alone, including full observability buffers | Stop in BC-4d if this requires a command change. Record the call path for Q12 |
| PT13 | Each of the 120 replay ids lies inside stage B | List each later id and require it at its first eligible stage. Replace any outside D with justification before the size judges are pinned |

## 10. Risks

| Id | Risk | Tag | Control |
|---|---|---|---|
| K1 | Extrapolation from four stages to the whole language | U | hold-out stage D on fit modules that stay byte-identical; four projection states of 5.4; a `fail` of Z1 only on a `confirmed` projection, a `pass` only on the pessimistic reading; `SAVE_D` kept out of the rows |
| K2 | A defect in the reducer gives a wrong baseline | U | bounded closure rule with a named cause per pinned leader, else `invalid` (5.2); hand-built module tests of BC-2a and BC-2b; retention check PT7; inclusion check PT8 |
| K3 | Kernel proliferation: programs need a dedicated primitive per command | U | admission rule of 4.8; `cut` restricted to generic primitives; primitive inventory in the report; `dF` charged in the hold-out of 6.5, against a control reduced with the same map |
| K4 | `awk`, `sed`, `jq` are interpreters; as programs they would be interpreted twice | U | out of the program track; kept as Rust engines at their allocations (6.2) |
| K5 | The target depends on reductions outside the interpreter that this lot does not measure | E | measured reading of 5.5; no credit for them in any row |
| K6 | A full rewrite must pass every parity corpus again; its cost is not measured here | unknown | replay classification of 3.7 per stage; a `go` opens a plan lot (2.7) |
| K7 | A first-party program language needs an assembler, diagnostics and review skills | E | lines of `*.bcs` against today's Rust lines in the report |
| K8 | The interpreter is a new attack surface | U | checked operands, fail closed, adversarial set (4.9) |
| K9 | The work unit changes, so the limit profiles of EVOL Annex B need new values | E | not compared (3.5); listed as a rewrite task |
| K10 | Arena lifetime: long loops or many functions hold more live memory than today | U | marks of 4.3; rows MEM1 to MEM3 |
| K11 | CI timing noise on shared runners | M (known) | rounds, valid-slope rule, controls, three jobs (5.6) |
| K12 | Gzip is not additive: a delta depends on the code around it | E | every quantity is a difference of two working modules with the same retained functions; no floor, no stub, no proportional rule; denominators bounded below; stability rule of 5.4; second reading with `N*[n]` |
| K13 | Bytes duplicated between an eager image and a lazy pack | U | pack probe of BC-8c; otherwise `unproven` (5.5) |
| K14 | Compilation escapes the budgets, an effect precedes its test, or a quantum is charged twice | U | resumable compilation (4.4); quanta, reservation before each quantum and test before effect (4.5); the tick bound and the independent work bound, command polls included |
| K15 | `sh2` and its corpus come from the same lanes: the corpus may fit the code | U | fresh-seed set; committed parity cases as replay; hold-out stage fixed before the code |
| K16 | A fresh-seed defect forces remeasurement | U | Zero unexplained mismatches (6.1), at most two repair cycles before owner review, G in every applicable lot from BC-5a |
| K17 | One module for `sh2` and `cur` hides a cost that only a separate module shows | E | `new-only` and `new-only*` against `cur-only` for M1, M2 and M5; `cur-only / base` reported as the effect of pruning |
| K18 | The spike grows into the rewrite without a decision | — | caps and checkpoints of section 7; question Q8 |
| K19 | Threshold Z1 rests on an estimate of today's interpreter in the file (212,600 B) | E | KA sets it against the stub reading before any size of `sh2` exists; the owner re-ratifies beyond 15 % |
| K20 | The explicit-stack front end overran the cap while key checks remained open | L | Record the original cost, separate BC-4d, BC-4r and BC-4b, report opcode and frame counts and charge the full machine at KS |
| K21 | `cut` and `wc` do not represent the plain-command families | U | `go` of the program track limited to the two commands (6.4); hold-out of 6.5 before any allocation changes |
| K22 | Retention or pruning distorts the comparison | U | Paired KR control, PT7 and PT8 at KA, second reading with `N*[n]`, collision checks in BC-2f |
| K23 | A repair of A to C after the fit tag voids the hold-out and leaves Z1 `open` | U | G and the adversarial set from BC-5a, additive D and P features, new hold-out by owner decision (5.4) |
| K24 | A Rust command works for a whole step before the slice end or the work limit is tested, its step has no constant bound, or it works on after a positive yield check | M (read, `cut`) | composite bound, yield discipline and step table of 4.5; work limit tested per charge, never per poll; identical with the current VM; owner ruling Q12; routines of stage P have no such step |
| K26 | A heap gap escapes the sampler: it opens at a budget update, or a release of earlier memory hides it in the net growth | U | a sample after every update of either counter; block set with `x` and `p`; identity `da = x - p` as a control (5.7) |
| K25 | The probe routine and the retained machinery raise `F_P` above what two commands need | E | by design: `F_P` prices the whole shared machinery; the probe's image bytes are reported |
| K27 | A lot is left out to avoid its gate, or the verdict of one track is read as a verdict on the other | — | conductor records every skip and every owner-authorized abandonment with its gate result; the freeze checks dependencies of complete tracks (7.4); a `stopped` track has no verdict (6.4, 7.3) |

## 11. Open questions and amendments

### 11.1 Questions for the owner

| Id | Question | Options | Recommendation |
|---|---|---|---|
| Q1 | Retain section 6 and adopt the paired KR control and stops in 7.3? | (a) Yes, with a new review if the KA stub differs from 212,600 B by over 15 %. (b) Revise before measurement | (a) |
| Q2 | Authorize the spike workflow under EX2? | (a) Yes, from BC-2r. (b) Stop before KR | (a) keeps SZ 8.1 intact |
| Q3 | If KA fails, change stages or stop? | (a) Define new stages and judges, then recalibrate. (b) Stop | (b) unless a missing denominator has an identified remedy |
| Q4 | Pipeline model of a rewrite | (a) sequential buffered stages as today; (b) concurrent stages with back-pressure | (a): today's model, and no scheduler in the loop |
| Q5 | Additional budget, released by checkpoint (7.2) | (a) Both tracks up to 10,100 lines. (b) Interpreter only up to 8,250. (c) Stop at KB after at most 4,650. (d) Stop at KA after at most 1,150. The last two give preliminary results only | (d) with 300 to KR, then consider (b) if calibration passes |
| Q6 | Relation to G-C0 and G-B1 | (a) this lot replaces the open criteria of G-C0, and G-B1 continues in PR #93; (b) G-C0 is judged first on the SZ 6.4 formula | (a): the SZ 6.4 basis is a function list |
| Q7 | Keep P in the plan? | (a) Run on C under Q5 (a). (b) Record `not run` with skips for BC-8a and BC-8b. Keep Rust families pending new evidence | (b) for the shortest interpreter verdict |
| Q8 | After a `go` | (a) `spike/sz-bc` seeds the SZ slices C1 to C6 under a new plan; (b) rewrite from the findings, spike discarded | decide at DP-BC |
| Q9 | Parity development during the study | (a) Continue on main. (b) Pause until DP-BC | (a) with an isolated base and a separate parity ledger (5.5) |
| Q10 | PR #95 | (a) keep it as the record of stage B and correct the units of its body; (b) close it in favour of `spike/sz-bc` | (a) |
| Q11 | Program hold-out of 6.5, after a `go` of the program track | (a) open `SZ-BC-PH` with two commands chosen by the owner; (b) keep the families in Rust and adopt programs for no further command | decide at DP-BC |
| Q12 | Accept one Rust command step of native work beyond a slice (4.5)? | (a) Review the BC-4b step table and rule explicitly on any misses. (b) Require a constant bound on main and recalibrate | (a) for the study only. No exception to `maxWorkUnits` or the 16-tick quantum |

### 11.2 Amendments to SZ, applied only by an owner decision at DP-BC

- **SZ 6.4.** The exit criteria of G-C0 become the interpreter-track rows of section 6. The function-list
  basis (`W_A`, `W_B`, `F`) is replaced by the whole-module quantities of 5.3 and the hold-out of 5.4.
- **SZ 6.3.** The front end keeps no state on the native stack (4.4). The work limit is reserved before
  each quantum and tested at each command charge, never at a poll boundary. The slice bound of a `run`
  is `16 x fuel` ticks plus one command step (4.5).
- **SZ 3.2, P2.** "Measured by" becomes this lot. The trigger is a `fail` or an `open` state of Z1.
- **SZ 4.6.** After a `go` on the program track, the row "Commands in a bytecode DSL" moves from rejected to
  measured for `cut` and `wc`, with the measured speed. Not while the interpreter track is `stopped`
  (6.4).
- **SZ 4.2, 2.3.** Only after the hold-out of 6.5 meets its condition: a plain-command family becomes a
  program pack, and the allocations are recomputed from the measured ratios and `F_P`.
- **SZ 8.3.** The M3b, M4 and M5 workloads and the slope rows L1 to L4 move to `bench/`.
- **SZ 8.4.** DP1 takes the verdict table of this lot in place of G-C0.
- **EVOL Annex B.** Limit profiles are recalibrated for the new work unit (K9).

Nothing above is applied by this lot.
