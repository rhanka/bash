# Lot SZ — Size redesign: half of just-bash at full parity

Design spec (rung 2 amendment plus lot plan). Sources of authority: `spec/SPEC_EVOL_BASH_SANDBOX.md` ("EVOL":
D2, D3, D4, D6, D13, D15, D16, D22, D24, Annex H), `rules/MASTER.md`, and the size audit of 07/12
(`tmp/size-audit-report.md`, tools in `tmp/size-audit/tmp/`). Where this document and EVOL differ, this
document lists the amendment it needs in section 11; nothing is amended before the owner decides.

- **Owner request (07/12).** At full just-bash parity, the shipped browser package is at most half the size of
  just-bash 3.6.0. Every action is positioned against just-bash on size and on speed. Speed stays ahead.
- **Branch.** `spec/size-redesign` (this spec). Build branches: one per slice of section 9.
- **Builder / review.** Assigned by the conductor per slice. Review: full PR review on a green `make check`.
- **Outcome.** A package whose browser closure is `<= 176,000 B` gzip-9 with every kernel-tier command, a cold
  path `<= 86,000 B`, CI gates that compare each PR with just-bash on the same runner, and coding rules that
  keep later lots inside their byte budgets.
- **Status of the command lots.** L9a/L9b/L6a stay paused until gate G2 (section 8). Section 10 says how they
  resume.

Every number carries a tag: **(M)** measured, with its source; **(E)** estimated from measured numbers, with
the derivation; **(U)** unverified assumption that a named slice must verify.

## 1. Position against just-bash

### 1.1 Reference numbers (given by the owner; not re-measured here)

| Quantity | just-bash 3.6.0 | Half (our cap) |
|---|---:|---:|
| Browser bundle, all commands, gzip | 353,000 B (1,261 KB raw) | **176,000 B** |
| Eager entry (Node entry; lazy chunks excluded), gzip | 138,000 B (516 KB raw) | 69,000 B (stretch; see OD1) |
| M1 Node cold start | 118.8 ms | — |
| M3a warm `echo hi` | 0.35 ms | — |
| M5 RSS delta after first exec | 35.5 MB | — |

Like-for-like limits: the composition of the reference browser bundle is `unknown` to this lane (clean room);
the eager figure is the reference's Node entry, the only eager number available. Both are used as fixed
constants until the CI bench of slice SZ-0b records them on the runner.

### 1.2 Where we are (M, audit 07/12, `main` with 12 of the kernel-tier commands)

| Quantity | Ours | Ratio to just-bash |
|---|---:|---:|
| Browser closure, gzip-9 (`browser.js` + `shared.js` + `core/ext.js` + wasm) | 438,986 B | 1.24x, with 12 commands |
| Eager part (without `core/ext.js`) | 429,440 B | 3.11x of the eager entry |
| Wasm | 1,010,327 B raw / 407,066 B gz | — |
| Browser JS | 82,151 B raw / 31,920 B gz | — |
| Interpreter core alone (wasm minus the 12 commands) | about 380,000 B gz (E, audit 4c) | 2.16x of the whole cap |
| Projection at full parity, today's monolith | 572,000–760,000 B gz wasm (E, audit 4b) | 1.7x–2.2x |
| M1 / M3a / M5, last measured at Gate L2 (wasm 264 KB) | 22.9 ms / 0.046 ms / 4.4 MB | 0.19x / 0.13x / 0.12x |
| M1 / M3a / M5 at today's 1,010 KB wasm | `unmeasured` | `unknown` until SZ-0b |

### 1.3 Finding that drives the design

1. Tuning does not reach the cap. The cheap levers of section 5.1 and 5.2 remove about 210 KB raw (E) of a
   944 KB core. The parser, the expansion and the VM are 466,129 B of code (M: 98,523 + 115,491 + 252,115),
   51 % of the code section. Their budget in section 2 is 104 KB. The interpreter must be re-architected, not
   trimmed (section 6).
2. Lazy loading does not reduce the total. The cap applies to the sum of every shipped file. A split only
   improves the cold path and makes per-family caps enforceable; it costs about 1 KB raw per module (E).
3. Code density is uneven. Measured bytes of wasm per non-test source line (M: audit code bytes over line
   counts of `kernel/src`): `format` 9.8, `num` 10.1, `syntax` 11.6, `regex` 12.0, `glob` 17.6, `fiber` +
   expansion 25.0, `cmd` 26.1, `mem` 33.6. The dense modules show what the toolchain yields when the patterns
   of section 7 are absent. At 11 B per line the 104 KB interpreter budget is about 9,500 lines against
   23,100 today (M: `fiber/` 12,710 + `fiber.rs` 1,970 + `fiber/syntax/` 8,460 non-test lines).

## 2. Budget tree (gzip-9, per-file sum; hard caps)

`P_total` is the per-file gzip-9 sum of the browser-reachable graph: `browser.js`, `shared.js`, every lazy JS
chunk, the core wasm, every family wasm and the module manifest. `P_cold` is the static import closure of the
browser entry plus the core wasm. Raw-to-gzip ratio used for wasm: 0.41 (M today: 0.403; small files compress
slightly worse, E).

| Node | Raw target | Gzip cap | Today (M) |
|---|---:|---:|---:|
| **P_total** | — | **176,000 B** | 438,986 B at 12 commands |
| JS browser closure (eager + `ext.js` + module loader) | 76,000 B | 29,000 B | 31,920 B |
| — of which eager (`browser.js` + `shared.js`) | 52,000 B | 20,000 B | 22,374 B |
| Core wasm (always loaded) | 160,000 B | 65,500 B | about 380,000 B (E) |
| Family modules, 13 files (section 2.2) | 191,000 B | 78,500 B | 12 commands inside the monolith |
| Reserve, released only by the owner | — | 3,000 B | — |
| **P_cold** = eager JS + core wasm | — | **86,000 B** (0.62x of 138,000 B) | 429,440 B |

The tree is an allocation, not a forecast. Its two largest risks are the core at 160 KB raw (5.9x smaller than
today's core, E) and the command total at 191 KB raw for 70 commands not yet written. Section 8 puts a
measured checkpoint before each of them.

### 2.1 Core wasm, 160,000 B raw

| Part | Today, code B (M) | Target raw B | How |
|---|---:|---:|---|
| Lexer, parser, bytecode compiler | 98,523 | 26,000 | section 6 |
| Expansion (parameter, arithmetic, brace, split, glob walk) | 115,491 | 30,000 | section 6 |
| VM, redirections, fd table, shell builtins, `[[ ]]`, `test` | 252,115 | 48,000 | section 6 |
| Glob and pattern matcher | 34,518 | 8,000 | one matcher, no compile stage for plain globs |
| VFS | 34,081 | 13,000 | table-driven `op`, shared path walker |
| `mem` containers and allocator | 87,588 | 8,000 | type erasure (5.2) |
| ABI, glue, module directory and loader hooks | 69,117 | 8,000 | flat ABI (5.4) |
| `num`, `util`, `shell`, `limits`, `core`/`alloc` residue | 69,000 (E) | 8,000 | 5.1, 5.3 |
| Data: strings, tables, snapshot delta | 86,029 | 11,000 | 5.1, 5.3, 5.5 |
| In-core commands: `echo true false pwd test bash sh time timeout alias unalias history help clear` | — | included above | builtins of the VM |

### 2.2 Family modules, 191,000 B raw

| Module | Commands | Raw cap | Gzip cap |
|---|---|---:|---:|
| `fs` | `cat ls mkdir rmdir rm cp mv ln touch chmod stat readlink mktemp tree du file` | 19,000 | 7,800 |
| `txa` | `head tail wc tee cut tr paste rev tac nl uniq sort seq yes` | 16,000 | 6,600 |
| `txb` | `fold expand unexpand column comm join split strings od diff` | 13,000 | 5,300 |
| `re` | regex engine (also serves `[[ =~ ]]`, `sed`, `awk`, `expr`, `find`), `grep egrep fgrep rg` | 25,000 | 10,300 |
| `sed` | `sed` | 10,000 | 4,100 |
| `awk` | `awk` | 23,000 | 9,400 |
| `jq` | `jq` | 22,000 | 9,000 |
| `yq` | `yq`, six formats; reuses the `jq` evaluator through the module directory | 18,000 | 7,400 |
| `find` | `find xargs` | 8,000 | 3,300 |
| `arch` | `gzip gunzip zcat tar` | 12,000 | 4,900 |
| `hash` | `md5sum sha1sum sha256sum base64` | 6,000 | 2,500 |
| `fmt` | `printf date expr basename dirname env printenv which whoami hostname sleep` | 12,000 | 4,900 |
| `dev` | no command: `analyzeSites`, coverage feature tables | 7,000 | 2,900 |
| **Sum** | 83 names with the 14 in-core ones (study 3.1 list; the registry test is the authority) | 191,000 | 78,400 |

Today's equivalents (M): `regex` 37,442 + `grep` 26,754 = 64,196 B for `re`; `format` 27,759 + `printf` 4,810
= 32,569 B for the `printf` part of `fmt`; `__analyze_sites` 13,475 + coverage 9,569 = 23,044 B for `dev`.
Each of the three needs a 2.5x–3.3x reduction; they are measured checkpoints at G2.

## 3. Trajectory

Size columns are gzip-9. Estimates are derived in section 5 and are rounded to 5 KB. The speed cap applies at
every gate, on the CI runner, as a ratio to just-bash measured in the same job (section 8).

| Gate | Content | P_total | vs 353 KB | P_cold | vs 138 KB | Speed position |
|---|---|---:|---:|---:|---:|---|
| G0 | today, 12 commands | 438,986 (M) | 1.24x | 429,440 (M) | 3.11x | L2: 0.19x / 0.13x / 0.12x (M); today `unknown` |
| G1 | SZ-0 gates, SZ-A levers, monolith | 350,000 (E) | 0.99x | 340,000 (E) | 2.46x | caps hold; M1 expected lower (E: fewer bytes to compile) |
| G2 | SZ-B split, 12 commands in families | 350,000 (E) | 0.99x | 280,000 (E) | 2.03x | caps hold; new metric M1c recorded |
| G3 | SZ-C new interpreter, 12 commands | 120,000 (E) | 0.34x | 86,000 (cap) | 0.62x | caps hold; M3a/M3b on the new VM not above G2 by more than the Annex H floor |
| G4 | SZ-D, every kernel-tier command | **<= 176,000** | **<= 0.50x** | <= 86,000 | 0.62x | caps hold; M4 per command at Annex H targets |

Caps in force between gates: the measured value of the last merged slice plus 0.5 % (ratchet, section 8.2).
No gate may be declared passed on an estimate.

## 4. Architecture

### 4.1 Decision

**A minimal core module plus lazily loaded family modules that share the core's linear memory.** The core
holds the interpreter, the VFS, the allocator and the in-core builtins. Thirteen family modules hold every
other command. One source tree links in two modes:

- `split` (default package, browser and Node): core + families, flat ABI (5.4).
- `mono` (component artefact for jco conformance and wasmCloud, D15/D16): the same crates linked into one
  module with the WIT canonical ABI. It ships as a separate artefact and is outside `P_total`, like the jco
  tarball in Annex H today.

### 4.2 Linking model (`split`)

1. **Memory.** Each family is a `no_std` `cdylib` linked with an imported memory (the core's). The build
   assigns every family a fixed data base inside a module arena reserved after the core's data. A slot holds
   the family's data, bss and a private 16 KiB shadow stack. No position-independent code, no GOT, no
   relocation at load. Arena total `<= 512 KiB` of address space; untouched pages are not expected to count in
   RSS (U, verified by M5 in slice B1).
2. **Core services (`kapi`).** A family imports functions from one namespace `k` with one- or two-character
   names: budgeted alloc/realloc/free, erased container operations, stdout/stderr/stdin chunks, VFS request,
   work charge and yield test, environment, error slot, `getopt` table interpreter, number formatting and
   parsing, module-directory call. In `mono` the same `extern "C"` declarations resolve statically. A family
   never imports from the host.
3. **Calls into a family.** A family exports three functions: start `(cmd, ctx) -> poll`, resume
   `(frame, ctx, outcome) -> poll`, drop `(frame)`. `poll` is a `u32`: done with status, yield, host request,
   or module needed. The host stores them in the core's function table after instantiation; the core reaches
   them with `call_indirect`. Frames live in the shared heap and are charged to the fiber's budget.
4. **Loading.** The core has a generated directory: command name to family id and index (about 1 KB, E). When
   a fiber resolves a command whose family is absent, `run` returns the host request `load-module(family)`.
   The driver compiles and instantiates the file, fills the table slots and resumes with the same epoch
   mechanism as any host call (D4 unchanged: the kernel never calls out). `[[ =~ ]]` loads `re` the same way.
5. **Re-entrancy rule.** A `kapi` function never calls a family's resume. Nested commands (`xargs`, `find
   -exec`, `timeout`) stay fiber frames scheduled by the core, so a family is never re-entered on the native
   stack.
6. **Security.** Same trust domain as today: first-party code in one memory. New mechanical gate: the import
   section of every family lists only `k.*` names from the committed allow-list, plus the memory. The module
   files come from the same package and origin as the core.
7. **Toolchain facts to verify in slice B1 (U).** Imported memory, fixed global base and per-module stack size
   through the linker on the pinned toolchain; a second target for families if `wasm32-wasip2` does not accept
   these options. If one of them fails, B1 stops and returns to the owner with the alternatives of 4.4.

### 4.3 Cost of the split (E)

| Item | Cost |
|---|---|
| Per-module sections (types, imports, exports, data header) | 0.4–0.6 KB raw |
| Duplicated small generics and slice helpers per module | 0.5–1.0 KB raw; `memcpy`/`memset` become bulk-memory instructions |
| 13 modules | 12–20 KB raw, 5–9 KB gz, 3–5 % of `P_total`, inside the family caps |
| JS loader and manifest | about 1,200 B gz, inside the JS cap |
| First use of a family | one fetch + compile + instantiate; metric M1c, section 8.3 |

What it buys: `P_cold` at 0.62x of the reference's eager entry instead of 1.28x for a 176 KB monolith (E);
compile work at start proportional to 160 KB instead of 351 KB; one file per family, so a family cap is a
file-size check.

### 4.4 Rejected alternatives

| Alternative | Reason |
|---|---|
| Monolith, tuned | Meets the total only with the same rewrite, and its cold path equals its total: 176 KB against the reference's 138 KB eager entry. Per-command caps need symbol attribution instead of file sizes. Kept as the `mono` flavour only. |
| One module per command (about 70 files) | Overhead 70–110 KB raw (E, 1.0–1.6 KB each): more than half of the family budget. |
| Host-mediated ABI, one memory per module | Every stdin/stdout chunk and VFS payload is copied through JS; each module carries its own allocator and containers (E: 8–10 KB each). D13 rejected the copy cost already. |
| Component-model split (one component per family) | Needs a component runtime in the browser package and canonical-ABI copies on every call; adds bytes on both sides. |
| Position-independent side modules | Dynamic-linking support on the pinned stable toolchain is `unverified`; adds GOT indirection and relocation code. Fixed bases give the same result for a closed module set. |
| JSPI so the kernel can call out and stay recursive | Not available on every target runtime of D15 (U); D4 chose inverted control for that reason. |
| Commands written in JS on the host | Contradicts WASM-first; the reference pays about 4 KB gz per command this way (353 KB / 85, E). |
| Commands interpreted from a compact bytecode DSL | Needs a first-party language, compiler and debugger; inner loops would run interpreted, which puts M4 at risk (E). |
| Keep the explicit-frame interpreter and shrink it | Floor estimated at 245 KB gz for the core (section 5.6): `P_total` at parity would stay near 1.0x. |

## 5. Shrinking the core: levers with derivations

### 5.1 Build levers

| Lever | Saving | Source | Decision |
|---|---|---|---|
| `wasm-opt --converge --low-memory-unused --zero-filled-memory --strip-producers` | 2.9 KB raw / 1.4 KB gz | M, audit 6 | apply |
| Keep `--no-inline=*` | removing it costs +7.9 KB gz | M, audit 6 | keep |
| `build-std=core,alloc`, immediate-abort panics, `location-detail=none`, `fmt-debug=none` | 30–40 KB raw / 15–20 KB gz at today's size; about 5–8 KB gz at target size once 5.3 is applied | E, audit 6 | OD2 |
| `--icf=all` at link | `unmeasured` | — | measure in A1 |

Trade-off of the `build-std` lever: the flags are unstable. They need either a pinned nightly toolchain or the
pinned stable compiler run with its unstable switches enabled, plus the `rust-src` component. Both keep one
pinned compiler binary; both can break on a toolchain bump, and the exact flag spellings on the pin are `U`.
Without it, 789 panic `Location`s (12,624 B) and 71 path strings (2,471 B) stay until rule R4 removes their
sources (M, audit 3).

### 5.2 `mem`: type-erased containers

Measured: 682 functions, 87,588 B; `KVec::try_push` 63 instances (8,981 B), `KMap::try_insert` 13 (10,714 B),
`KVec::grow_amortized` 32 (5,696 B). Each `KVec` also carries a `Budget` handle.

Design: one erased `RawVec` (pointer, length, capacity) whose grow, push-slot, insert and drop paths take the
element size and alignment as arguments; `KVec<T>` becomes an `#[inline(always)]` shim that emits one call.
`KMap` becomes one erased ordered map (key and value sizes, comparator function pointer), or a sorted vector
for maps bounded below 32 entries. Containers of one owner share the owner's budget instead of holding a
handle each. Target 8,000 B: saving 55–65 KB raw (E: the generic instances disappear; shims add call-site
bytes).

### 5.3 Library residue

| Item | Today (M) | Action | Saving (E) |
|---|---:|---|---:|
| `dec2flt` code + `POWER_OF_FIVE_128` | 4,305 B code + 10,309 B data (10.3 KB gz, incompressible) | replace the two `f64::from_str` calls by a bounded decimal parser in `num` | 14 KB raw / 11.5 KB gz |
| `core::fmt` | 8,153 B + 66 `write!`/`format_args!` sites in non-test source | rule R3 | 8–10 KB raw |
| Unicode tables | 2,919 B code + 8,329 B data (6.2 KB gz) | pulled by `Debug` string escapes and panics; gone with R3/R4. Case and width tables needed by commands live in `txa`/`re`, compact | 10 KB raw |
| Panic machinery | 1,830 B code + 15,095 B data | R4, then 5.1 | 15 KB raw |
| `__analyze_sites` + coverage tables | 13,475 B + 9,569 B | move to the `dev` module | 23 KB out of the core |
| `printf` formatting | 27,759 B + 4,810 B | move to `fmt`; share the number formatter of `num`; target 7 KB | 33 KB out of the core |
| `hash.rs`, `base64.rs` | `unmeasured` in the audit | move to `hash` | measure in B4 |

### 5.4 Flat ABI in the default package (OD4)

Measured: `abi/exports` 39,730 B (26,255 B without `__analyze_sites`) and `glue` 29,387 B in the kernel;
`host/core/abi/*.js` is 52,453 B of source inside the browser closure. That is the canonical ABI of the frozen
WIT (D3, D16): lifting and lowering of nested records on both sides.

Design: the `split` build exports a handful of plain functions (`k_call(op, ptr, len) -> ptr` and the take
functions). Requests and outcomes are a compact byte encoding written by one encoder and one decoder on each
side. The WIT stays the contract of the `mono` component; a differential test replays the committed cases
through both ABIs. Target: 8,000 B in the kernel (saving 45–55 KB raw / 18–22 KB gz, E) and about 4 KB gz
less JS (E: codecs, descriptors and layout tables replaced by one decoder).

### 5.5 Snapshot segment

24,804 B raw / 4,250 B gz (M). It exists for cold start (L2c). Slice A9 measures M1 with and without it in CI.
Keep it only if it saves at least 1 ms of M1 per 2 KB gz; its size shrinks with the core's initial state.
Budget inside the core data line: 2,500 B gz.

### 5.6 What the levers give without a new interpreter (E)

| Step | Core raw | Core gz |
|---|---:|---:|
| Today, without the 12 commands | 944 KB | 380 KB |
| After 5.1–5.3 (build, `mem`, residue), 5.4 (flat ABI) and the error type of R2 | about 735 KB | about 300 KB |
| After moving `re`, `fmt`, `dev` out and shrinking glob and VFS to budget | about 610 KB | about 245 KB |
| Target | 160 KB | 65.5 KB |

The remaining 450 KB is the interpreter. Hence section 6.

## 6. Interpreter restructuring

### 6.1 Diagnosis (M unless tagged)

- The parser is an explicit-frame state machine (`ParseCtx::step_one_frame`, 35,193 B, 23 frame kinds;
  `step_word_dollar` 6,580 B). Parsing never waits on the host. The frames buy depth immunity only.
- Arithmetic evaluation is one resumable function (`eval_arith_core`, 18,964 B) although its input is already
  expanded text.
- The VM hand-codes a continuation per construct (`step_redirs` 11,674 B, `step_cold_ctrl` 10,636 B,
  `step_simple_cmd` 9,587 B, `step_conditional` 9,248 B, `Fiber::advance` 8,294 B, `run_assigns` 7,919 B,
  `apply_op` 13,772 B, `run_tasks` 7,274 B). Each saves and restores its own partial state.
- `Fail` is an enum with owned payloads (`KBytes`, `u64`, structs). Every `?` moves it through a return
  pointer and every scope that holds one carries drop code (E for the byte share; verified in slice A6).

### 6.2 Target design

1. **Recursive-descent front end with a depth counter.** The parser, the arithmetic parser and the pattern
   compilers recurse natively and return a limit result at a fixed depth cap. The cap is chosen from the
   reference's observable limits through oracle cases (U: the reference's behaviour on deep nesting is
   recorded before the cap is frozen). Parse work is charged per token; a parse does not yield.
2. **Compile to a compact bytecode.** The parser emits bytecode chunks into one arena per script and per
   function body: no tree of boxed nodes, no per-node drop code. Source spans are kept for diagnostics and for
   `declare -f` style output (U: the exact printed form is checked against the L5 parity cases).
3. **One resumable loop.** The VM is a single dispatch loop over opcodes with an operand stack and a frame
   stack held in the fiber. Suspension for fuel, a host call or a module load is "save the program counter
   and return". No construct has a continuation of its own. Word expansion is a sequence of opcodes (literal,
   parameter with operator, arithmetic, command substitution as a nested chunk, split, glob), so expansion is
   resumable for free.
4. **Opcode handlers are small functions in a table**, grouped hot and cold. Rule R6 caps their size.
5. **Arena values.** Words, fields and variable values are byte ranges in a per-fiber arena with bulk release
   at command boundaries, plus reference-counted buffers for values that outlive a command.
6. **Errors by code.** Rule R2.

Budgets: section 2.1 (26 + 30 + 48 = 104 KB raw). D4 holds unchanged at the WIT/flat-ABI level: fibers,
epochs, fuel, inverted control. Its acceptance tests are replayed as written.

### 6.3 Migration

The new interpreter grows in `kernel/src/sh/` behind the cargo feature `sh2`, next to the current one. CI
builds and measures both. The committed parity corpus and the L5 unit tests are the acceptance of every
slice: a slice lists the case ids it turns green. `main` ships the current interpreter until the corpus is
green on `sh2`; then one PR switches the default and deletion-only PRs remove `kernel/src/fiber/`.

**Spike first (slice C0).** One PR, not shipped: lexer, parser, compiler and VM for a fixed subset (simple
commands, pipelines, lists, `if`/`while`/`for`, assignments, `$name`/`${name}`, quoting, `$(...)`,
redirections to VFS files, exit status). Acceptance: the subset's parity cases pass; the subset measures
`<= 30,000 B` raw; the PR reports bytes per feature group and an extrapolation to the full feature list of
L5/L6a. The owner receives that table at gate G-C0 (OD5) before any further interpreter slice starts.

## 7. Rust-to-Wasm patterns that inflate code, and the rules that prevent them

Evidence column: M from the audit or from `kernel/src` counts of 07/12. The rules become gate checks on the
named build (`tools/size-gate.mjs`, section 8) and apply to every later lot.

| Rule | Pattern found | Evidence | Rule and gate |
|---|---|---|---|
| R1 | Generic containers and helpers instantiated per element type | `mem`: 682 functions, 87,588 B | Generics are shims over erased code. Gate: a generic with more than 4 instances whose bodies exceed 64 B fails. |
| R2 | Error enum with owned payloads returned by value | `Fail`: 30+ variants, several own `KBytes` | `Fail` is a 16-bit code; detail text goes to one error slot of the fiber. `MemError` shares the code space. Gate: `size_of::<Result<(), Fail>>() <= 4` as a const assertion. |
| R3 | `core::fmt` | 8,153 B + 66 call sites; pulls unicode tables | No `write!`, `format_args!`, `{:?}` or `Debug` derive outside `cfg(test)`. Gate: syntactic check and no `core::fmt` symbol in the named build. |
| R4 | Panic sites with messages and locations | 1,701 `unwrap/expect/assert/panic` matches in source (tests included); 789 `Location`s, 15,095 B data | No `expect`, `unwrap`, `panic!` or `assert!` in non-test code; use `debug_assert!`, checked access and `Fail::Internal`. Gate: the count of panic call sites in the named build only decreases. |
| R5 | Float parsing/printing from `core` | `dec2flt` 14.6 KB with tables | Floats go through `num`. Gate: no `dec2flt` or `flt2dec` symbol. |
| R6 | Hand-written resumable state machines and giant functions | 18 functions above 6.5 KB; `step_one_frame` 35,193 B | Only the VM loop is resumable. Code that cannot wait on the host recurses with a depth cap. Gate: no function above 6,000 B without an entry in a reviewed exception list. |
| R7 | Option parsing written per command | `cmd_grep::parse_args` 6,387 B | One table interpreter in the core; a command supplies a byte table. Usage and error texts are data. |
| R8 | Large values moved by value; `Option`/`Result` of wide structs | wide return paths in `vm` and `param` (E) | Values above 16 B travel by reference or arena index. Reviewed through the function-size report. |
| R9 | String comparison chains for dispatch | command, builtin and option lookup | One sorted-table lookup returns an id; dispatch is a `match` on a small integer or a function table. |
| R10 | Drop code for trees of owned nodes | AST, frames, `KBox<dyn CmdFrame>` | Arenas with bulk release; handle types are `Copy`. Gate: the count of `drop_in_place` instances only decreases. |
| R11 | Static tables of `&'static str` | 8 B of pointer and length per entry, plus the text | Packed blobs with 16-bit offsets, generated by `build.rs`. |
| R12 | Iterator adaptor chains and closures in cold code | part of the 390 `core`/`alloc` functions | Plain loops in the kernel; covered by the R1 gate. |
| R13 | Long import/export names | export section 3,943 B | One- and two-character names inside the package; the manifest maps them for tools. |

Report in every PR that touches `kernel/`: bytes per area, the 15 largest functions, and bytes per non-test
source line of the changed modules. A changed module above 14 B per line needs a reviewer note.

## 8. Gates

### 8.1 Where they run

Only in GitHub CI, on `pull_request` and on `main`. The owner's machine runs no benchmark: `make bench`
refuses to start unless `CI=true`. Both engines run in the same job, on the same runner, interleaved.

The reference engine is fetched in CI by `tools/fetch-tools.mjs` from a pinned tarball (version 3.6.0, hash in
`tools/pins.json`) into the git-ignored `tmp/bench-engines/`. It is a test-tooling input, executed as a black
box; no builder reads it (D20 unchanged). Justification under the zero-dependency rule: it is the measurement
authority of D22 and never ships.

### 8.2 Size gate (job `size`, part of `make check`)

- `size-budget.json` (committed) holds the caps: `P_total`, `P_cold`, JS eager, JS total, core wasm raw and
  gzip, each family raw and gzip, the reserve, and the reference constants.
- `tools/size-gate.mjs` (the audit's section parser, promoted) measures every shipped file and the named
  build, applies the caps and the rule gates of section 7, and writes a table to the job summary: this PR,
  the base branch, the cap, and the ratio to just-bash for `P_total` and `P_cold`.
- **Ratchet.** A PR whose measurement is more than 0.5 % under a cap must lower that cap in the same PR. Caps
  therefore follow the measured trajectory downwards.
- **No silent raise.** The gate compares `size-budget.json` with the base branch. Any cap that increases
  fails unless the file carries a `raise` record for it: date, Track decision id, old value, new value, and
  the resulting ratio to just-bash. A raise PR changes only `size-budget.json` and Annex H.
- **Raise procedure.** The conductor presents the raise to the owner as a decision dossier containing: the
  bytes asked and why, the alternatives that fit the cap, the ratio to just-bash before and after for
  `P_total` and `P_cold`, and the speed table of the same commit. Moving bytes between two nodes of the tree
  with an unchanged `P_total` follows the same procedure. The reserve is released the same way.
- **Projection line.** The table prints `P_total` projected at parity: measured core + JS + measured families
  + the caps of the families not yet filled. The gate fails when the projection exceeds 176,000 B.

### 8.3 Speed gate (workflow `bench.yml`, per PR)

Protocol: Annex H (30 interleaved fresh processes for cold metrics, warm metrics after 20 discarded
iterations, medians and p95, output equality with the oracle snapshot before timing). The job builds the base
commit and the PR commit and runs both against the reference.

| Metric | Hard cap, ratio to just-bash on the runner | L2 measurement (M) |
|---|---:|---:|
| M1 Node cold start | <= 0.25x | 0.19x |
| M3a warm `echo hi` | <= 0.20x | 0.13x |
| M3b 1,000-iteration loop | <= 0.25x | Annex H target 1.5 ms / 7.4 ms = 0.20x |
| M5 RSS delta | <= 0.30x | 0.12x |
| M4 `grep -c`, `sed`, `awk`, `sort` on 10k lines | <= 0.20x / 0.12x / 0.14x / 0.45x (Annex H targets over reference) | not measured |
| M1c first exec of a command from an unloaded family (new) | <= 0.50x of the reference's first exec of the same command in a fresh process | not measured |

A PR also fails when a metric regresses against the base commit by more than the Annex H rule (`max(10 %,
floor)` and beyond the base's p95 spread). The absolute Annex H targets stay as release criteria. The summary
table always shows ours, base, just-bash and the ratio, so each PR states its position on speed and size.

### 8.4 Gate sequence

| Gate | Condition | On a miss |
|---|---|---|
| G1 | SZ-0 merged; SZ-A merged; caps ratcheted | owner dossier with measured savings per lever against the estimates of section 5 |
| G-C0 | spike measured (6.3) | OD5: continue, adjust the tree, or stop |
| G2 | split merged; `re`, `fmt`, `dev` at or under their caps; M1c recorded | owner dossier |
| G3 | `sh2` default; core `<= 160,000 B` raw and `<= 65,500 B` gz; `P_cold <= 86,000 B` | no command lot beyond the pilot families resumes without an owner decision |
| G4 | every kernel-tier command; `P_total <= 176,000 B`; speed caps | release blocked |

## 9. Slices

Each slice is one PR of at most 1,200 changed lines with commits of at most 150 lines, states its measured
size delta from the CI table, and ratchets the caps. Order: bytes saved per effort, enabling work first.
Savings are gzip-9 on `P_total` unless stated; all are E until the slice measures them. Deletion-only PRs are
counted by added lines (scope exception to request in the branch file).

| Slice | Content | Est. lines | Est. saving |
