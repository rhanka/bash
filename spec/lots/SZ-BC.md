# Lot SZ-BC — Feasibility test of the bytecode core, built on spike C0 (`sh2`)

Lot spec for a measured experiment, not for a shipped feature. Revision 2: it answers the blocking findings
of the first review of PR #142 and rebuilds the experiment on the two spikes that already exist, C0 (PR #95,
`sh2`) and B1 (PR #93, Rust families). Authorities: `rules/MASTER.md`; `spec/lots/SZ.md` ("SZ": budget tree
of section 2, interpreter paths of section 6, gates of section 8, spikes of 6.4 and 9.2);
`spec/SPEC_EVOL_BASH_SANDBOX.md` ("EVOL": D4, D7, D20, D21, D22, Annex H); the size map of lane
`perf/sz-map` ("SZ-MAP", measured 2026-12-10 at `b284057ffe32`); the branch files and lane reports of
`spike/sz-c0` (read at `0ffed7a6b4`) and `spike/sz-b1` (read at `91329a8b3c`). Where this document and SZ
differ, section 11.2 lists the amendment. Nothing in SZ is amended before the owner decides on the verdict.

- **Owner decision (10/12, 20:20).** The size target stays: `P_total` <= 176,000 B gzip (0.5x of just-bash
  3.6.0 at 353,000 B) and `P_cold` <= 87,500 B. A feasibility test runs before any decision to rewrite the
  core as a small Rust substrate that executes compact bytecode and tables for shell semantics and builtins.
- **What revision 2 changes.** No new prototype crate: the experiment extends `kernel/src/fiber/sh2.rs` and
  measures what PR #95 left open. Every size in a threshold is a gzip file size or a difference of two file
  sizes. The verdict is given per track (interpreter, programs), with mutually exclusive outcomes.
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

| Quantity | Value | Tag and source |
|---|---:|---|
| Shipped core wasm, gzip-9 | 399,392 B | M, SZ-MAP headline |
| JS browser graph (eager 22,334 + lazy 9,510) | 31,844 B | M, SZ-MAP |
| Family allocations / reserve | 74,500 B / 5,000 B | `size-budget.json` |
| Projected gate total today | 510,736 B | M plus the caps above, SZ-MAP |
| Growth of the approved parity work (about 25 commands) | about +65,000 B | E, conductor |
| Projected gate total at parity, current architecture | 575,736 B | E, sum of the rows above |
| Target `P_total` / `P_cold` | 176,000 B / 87,500 B | owner |
| `fiber/**` plus `fiber.rs`, named code bodies | 525,692 B raw, 49.4 % of code | M, SZ-MAP |
| Same, gzip-equivalent at the shipped ratio 0.4045 | about 212,600 B | E |
| Budget of the new interpreter (SZ 2.2, SZ P2) | 101,000 B raw = 41,410 B gzip at 0.41 | allocation |
| Budget of the rest of the core (SZ 2.2) | 59,000 B raw = 24,190 B gzip at 0.41 | allocation |

The interpreter is the largest single term: about 212,600 B gzip-equivalent against a budget of 41,410 B.
No lever outside the interpreter closes that distance (SZ 5.6: about 245 KB gzip of core without interpreter
work, E).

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
| `P_total` with the pilots | 446,839 B = monolith 419,705 + families 27,134 | L; the regex engine is present twice, in `re` and in the core |
| Call cost, M4 `grep -c`, split against monolith | one sample: 0.221 ms against 0.209 ms | L, info only |
| M2 with families, M1c, RSS, browser | not measured | — |
| Second Rust target `wasm32-unknown-unknown` | required by the link | L (OD2) |

B1 shows that the link works and that a module costs a few hundred bytes. It does not reduce the total by
itself: the families contain today's code, and the 27,134 B above are a second copy of the regex engine.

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
  budget of 41,410 B gzip.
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

### 3.2 Grammar (complete for S1 and S2; S0 uses the rows marked S0)

```
script     = [ list ] EOF                                       S0
list       = and_or { sep and_or } [ sep ]                      S0 (and_or reduced to one simple command)
sep        = ";" | NEWLINE { NEWLINE }                          S0
and_or     = pipeline { ( "&&" | "||" ) { NEWLINE } pipeline }
pipeline   = command { "|" { NEWLINE } command }
command    = simple | for_clause
simple     = assignment { assignment } [ word { word } ]  |  word { word }       S0 (words only)
for_clause = "for" NAME "in" { word } sep "do" list "done"
assignment = NAME "=" [ word ]            recognised only before the command word
word       = part { part }
part       = literal                      S0
           | "'" chars "'"  |  "\" char  |  '"' { dq_char | "\" char | param } '"'
           | param
param      = "$" NAME | "${" NAME "}" | "${" NAME ":-" word "}" | "$?"
NAME       = [A-Za-z_][A-Za-z0-9_]*
```

A `#` at the start of a word begins a comment that ends at the newline (S0). A backslash followed by a
newline is a line continuation. `for`, `in`, `do` and `done` are reserved only in command position.

### 3.3 Expansion subset (S1)

- Parameter forms of 3.2 only. An unset name expands to the empty string. `$?` is the last exit status.
- `${NAME:-word}` expands `word` only when `NAME` is unset or empty.
- Quote removal. Inside double quotes there is no field splitting and an empty result is kept as one field.
- An unquoted expansion is split on the default `IFS` (space, tab, newline); empty fields are removed.
- No tilde, brace, pathname, arithmetic or command substitution. The right-hand side of an assignment is not
  split.

### 3.4 Execution semantics (S1)

- **Simple command.** Words are expanded left to right. With no command word, the assignments change the
  shell variables. With a command word, the assignments are visible to that command only. Lookup is by name
  in the builtin table; an unknown name prints today's "command not found" text and returns 127.
- **Lists.** `&&` and `||` short-circuit on the exit status, left to right, with equal precedence.
- **Pipelines.** The model of 2.3: a stage runs to completion with its standard output bound to a buffer,
  and the next stage reads that buffer as standard input. Variable changes made in a stage of a pipeline
  with two or more stages do not persist. The status of a pipeline is the status of its last stage.
- **`for`.** The word list is expanded once. The variable keeps its last value after the loop. The status
  is the status of the last command run in the body, or 0 when the list is empty.

### 3.5 Builtins

Each surface below is the surface of today's core, restricted to what the corpus of 3.8 exercises. The
builder freezes the exact option lists and message texts in the branch file of lot BC-0, from today's
outputs.

| Builtin | Stage | Surface in the slice |
|---|---|---|
| `echo` | S0 | operands joined by one space, newline at the end; `-n` (S1) |
| `wc` | S2 | flags `-l`, `-w`, `-c`, `-m`, alone or combined; no operand reads standard input; file operands; a `total` line for two or more operands; column width as today; a missing file prints an error and the status is 1 |
| `ls` | S2 | no option; zero or one path operand; a directory lists its names, sorted, one per line; a file prints its name; a missing path prints an error and the status is 2 |

`wc` is the streaming builtin: it reads its whole input, so its cost per line is measurable. `ls` is the
filesystem builtin: it issues `stat` and `read-dir` and formats the reply.

### 3.6 Limits (S1)

The prototype enforces `maxLoopIterations`, `maxCommandCount`, `maxOutputSize` and `maxStringLength` with
the observable result of today's core: exit status 126, a limit status and the limit name. It also bounds one
`run` slice by fuel and the whole exec by a work cap (4.6). The exact point at which the work cap fires is
not compared with today's core; the unit differs by design (risk K9).

### 3.7 Out of the slice: fail closed

Any other syntax or option ends the exec with status 2 and the fixed message `bc: unsupported`. This covers
redirections, `&`, subshells and groups, every other reserved word in command position, functions,
here-documents, command and arithmetic substitution, backquotes, unquoted `*`, `?`, `[`, `{` and a leading
`~`, positional and other special parameters, other parameter operators, an assignment to `IFS`, `echo -e`
and `echo -E`. The prototype never guesses a behaviour outside the slice. The corpus contains no such input
except in the adversarial set of lot BC-6.

### 3.8 The corpus is the definition of "the same features"

The slice is defined in executable form. Both sides run the same scripts and must give the same results.

- **Cases.** A case is a script, optional standard input, an optional filesystem fixture and optional limit
  overrides. The result is standard output, standard error, exit status and limit name.
- **Hand-written set C.** At least 20 cases for S0, 60 more for S1 and 40 more for S2. At least 15 % are
  error cases: unknown command, missing file, invalid option, each of the four limits.
- **Generated set G.** 2,000 scripts from a seeded generator over the grammar of 3.2 and the builtin
  surfaces of 3.5, split by stage in the proportions of C. The generator and its seed are committed; the
  scripts are not.
- **Expected results.** Today's shipped core at the base commit of the spike, through the public facade.
  Today's core is the comparison baseline here; just-bash stays the parity authority for the product.
- **Filesystem.** Every case runs with its working directory on a host mount backed by one first-party
  in-memory JS object, so each file operation of `wc` and `ls` reaches the host as a request on both sides
  (confirmation point P3). The prototype has no file store of its own.
- **Stage corpora.** `C0`, `C1` and `C2` are cumulative: `C1` contains `C0`, and `C2` contains `C1`. The
  same holds for `G0`, `G1` and `G2`.

## 4. Architecture to prototype

### 4.1 Principles

1. **One interpreter.** A single dispatch loop executes every program: the script compiler, the shell
   semantics, the builtins and the compiled user script. It is the only resumable code (SZ R6).
2. **Programs are data.** Programs are assembled at build time into one image, embedded as read-only bytes.
   Adding behaviour adds image bytes; it adds Rust only when a new primitive is needed.
3. **No per-byte interpretation.** Bytecode iterates over tokens, words, records and chunks. Loops over
   bytes (scanning, splitting, counting, copying, comparing) are Rust primitives driven by small tables.
4. **No continuation in Rust.** Between two instructions the native stack is empty and every piece of state
   is in the machine. Suspension is "keep the program counter and return" (4.5).
5. **Accounting in the substrate.** Fuel, work, memory, output and loop charges are taken by primitives.
   A program cannot skip a charge (4.6).
6. **Fail closed.** Every operand is checked when used. A malformed instruction is a kernel error, never
   undefined behaviour (4.9).

### 4.2 Machine state

| Part | Content | Notes |
|---|---|---|
| Frame stack | records of code id, program counter, slot base | fixed cap, sized so that the compiler's depth cap (4.7) is always reached first; overflow is a kernel error |
| Slot stack | typed values: `nil`, 64-bit integer, byte string (arena span), list (handle) | a frame addresses at most 32 slots |
| Arena | bump region for strings and lists, with mark and release | released only at explicit marks: after each simple command and each loop iteration; growth is charged to the live budget |
| Variable store | name to value, plus a save stack for temporary assignments | one byte-keyed table, no generic container (SZ R1) |
| Streams | standard input cursor, output buffers for fd 1 and 2, stack of pipeline buffers | the sequential pipeline model of 2.3 |
| Chunk under construction | code bytes and constant pool of the script being compiled | becomes an executable chunk at `RUN` |
| Host slot | pending request, epoch, reply | one request at a time (4.5) |
| Meters | fuel, work, loop iterations, command count, output bytes, live bytes | 4.6 |

Containers are byte-erased: one growable byte buffer type and one table type serve every use. The allocator
is a first-party bump allocator over `memory.grow` with a ceiling. The crate does not link `alloc`.

### 4.3 Image and encoding

- **Image.** Header (magic, version, counts), routine table (16-bit offsets), constant pool (length-prefixed
  byte strings, packed), option tables, name tables (sorted, packed), code.
- **Instruction.** One opcode byte, then operands. Operand kinds: `r` slot (1 byte, relative to the frame),
  `k` constant or table index (unsigned LEB128), `n` signed immediate (LEB128), `j` signed 16-bit relative
  jump, `u` 1-byte immediate.
- **Source.** Programs are written in a line-oriented assembly, files `*.bcs`: routines with named slots,
  labels, constants, option tables. A first-party assembler (std-only Rust, a build dependency inside the
  prototype workspace) emits the image and a map file. It rejects out-of-range jumps and slots, arity
  mismatches and unknown names at build time.
- **Script chunks** use the same instruction set and the same loop. They are produced at run time by the
  compiler program (4.7), never loaded from outside.

### 4.4 Instruction vocabulary

Normative by family. The builder may rename, merge or add instructions inside a hard cap of 64 opcodes at
S2, and records every change with its reason in the lot report. The opcode count per stage is a reported
measure (5.3): its growth from S0 to S2 is the first reading of H2.

| Family | Instructions (operands) | Role |
|---|---|---|
| Control | `JMP j`, `JZ r j`, `JNZ r j`, `SWITCH r u j..`, `CALL k u r`, `CALLI r u r`, `RET r`, `FAIL u` | branches, dense jump table, direct and indirect routine call, typed failure |
| Data | `LDN r n`, `LDK r k`, `MOV r r`, `ADD r r r`, `SUB r r r`, `CMP r r r`, `SEQ r r r`, `LEN r r`, `CAT r r r`, `SUBSTR r r r r`, `ITOA r r u`, `ATOI r r` | integers and byte strings; `ITOA` takes a pad width |
| Lists | `LNEW r`, `LPUSH r r`, `LGET r r r`, `LLEN r r`, `LSORT r` | argument vectors, word lists, directory names |
| Variables | `VGET r r`, `VSET r r`, `VMARK r`, `VREST r` | shell variables; mark and restore for temporary assignments and pipeline stages |
| Words | `WNEW`, `WLIT r u`, `WEXP r u`, `WEND r` | word builder: literal or expanded text, quoted flag, field splitting, empty-field removal |
| Compile | `LEX r u`, `UNLEX`, `EMIT u`, `EMITV r`, `EMITK r`, `HERE r`, `PATCH r r`, `RUN r` | next token under a lexer mode, emission into the chunk, back-patching, execution of the chunk |
| Exec | `LOOKUP r r k`, `OPUSH`, `OPOP r`, `ISET r`, `IREST`, `GETST r`, `SETST r` | name lookup in a packed table, pipeline buffers, exit status |
| I/O | `RD r u`, `RDREC r u u`, `WR u r`, `FS u r r r`, `ERRSTR r r`, `KCOUNT r r` | chunk and record input, output, filesystem request, error text, counting kernel |
| Options | `OPTS r r k` | one `getopt` interpreter over a byte table (SZ R7) |
| Budget | `LOOPCK`, `CMDCK`, `MARK r`, `RELEASE r` | loop and command charges, arena marks |

Notes that bind the builder:

- `LEX` is the Rust lexer primitive. It returns a token kind and a text span, driven by a character-class
  table and a mode operand (command position, word, inside double quotes). It never allocates per byte.
- The word builder owns field splitting. The compiler program turns `${NAME:-word}` into `VGET`, a branch and
  word instructions; no primitive knows that operator.
- `KCOUNT` updates four counters (lines, words, bytes, characters) over one chunk and carries the in-word
  state between chunks. It is the only primitive written for one builtin; 4.8 explains why it is measured
  both ways.
- `FS` is the single filesystem primitive: operation code, path, argument, result. Operations of the slice:
  `stat`, `read-dir`, `read-file`.
- Each instruction handler is a small function; the loop dispatches through one table. No handler exceeds
  1,000 B of body in the named build, the loop itself excepted.

### 4.5 Frames, the restart rule and suspension across host calls

- **Frames.** `CALL` pushes a frame and continues the loop. `RET` pops it and copies the result into the
  caller's slot. It does not release arena memory; only `RELEASE` does (4.7). There is no Rust recursion:
  nesting depth costs frame records, not native stack.
- **Outcome of an instruction.** A handler returns one of four values: `next`, `fail(code)`, `host` or
  `fuel`. Only `next` advances the program counter.
- **Restart rule.** A handler that needs the host stores a request in the host slot and returns `host`
  without advancing the program counter and without a visible side effect. After the resume, the same
  instruction runs again and finds the reply in the host slot. A primitive that works in several steps keeps
  its cursor in slots, never in Rust locals. This rule replaces every per-command and per-construct
  continuation of today's core (`CmdFrame::resume`, `VfsAccess::poll`, the `Pending` kinds).
- **Fuel.** When the slice fuel is spent, the loop returns `fuel` before the next instruction. The host
  calls `run` again. A primitive over unbounded input processes at most 64 KiB per execution and loops in
  bytecode, so no single instruction runs unbounded.
- **Flat ABI.** D4 keeps its shape; the canonical ABI and the resources are not used. Eight exports at most:

| Export | Role |
|---|---|
| `bc_alloc(len) -> ptr` | staging area for inputs written by the host |
| `bc_new(cfg_ptr, cfg_len) -> i32` | creates the machine: limits, environment, working directory |
| `bc_stdin(ptr, len)` | appends standard input |
| `bc_exec(ptr, len) -> i32` | loads a script |
| `bc_run(fuel) -> i32` | returns 0 `done`, 1 `out-of-fuel`, 2 `host-call`, negative for a kernel error |
| `bc_request() -> ptr` | record of the pending request: epoch, operation, path span, argument span |
| `bc_resume(epoch, code, ptr, len) -> i32` | stores the reply; a stale epoch is rejected with an error code |
| `bc_result(which) -> ptr` | spans of standard output and error, exit status, limit name |

- **Requests of the slice.** Only `FS` suspends. Standard input is written before `run`; output is buffered
  in the machine and read at `done`, as today.

### 4.6 Budget accounting

- **Tick.** One tick per dispatched instruction, plus one per 256 bytes processed by a primitive. Sixteen
  ticks cost one unit of fuel and one unit of work, the granularity of today's `take_fuel` credit.
- **Fuel** bounds a `run` slice (4.5). **Work** is the aggregate cap: beyond it the exec ends as a limit
  result named `maxWorkUnits`. The compiler program is charged like any other program.
- **Semantic limits.** `LOOPCK` charges `maxLoopIterations`; `CMDCK` charges `maxCommandCount`; `WR` charges
  `maxOutputSize`; every primitive that produces a string checks `maxStringLength`; arena and variable-store
  growth charge `maxLiveBytes`. The compiler emits `LOOPCK` and `CMDCK`; the assembler rejects a backward
  jump in a shipped routine whose loop body contains neither a charging instruction nor a primitive that
  ticks per byte.
- **Limit result.** A limit failure unwinds every frame and ends the exec with status 126 and the limit
  name. It is never a trap.

### 4.7 From script to execution

1. `bc_exec` runs the compiler program over the script text. The compiler is recursive descent written in
   bytecode: it calls `LEX`, decides with `SWITCH` on token kinds, and emits instructions into the chunk.
   A depth counter caps nesting at today's `DEPTH_CAP` (200).
2. A simple command compiles to: build the assignment list and the argument list with word instructions,
   then `CALL` the shipped routine `simple_command`. That routine holds the semantics of 3.4 once: temporary
   assignments, `LOOKUP`, `CMDCK`, `CALLI` to the builtin, "command not found", status.
3. A pipeline compiles each stage between `VMARK`, `OPUSH` and `OPOP`, `ISET`; the last stage restores the
   input with `IREST`. `&&`, `||` and `for` compile to `GETST`, branches and list instructions; they need no
   shipped routine. A simple command and a `for` body are each bracketed by `MARK` and `RELEASE`,
   so a long script or loop does not grow the arena. Values that outlive a release are copied first:
   `VSET` copies into the variable store, and pipeline buffers are stream objects outside the arena.
4. `RUN` executes the chunk. The chunk is dropped at the end of the exec.

### 4.8 How a builtin becomes a program

- **Registration.** One sorted, packed name table maps a name to a routine index (SZ R9, R11). `LOOKUP` is a
  binary search. There is no per-command Rust symbol.
- **Shape.** A builtin is an option table, message constants and one routine. The routine decodes options
  with `OPTS`, loops over operands, obtains input with `RD`, `RDREC` or `FS`, calls primitives for per-byte
  work, formats with `ITOA` and `CAT`, writes with `WR` and returns its status.
- **Errors.** `OPTS` produces the invalid-option message from the command name and the table. `ERRSTR` maps
  a filesystem error code to its text. The routine assembles the rest.
- **`wc`, two variants, both measured.** Variant K calls `KCOUNT` once per chunk; it is the variant of the
  size and speed thresholds. Variant R is restricted to `wc -l` and counts with `RDREC` in a bytecode loop,
  a few instructions per line. Variant R is not shipped in the measured artefact; its cost per line is a
  required observation, because it prices a command for which no dedicated kernel would exist (risk K3).
- **`ls`.** `FS stat`, then `FS read-dir`, `LSORT`, one `WR` per name. Each `FS` suspends once (4.5).
- **Illustration** (not normative), variant K of `wc` for one input:

```
routine wc_one fd -> counts            ; counts = 4 integers in slots c0..c3
loop:   RD      buf, fd                ; next chunk of at most 64 KiB, nil at end of input
        JZ      buf, done
        KCOUNT  c0, buf                ; lines, words, bytes, characters; ticks per 256 bytes
        JMP     loop
done:   RET     c0
```

### 4.9 Security position

- **First party, immutable.** The image is built from this repository and embedded in the module. No export
  loads bytecode. A script chunk is written only by the embedded compiler program.
- **Checked execution.** Slot, constant, table and jump operands are bounds-checked at use; a failed check
  is a kernel error (negative `bc_run` result) and the machine refuses further calls. `unsafe` is allowed in
  the allocator and at the ABI boundary only; each site is listed in the lot report.
- **Default deny.** Zero imports. The host sees a closed set of request kinds (the three `FS` operations).
- **No panic machinery.** No `core::fmt`, no panic message strings, no `unwrap` or `expect` outside tests
  (SZ R3, R4), checked on the named build of the prototype.
- **Adversarial set (lot BC-6).** Nesting at and beyond the depth cap, a 1 MiB word, unterminated quotes,
  NUL and invalid UTF-8 bytes, every out-of-slice construct of 3.7, a stale epoch, a reply of the wrong
  kind, and 10,000 random byte strings from a seeded generator as scripts. Required: no trap, no kernel
  error on any script input, memory under the ceiling.

## 5. Measurement protocol

### 5.1 Two artefacts that run the same corpus

The comparison is between two real modules, built with the same compiler pin, the same release profile
(`opt-level = "z"`, fat LTO, one codegen unit, `panic = "abort"`), the same `RUSTFLAGS` as the shipped core
and the same `wasm-opt` arguments (`tools/components.json`, kernel entry):

- **`B_Sn`, the baseline.** Today's core reduced to the code that the stage corpus executes (5.2).
- **`P_Sn`, the prototype.** The substrate with the image of stage `n` (5.3).

Both must give the expected results of 3.8 on `Cn` and `Gn`. A number is valid only with that pass.

### 5.2 Baseline: today's core reduced by execution coverage

A function list would overstate today's cost: `ParseCtx::step_one_frame` is 38,448 B (M) and the slice uses
a few of its arms. The baseline is therefore reduced below function level, and the result is a module that
still runs.

1. **Named core.** Build it with `buildNamedCore` (`tools/size-gate.mjs`), before `wasm-opt`.
2. **Instrument.** A first-party Node tool decodes every function body and inserts a one-byte store into a
   coverage map at each *leader*: the start of a function body, the start of every `block`, `loop`, `if`
   and `else` body, and the position after every `end` inside a body. The tool adds no import and changes no
   function index and no byte of memory 0 (a second memory, or appended globals; point P2). An unknown
   opcode aborts the tool.
3. **Run.** Load the instrumented module through the facade's internal kernel option (the mechanism of
   `test/kt.mjs`; point P1), run `Cn` and `Gn` and read the map.
4. **Reduce.** In structured Wasm control flow, the code between two leaders of one sequence is straight-line
   code followed by at most one nested construct. A leader that never ran therefore proves that nothing
   after it in the same sequence ran. For each sequence, the tool replaces everything from the first leader
   with a zero count up to the closing `end` or `else` by one `unreachable`. That is type-correct because
   `unreachable` is stack-polymorphic.
5. **Closure rule.** The reduced module must validate (`wasm-tools validate`, shipped feature list) and give
   the expected results on `Cn` and `Gn`. A different result means the map was incomplete: the failing
   script joins `Cn`, and steps 3 to 5 repeat. The reduction is valid at a fixed point with zero failures.
6. **Optimize and measure.** Strip the custom sections, run the shipped `wasm-opt` arguments, check the
   corpus once more on the optimized module. `B_file` is its gzip-9 size.
7. **Data.** The linker merges read-only data into two segments that the optimizer cannot split. `B_code` is
   the gzip-9 size of the optimized reduced module with its data payload zero-filled. The data share is
   estimated: `B_data` = gzip-9 of the original data payload x (reduced code bytes / original code bytes),
   tagged (E). `B_exec = B_code + B_data`.
8. **Engine exclusion.** The prototype has no file store and no pattern engine (3.7, 3.8). Bytes that the
   reduced named module still holds in `fs.rs`, `regex/**` and `glob/**` are removed pro rata:
   `B_Sn = B_exec x (1 - x)`, where `x` is their share of the reduced code bytes (E). Attribution of a
   function to an area uses the demangled module path, as in SZ-MAP. The SZ-MAP script sits in the
   git-ignored `tmp/` of lane `perf/sz-map`, so lot BC-0b carries its own attribution function.
9. **Report.** For each stage: `B_file`, `B_code`, `B_data`, `x`, `B_Sn`; reduced bytes per area (first
   path component under `kernel/src`); the function-level figure (bodies of every function entered at least
   once) as a cross-check in the manner of SZ 6.4; and `B_Sn` without `glue/**`, `bindings/**` and the
   `wit-bindgen` origin, so the effect of the ABI change can be read separately.

Direction of the bias. The reduction also removes error branches of today's code that the corpus does not
reach, while the prototype carries all of its checks. The baseline is therefore a low figure for today's
cost, which makes a `go` harder, not easier.

**Calibration gate (end of lot BC-0b; lot BC-2 does not start before it).** The lot publishes the three
baselines and the caps they imply (`0.25 x B_S2` for the whole prototype). The slice is large enough to judge only if
`B_S2 >= 40,000 B`, `B_S1 - B_S0 >= 8,000 B` and the `cmd/**` bytes added between S1 and S2 are at least
3,000 B. Otherwise the conductor returns to the owner with the table (question Q3).

### 5.3 Prototype accounting

- **Three builds from one commit.** Cargo features `s1` and `s2` gate the program files and the primitives
  first needed at that stage. `P_S0`, `P_S1`, `P_S2` are the gzip-9 sizes of the three optimized modules,
  each built at the final commit of lot BC-5. A stage build must pass its stage corpus and fail closed on
  the features of later stages.
- **Substrate and image.** For each stage, the image share is a file delta in the manner of SZ 6.4:
  `I_Sn` = gzip-9 of the build minus gzip-9 of the same build with a header-only image.
- **Reported with the sizes:** raw bytes of code, data and image; opcode count per stage; the 15 largest
  functions of the named prototype build; rule counts R1, R3, R5, R6 (`ruleCounts`); non-test Rust lines
  and `*.bcs` lines per program group (compiler, shell routines, `echo`, `wc`, `ls`) next to today's
  non-test Rust lines for the same files, as the authoring-cost reading.
- **Host side.** The gzip-9 size of the prototype's JS driver is reported, not gated: today's facade is not
  part of the comparison.
- **Reproducibility.** Two builds in CI from an empty cache give byte-identical modules.

### 5.4 Ratios and projection

- **Slice ratio.** `r = P_S2 / B_S2`. This is the owner's example measure: the whole prototype, substrate
  included, against today's bytes for the same behaviour.
- **Marginal densities.** `rho_sh = (P_S1 - P_S0) / (B_S1 - B_S0)` for shell semantics.
  `rho_cmd = (P_S2 - P_S1) / dB_cmd` for builtins, where `dB_cmd` is the growth of the `cmd/**` bytes of the
  baseline between S1 and S2. The narrower denominator charges the whole S2 step of the prototype to the
  command code alone, which is the less favourable reading.
- **Shares of today's core (E).** Area shares of named code bodies (SZ-MAP) applied to the shipped gzip:
  engines `ENG` = 16.46 % = 65,740 B (`regex`, `glob`, `fs.rs`, `format`, `num`); commands 9.23 % =
  36,864 B; everything else `SHL` = 74.31 % = 296,788 B. Commands at parity in today's style: `CMD_par` =
  36,864 + 65,000 + 74,500 = 176,364 B, the accounting of the competition prompt.
- **Projection (E; linearity beyond the slice is U).**
  `W_new = P_S0 + rho_sh x (SHL - B_S0) + rho_cmd x CMD_par + kappa x ENG`
  `P_total_proj = J + W_new + 5,000`
  `P_cold_proj = J_eager + P_S0 + lambda x rho_sh x (SHL - B_S0) + kappa x 38,062 + rho_cmd x 5,000`
  where 38,062 B is the share of the engines every script needs (`glob`, `fs.rs`, `num`), 5,000 B stands for
  today's bytes of the commands kept in the eager module (E), and `lambda` is the fraction of shell programs
  loaded eagerly.

| Scenario | `kappa` (engine bytes kept) | `J` / `J_eager` | `lambda` |
|---|---:|---:|---:|
| pessimistic | 1.00: no engine work | 31,844 / 22,334 (M, today) | 1.0 |
| central | 0.70: the reductions SZ already plans for glob and VFS (C7, C13) | 27,844 / 19,500 (E, flat ABI, SZ P5) | 0.6 (U) |
| optimistic | 0.50: one shared pattern engine in addition | 26,000 / 18,000 (E) | 0.4 (U) |

- **Validity of the extrapolation.** The report states the coverage `(B_S1 - B_S0) / SHL` and
  `dB_cmd / 36,864`. Below 5 % and 8 % respectively the projection is printed as `unproven` and cannot
  satisfy threshold Z4 or Z5. The report also recomputes `CMD_par` at -30 % and +30 %.

### 5.5 Speed

All timed runs follow Annex H: Node built-ins only, `LC_ALL=C`, `TZ=UTC`, engines interleaved in one job,
20 discarded warm-up iterations, interpolated median and nearest-rank p95, and a workload is timed only when
its output equals the expected result. Engines: the prototype (`P`), today's core at the base commit of the
spike (`T`), and just-bash 3.6.0 (`R`) installed by `installReference` from the pin of `bench/pins.json`.

The drivers differ (a thin prototype driver against today's facade), so fixed per-exec overhead is not
comparable. Gated quantities are therefore slopes: the same workload at two sizes, timed end to end, and
the difference divided by the size difference. The fixed part cancels on each side.

| Id | Workload | Sizes | Slope unit |
|---|---|---|---|
| W1 | a script of `echo hi` lines | 100 and 1,000 commands | time per simple command, parse included |
| W2 | `for i in <N words>; do echo $i; done` | 1,000 and 10,000 words | time per iteration |
| W3 | `v=a; echo "$v" \| wc -c` repeated on N lines | 100 and 1,000 | time per two-stage pipeline with expansion |
| W4 | `wc` on standard input, 40-byte lines | 10,000 and 100,000 lines | time per line (variant K; variant R reported) |
| W5 | `ls` of a host-mounted directory | 100 and 1,000 entries | time per entry, host handler included on both sides |
| W6 | compile and instantiate the module bytes in a fresh process | — | milliseconds, 30 interleaved processes x 3 seeds |
| W7 | peak linear memory after W2 and W4 at the larger size | — | bytes |

- Samples: at least 1,000 and 2 s per size for W1 to W3 and W5; at least 200 for W4. The job runs three
  times; the verdict uses the median of the three ratios `P / T`. The spread is reported.
- Against just-bash: the slope ratios `P / R` and `T / R` on W1 to W5. A synthetic cold start is
  reported: today's measured M1 minus today's W6 plus the prototype's W6 and its first exec.
- **Evidence.** The numbers of the verdict come from a GitHub-hosted CI run on the spike branch (SZ 8.1),
  produced by a dedicated workflow that needs an owner-approved scope exception (question Q2). Local runs
  are development feedback only and are never copied into the verdict table.

## 6. Go / no-go thresholds

Proposed values; the owner ratifies or changes them before lot BC-2 starts (question Q1). They are fixed
before any prototype number exists and are not adjusted afterwards.

### 6.1 Size

| Id | Quantity | `go` if | `no-go` if |
|---|---|---:|---:|
| Z1 | slice ratio `r = P_S2 / B_S2` | <= 0.25 | > 0.40 |
| Z2 | shell density `rho_sh` | reported | > 0.30 |
| Z3 | command density `rho_cmd` | reported | > 0.35 |
| Z4 | `P_total_proj`, valid extrapolation (5.4) | central <= 176,000 B | optimistic > 176,000 B |
| Z5 | `P_cold_proj`, valid extrapolation | central <= 87,500 B | optimistic > 87,500 B |
| Z6 | substrate at S2, `P_S2 - I_S2` | <= 20,000 B | > 32,000 B |
| Z7 | opcodes at S2 | <= 64 | — |

Derivation (E).

- **Z1.** Today's style at parity is 399,392 + 65,000 + 74,500 = 538,892 B on the Wasm side. The target
  leaves 176,000 - 27,844 (JS, central) - 5,000 (reserve) = 143,156 B, which is 26.6 % of it. A slice that
  carries its whole substrate and still stays at or under 25 % is consistent with the target; the owner's
  example value is kept.
- **Z2, Z3.** In the central scenario the engines keep 0.70 x 65,740 = 46,018 B, which leaves 97,138 B for
  `P_S0 + rho_sh x (296,788 - B_S0) + rho_cmd x 176,364`. With `P_S0` = 10,000 B and `B_S0` = 30,000 B
  (placeholders until measured), `rho_sh` = 0.18 and `rho_cmd` = 0.22 give 96,822 B: about the densities a
  `go` needs. They are not thresholds by themselves, because Z4 combines them with measured values. At a
  `no-go` bound, even the optimistic scenario reaches the target only if the other density is under about
  0.15 (same placeholders).
- **Z6.** The competition answer that proposes this architecture allocates 62,000 B to the full substrate.
  The slice contains every kind of substrate part except the engines, so about a third of that allocation
  is the expected ceiling at S2.

### 6.2 Speed

| Id | Quantity (median of three CI runs) | `go` if | `no-go` if |
|---|---|---:|---:|
| V1 | W1 slope, `P / T` | <= 1.00 | > 1.30 |
| V2 | W2 slope, `P / T` | <= 1.00 | > 1.30 |
| V3 | W3 slope, `P / T` | <= 1.10 | > 1.50 |
| V4 | W4 slope, variant K, `P / T` | <= 1.10 | > 1.50 |
| V5 | W5 slope, `P / T` | <= 1.10 | > 1.50 |
| V6 | W6 compile and instantiate, `P / T` | <= 1.00 | — |
| V7 | W7 peak memory, `P / T` | <= 1.00 | > 1.50 |
| V8 | W1 to W5 against the reference | `P / R` <= 1.10 x `T / R` on each | `P` slower than `R` on any |

V1 and V2 use 1.00, the value SZ 8.3 and G-C0 already require of a new VM on M3a and M3b. V3 to V5 use the
owner's example of 10 %. Variant R of `wc` has no threshold: its slope and its ratio to variant K are
reported, and a ratio above 3 is flagged as evidence for risk K3.

### 6.3 Decision rule

- **`go`**: every `go` condition of 6.1 and 6.2 holds, the three reductions are valid (5.2), the prototype passes
  `C2`, `G2` and the adversarial set, and the builds are reproducible.
- **`no-go`**: any `no-go` condition holds.
- **`owner decision`**: anything else. The report then states H1 for shell semantics (Z2, V1 to V3), H1 for
  builtins (Z3, V4, V5), H2 (Z6, Z7) and H3 separately, because a partial result maps onto existing options:
  shell part passes and builtin part fails supports path R of SZ 6.2 with commands as Rust families; the
  reverse supports command programs on a smaller change of the interpreter.

The verdict table lists, for every row: the measured value, its tag, the CI run and the commit.

## 7. Builder lots

### 7.1 Rules

- One PR per lot against `spike/sz-bc`; at most 1,000 changed lines; commits of at most 150 lines.
- Counting rule: every added or changed line counts, corpus files, `*.bcs`, tools, tests and the prototype's
  `Cargo.lock` included. Generated files (image, map, generated scripts, reports under `tmp/`) are not
  committed.
- Gate of every lot: `make check` green with the shipped core byte-identical to the base (sha256 printed by
  `tools/build.mjs`); `cargo test` in the prototype workspace on the host target; `node --test
  proto/bc/test/`; `make check-attribution ATTRIBUTION_RANGE=main..HEAD`.
- A lot report under `proto/bc/reports/` gives sizes, deviations from section 4 and answers to the points of
  section 9 that the lot meets.

### 7.2 Lot table

| Lot | Content | Cap (lines) | Exit |
|---|---|---:|---|
| BC-0a | hand-written corpus C, seeded generator, host-mount fixture, runner on today's core; frozen builtin surfaces and limit texts in the branch file | 900 | C and G give stable results on today's core, twice |
| BC-0b | coverage instrumenter, reducer, closure loop, area attribution, baseline report, CI workflow | 1,000 | calibration gate of 5.2 |
| BC-1 | prototype workspace; assembler, image, map; machine core: slots, arena, frames, loop, control, data and list families, meters; host-target tests | 1,000 | routines written in `*.bcs` run under test |
| BC-2 | flat ABI, JS driver, `LEX`, compile family, compiler program for S0, `echo`, prototype corpus runner | 1,000 | `C0`, `G0` pass; checkpoint KB |
| BC-3 | S1: word builder, variables, parameter subset, assignments, `simple_command`, `&&` and `\|\|` | 900 | the S1 cases without pipeline or `for` pass |
| BC-4 | S1: pipelines, `for`, the four limits, fuel and work | 800 | `C1`, `G1` pass; checkpoint KC |
| BC-5 | S2: `OPTS`, `FS` and the restart rule, `RD`, `RDREC`, `KCOUNT`, `ERRSTR`, `wc` (K and R), `ls`; stage features | 1,000 | `C2`, `G2` pass; three stage builds |
| BC-6 | size and projection report, speed harness W1 to W7 and its CI steps, adversarial set, kernel inventory per family (K3), verdict table | 1,000 | verdict of section 6 from CI |

Order: BC-0a first. BC-0b and BC-1 run in parallel (disjoint directories: `proto/bc/tools` and
`proto/bc/corpus` against `proto/bc/src`, `proto/bc/asm` and `proto/bc/programs`). BC-2 starts after the
calibration gate. The total is at most 7,600 changed lines.

### 7.3 Checkpoints that stop the spike early

| Id | When | Stop if |
|---|---|---|
| KA | end of BC-0b | the calibration gate fails: the slice is too small to judge; back to the owner (Q3) |
| KB | end of BC-2 | `P_S0 > B_S0`: the fixed cost alone exceeds today's reduced minimal slice |
| KC | end of BC-4 | `rho_sh > 0.30` on the S1 build, or a local W1 or W2 slope above 1.30 confirmed by one CI run |

A stop produces the same verdict table with the rows measured so far and the verdict `no-go` or `owner
decision`. Only an owner decision restarts a stopped spike.

## 8. Isolation and allowed paths

```
proto/bc/Cargo.toml  proto/bc/Cargo.lock     standalone workspace: its own [workspace] table and the
                                             release profile copied from the root manifest
proto/bc/asm/**                              assembler crate (std only; build dependency and tests)
proto/bc/src/**                              substrate (no_std on Wasm, zero imports)
proto/bc/programs/**                         *.bcs sources
proto/bc/corpus/**                           cases, generator, fixtures
proto/bc/tools/**    proto/bc/test/**        Node tools and node:test suites
proto/bc/reports/**                          lot reports and the verdict
BRANCH.md
.github/workflows/sz-bc.yml                  lot BC-0b onward, only under the exception of question Q2
```

- **Separate crate, separate workspace.** The root `Cargo.toml` and `Cargo.lock` do not change, so every
  shipped build and the size gate see the same inputs as before. The prototype builds with
  `cargo build --manifest-path proto/bc/Cargo.toml --target wasm32-wasip2` under the pinned toolchain, with
  `CARGO_TARGET_DIR` under `tmp/bc/`. No second Rust target is added.
- **Read-only use of repository code.** The tools may import `tools/wasm-sections.mjs`, `tools/size-gate.mjs`,
  `tools/lib.mjs`, `bench/fetch-engines.mjs`, `bench/speed-gate.mjs` and the facade under `host/`. They do
  not modify them. The reference is installed only by `installReference`, which refuses to run outside CI.
- **Everything else is read-only**, including `kernel/**`, `host/**`, `wit/**`, `tools/**`, `bench/**`,
  `test/**`, `types/**`, `size-budget.json`, `Makefile`, `package.json` and the existing workflows.
- **Workflow exception.** `.github/workflows/**` is a forbidden default and an owner-protected path (SZ 8.1,
  OD13). The spike needs one new workflow file that runs only for pull requests into `spike/sz-bc` and for
  the draft PR of `spike/sz-bc`. The builder declares it as `BRxx-EX1` (reason: CI evidence for the
  verdict; impact: one job on spike PRs, no effect on `main`; rollback: the file disappears with the
  unmerged branch). Without owner approval the lot stops at this point.
- **Not shipped.** `package.json` `files` is unchanged, so nothing under `proto/` can reach the tarball.

## 9. Points the builder must confirm and report

| Id | Point | Fallback if it does not hold |
|---|---|---|
| P1 | The instrumented named core loads through the facade's internal kernel option with the generated loader | instrument a core built with `--no-wasm-opt` and map names by function index from the named build |
| P2 | Node in CI accepts a module with a second memory for the coverage map | counters in appended mutable globals read through one added export |
| P3 | With the fixture mounted, every file operation of `wc` and `ls` reaches the host as `fs-batch` on today's core | report the operations served in-kernel and keep them out of W5 |
| P4 | The shipped `wasm-opt` arguments and the `wasm-tools validate` feature list accept the prototype module | report the flag that differs; no other flag set is used for a gated number |
| P5 | A `no_std` `cdylib` on `wasm32-wasip2` links with zero imports under the shipped `RUSTFLAGS`, and root `cargo` commands ignore `proto/bc` | stop and report; a second target is an owner decision (SZ OD2) |
| P6 | Two CI builds of the prototype and of the reduced baseline are byte-identical | report the differing section; sizes are then the larger of the two |
| P7 | Today's surfaces of `echo`, `wc` and `ls` and the four limit results, as frozen in BC-0a | the branch file lists every case where today's core and the frozen text disagree |
| P8 | The reducer's function-level cross-check is above the block-level figure on every stage | a lower function-level figure is a tool defect: fix before the calibration gate |

## 10. Risks

| Id | Risk | Tag | Control |
|---|---|---|---|
| K1 | The slice is narrow: one control structure, three builtins. Linear extrapolation to the whole shell | U | three stages and marginal densities; validity rule of 5.4; `unproven` never satisfies Z4 or Z5 |
| K2 | A defect in the reducer gives a wrong baseline | U | closure rule on C and G; validation; function-level cross-check (P8); bias direction stated in 5.2 |
| K3 | Kernel proliferation: `wc` has a dedicated counting kernel; 84 commands may need many | U | variant R priced; the verdict lists, per family of `size-budget.json`, the kernels it would need (E) |
| K4 | `awk`, `sed`, `jq` are interpreters; as bytecode programs they would be interpreted twice | U | out of the slice; assumed to stay Rust engines; their bytes sit in `CMD_par`, which the report varies by 30 % |
| K5 | The target depends on engine reductions (`kappa`) that this test does not measure | E | scenarios of 5.4; question Q10 |
| K6 | A full rewrite must pass every existing parity corpus again; its cost is not measured here | unknown | a `go` opens a plan lot, not the rewrite (2.4) |
| K7 | A first-party language needs an assembler, diagnostics and review skills | E | authoring-cost reading of 5.3; assembler checks of 4.3 and 4.6 |
| K8 | The interpreter is a new attack surface | U | checked operands, fail closed, adversarial set (4.9) |
| K9 | The work unit changes, so the limit profiles of EVOL Annex B need new values | E | not compared in the slice (3.6); listed as a rewrite task |
| K10 | Arena lifetime: long loops or large lists exhaust live memory earlier than today | U | marks per iteration; W7; limit cases in C |
| K11 | CI timing noise on shared runners | M (known) | slopes, interleaving, three runs, spread reported |
| K12 | Thresholds rest on estimated shares and on the +65,000 B parity figure | E | derivation printed in 6.1; sensitivity in the report |
| K13 | The flat ABI of the prototype mixes the ABI saving with the bytecode saving | E | baseline also reported without glue and bindings (5.2, step 9) |
| K14 | Three spikes (B1, C0, BC) compete for builders and overlap | — | question Q6 |

## 11. Open questions and amendments

### 11.1 Questions for the owner

| Id | Question | Options | Recommendation |
|---|---|---|---|
| Q1 | Thresholds of section 6 | (a) as proposed; (b) the example values only: Z1 at 25 % and every speed row at 10 %; (c) other values | (a) |
| Q2 | Evidence for the verdict | (a) one new workflow on the spike branch under a scope exception; (b) local runs accepted as evidence for this spike only | (a): SZ 8.1 stays intact |
| Q3 | Content of the slice | (a) `for`, `wc`, `ls`; (b) `while` with `[` instead of `for`; (c) `cut` instead of `wc`: per-record work, the least favourable case | (a), widened only if checkpoint KA fails |
| Q4 | Pipeline model of a rewrite | (a) sequential buffered stages as today; (b) concurrent stages with back-pressure | (a): parity model of today, and no scheduler in the substrate |
| Q5 | Budget of the experiment | (a) eight lots, at most 7,600 lines, three stop checkpoints; (b) stop after S1 and decide on the shell part first | (a) |
| Q6 | Order with spikes B1 and C0 of SZ | (a) BC first, C0 only if BC fails on builtins and passes on the shell part; (b) all three in parallel; (c) C0 first | (a): S1 covers most of C0 stage A |
| Q7 | ABI of the prototype | (a) flat ABI, as OD4 (a) anticipates; (b) the canonical ABI must stay: the test then adds its glue | (a) |
| Q8 | After a `go` | (a) the prototype crate seeds the rewrite and merges under a new plan; (b) rewrite from the spike's findings, spike discarded | decide at DP-BC |
| Q9 | Approved parity PRs (about 25 commands, +65,000 B) during the test | (a) continue on the current core; (b) pause until DP-BC | (b) for commands not yet started: they would be written twice after a `go` |
| Q10 | Engine reductions (`kappa`) | (a) plan them with the rewrite, since Z4 needs about 0.70; (b) treat the engines as fixed | (a) |

### 11.2 Amendments to SZ, applied only after a `go` at DP-BC

- **SZ 4.6.** The row "Commands in a bytecode DSL" moves from rejected to adopted, with the measured speed.
- **SZ 4.2, 2.3.** A family becomes a program pack (image bytes) plus, where needed, an engine module; the
  family allocations are recomputed from `rho_cmd`.
- **SZ 6.2.** A third path joins R and I: the substrate path of this lot. OD5 is asked with it.
- **SZ 6.4.** G-C0 is replaced or kept according to Q6.
- **SZ 8.3.** Per-builtin slope metrics W3 to W5 join the speed gate; the workloads move to `bench/`.
- **EVOL Annex B.** Limit profiles are recalibrated for the new work unit (K9).

Nothing above is applied by this lot.
