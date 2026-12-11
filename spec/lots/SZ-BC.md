# Lot SZ-BC — Feasibility test of a bytecode substrate for shell semantics and builtins

Lot spec for a measured experiment, not for a shipped feature. Authorities: `rules/MASTER.md`;
`spec/lots/SZ.md` ("SZ": budget tree of section 2, interpreter paths of section 6, gates of section 8, slice
rules of 9.1); `spec/SPEC_EVOL_BASH_SANDBOX.md` ("EVOL": D4, D7, D20, D21, D22, Annex H); the size map of lane
`perf/sz-map` ("SZ-MAP", measured 2026-12-10 at `b284057ffe32`); the two answers to strategy competition B.
Where this document and SZ differ, section 11.2 lists the amendment. Nothing in SZ is amended before the owner
decides on the measured table of section 6.

- **Owner decision (10/12, 20:20).** The size target stays: `P_total` <= 176,000 B gzip (0.5x of just-bash
  3.6.0 at 353,000 B) and `P_cold` <= 87,500 B. A feasibility test runs before any decision to rewrite the
  core as a small Rust substrate that executes compact bytecode and tables for shell semantics and builtins.
- **Outcome.** One verdict table (section 6): `go`, `no-go` or `owner decision`, backed by CI measurements.
  No byte of the shipped package changes.
- **Branch.** Integration branch `spike/sz-bc`; one branch per builder lot (section 7). Spikes are not merged
  into `main` (SZ 9.1); measurements are archived in the PR and in Track.
- **Builder / review.** Assigned by the conductor per lot. Review: full PR review of each lot.

Tags as in SZ: **(M)** measured, with source; **(E)** estimated from measured numbers, derivation given;
**(U)** unverified assumption, with the lot that verifies it. No threshold of section 6 passes on an (E) or a
(U) alone.

## 1. Lane rules

1. Clean room. No reference source is read; `tmp/refs/` and `tmp/bench-engines/` are never opened by a lane.
   The reference runs only as a black box through its public API, in CI (SZ 8.1, EVOL D20).
2. Zero third-party dependency. The prototype is `no_std` on Wasm with zero imports. Tools use Node built-ins
   only. No Python, no Docker. Temporary files go under the git-ignored `tmp/`, never `/tmp`.
3. Isolation (section 8). Nothing under `kernel/`, `host/`, `wit/`, `tools/`, `bench/`, `test/`, `types/` or
   the root manifests changes. The shipped core stays byte-identical to its base commit in every lot.
4. Commits through `make commit`, in English, at most 150 changed lines each, without attribution trailers.
   A lot is at most 1,000 changed lines (counting rule in 7.1).
5. Sizes are gzip level 9 from Node `zlib`, the measure of `tools/size-gate.mjs` (`measureFile`).

## 2. Position

### 2.1 Numbers that motivate the test

| Quantity | Value | Tag and source |
|---|---:|---|
| Shipped core wasm, gzip-9 | 399,392 B | M, SZ-MAP headline |
| JS browser graph (eager 22,334 + lazy 9,510) | 31,844 B | M, SZ-MAP |
| Family allocations / reserve | 74,500 B / 5,000 B | `size-budget.json` |
| Projected gate total today | 510,736 B | M, SZ-MAP |
| Growth of the approved parity work (about 25 commands) | about +65,000 B | E, conductor (competition prompt) |
| Projected gate total at parity, current architecture | 575,736 B | E, sum of the rows above |
| Target `P_total` / `P_cold` | 176,000 B / 87,500 B | owner |
| Core after every incremental lot, central projection | 320,392 B and 347,100 B | E, the two competition answers |

Both competition answers conclude `unreachable` for the current architecture: the core alone stays above the
whole package target after every deduplication lot they could name. SZ-MAP locates the bytes (share of named
code bodies, M): `fiber/**` plus `fiber.rs` 49.4 %, `mem/**` 10.2 %, `cmd/**` 9.2 %, glue and bindings 7.5 %,
pattern, number, format and VFS engines 16.5 %.

### 2.2 What SZ already plans and what this lot adds

SZ 6.2 path R rewrites the interpreter as bytecode with one resumable loop. Commands stay compiled Rust in
family modules behind `kapi` (SZ 4.2). Spike C0 and gate G-C0 (SZ 6.4) measure that path. SZ 4.6 rejects
"commands in a bytecode DSL" on an estimated speed risk for M4.

The owner decision of 10/12 puts that rejected alternative under measurement. SZ-BC tests a wider hypothesis,
in three parts:

- **H1, density.** Shell semantics and builtin behaviour, written as programs for one small interpreter, take
  at most a quarter of the bytes of today's compiled code for the same behaviour, substrate included.
- **H2, bounded substrate.** The fixed Rust part stays small and grows slowly when features are added.
- **H3, speed.** Per-byte work stays in Rust primitives, so start-up and per-builtin speed stay inside the
  thresholds of section 6.

SZ-BC measures H1 and H3 on a vertical slice and gives a first reading of H2 from three nested stages. It does
not replace G-C0 or G-B1; question Q6 asks the owner how the three spikes are ordered.

### 2.3 Facts of the current core that bind the design (M, read from `kernel/src` at `9a3a1fab6`)

- **Execution model (EVOL D4).** One `Fiber` per exec; `run(fuel)` returns `done`, `out-of-fuel` or
  `host-call`; the host answers with `resume(epoch, outcome)`; a stale epoch is rejected. The kernel has no
  import and never calls out.
- **Interpreter.** The parser builds an arena AST in one pass (`Ast::parse`, 23 parse-frame kinds); the VM
  interprets that AST directly through an explicit stack of 31 `Frame` variants. There is no intermediate
  form for shell code.
- **Pipelines.** Stages run one after another in one fiber. The output of a stage is fully buffered in the
  kernel before the next stage starts, and each stage runs on a saved copy of the shell state.
- **Builtins.** A kernel command is a `CommandSpec` with a `start` function and a `CmdFrame::resume` state
  machine. It reads fully buffered standard input, writes to buffered output, and waits on the host only
  for paths under a host mount (`HostReq::FsBatch`) or lazy files. Fourteen command names exist: `basename`,
  `cat`, `cut`, `echo`, `egrep`, `env`, `fgrep`, `grep`, `head`, `ls`, `printf`, `pwd`, `tail`, `wc`.
- **Budgets.** Fuel bounds one `run` slice and is not an error. `maxWorkUnits`, `maxCommandCount`,
  `maxLoopIterations`, `maxStringLength`, `maxOutputSize` and `maxLiveBytes` are hard limits: the exec ends
  with exit status 126, status `LimitExceeded` and the limit name.
- **Measurement tooling.** `bench/` runs in CI only and has start-up workloads (M1, M2, M3a, M1c); it has no
  loop, pipeline or per-builtin workload. `tools/wasm-sections.mjs` (`parseWasm`, `demangle`) lists function
  bodies of a named build. The pinned optimizer is binaryen 132 with the flags of `tools/components.json`.

### 2.4 What is decided afterwards

The owner decides at decision point DP-BC, on the verdict table only. The options are listed in section 11.
A `go` does not start a rewrite by itself: it opens a design lot for the rewrite plan and the SZ amendments.

## 3. The vertical slice

### 3.1 Three nested stages

The slice is built and measured at three stages, S0 inside S1 inside S2. Two differences between stages give
marginal costs, which separate the fixed substrate from the cost of adding behaviour (section 5.4).

| Stage | Content added | What it measures |
|---|---|---|
| S0 | lists of simple commands with literal words; comments; `echo` | the fixed cost on both sides |
| S1 | quoting, variables, assignments, a parameter subset, field splitting, pipelines, `&&` and `\|\|`, `for`, four limits | shell semantics as programs |
| S2 | `wc` and `ls`: option decoding, streamed standard input, host filesystem calls, command errors | builtins as programs |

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
| Frame stack | records of code id, program counter, slot base, arena mark | fixed cap of 256 frames; overflow is a kernel error |
| Slot stack | typed values: `nil`, 64-bit integer, byte string (arena span), list (handle) | a frame addresses at most 32 slots |
| Arena | bump region for strings and lists, with mark and release | released at `RET` and at loop marks; growth is charged to the live budget |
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
