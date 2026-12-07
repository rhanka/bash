# Lot SZ — Size redesign: half of just-bash at full parity

Design spec (rung 2 amendment plus lot plan), revision 2 after the spec review of PR #83. Sources of
authority: `spec/SPEC_EVOL_BASH_SANDBOX.md` ("EVOL": D2, D3, D4, D6, D13, D15, D16, D18, D22, D24, Annex H,
Annex I), `rules/MASTER.md`, and the size audit of 07/12 (`tmp/size-audit-report.md`). Where this document
and EVOL differ, section 12 lists the amendment; nothing is amended before the owner decides (section 11).

- **Owner request (07/12).** At full just-bash parity, the shipped browser package is at most half the size of
  just-bash 3.6.0. Every action is positioned against just-bash on size and on speed. Speed stays ahead.
- **Branch.** `spec/size-redesign` (this spec). Build branches: one per slice of section 9.
- **Builder / review.** Assigned by the conductor per slice. Review: full PR review on a green `make check`.
- **Order of work.** SZ-0 gates; then the link spike (G-B1) and the interpreter spike (G-C0) in parallel with
  the architecture-neutral levers of SZ-A; then the owner decides on measured tables (decision point DP1);
  only then the split (SZ-B), the interpreter work (SZ-C) and the command lots (SZ-D).
- **Command lots.** L9a/L9b/L6a stay paused. Section 10 says how they resume.

Tags: **(M)** measured, with source; **(E)** estimated from measured numbers, derivation given; **(U)**
unverified assumption, with the slice that verifies it (section 3.2). No gate passes on an (E) or a (U).

## 1. Position against just-bash

### 1.1 Reference numbers (owner-given constants; composition `unknown` to this lane)

| Quantity | just-bash 3.6.0 | Half |
|---|---:|---:|
| `JB_TOTAL`: browser bundle, all commands, gzip | 353,000 B (1,261 KB raw) | **176,000 B** |
| `JB_EAGER`: Node entry without lazy chunks, gzip | 138,000 B (516 KB raw) | 69,000 B |
| M1 / M2 / M3a / M3b / M5 (Annex H) | 118.8 ms / 0.37 ms / 0.35 ms / 7.4 ms / 35.5 MB | — |

Like-for-like limits. `JB_TOTAL` is compared with our browser graph (section 2). `JB_EAGER` is a Node figure,
the only eager number available; ratios to it are indicative and our cold cap is an absolute byte value. SZ-0b
measures the file sizes of the pinned reference package in CI (sizes only, black box). A difference above 1 %
from the constants is reported to the owner; the caps do not move without a decision (OD1).

### 1.2 Where we are (M, audit 07/12, `main`, 12 commands)

| Quantity | Ours | Ratio |
|---|---:|---:|
| Browser graph, gzip-9 (`browser.js` + `shared.js` + `core/ext.js` + wasm) | 438,986 B | 1.24x of `JB_TOTAL` |
| Eager part (without `core/ext.js`) | 429,440 B | 3.11x of `JB_EAGER` |
| Wasm | 1,010,327 B raw / 407,066 B gz | — |
| Browser JS | 82,151 B raw / 31,920 B gz | — |
| Projection at parity, today's monolith (E, audit 4b) | 572,000–760,000 B gz wasm | 1.7x–2.2x |
| M1 / M3a / M5 at Gate L2 (wasm 264 KB) | 22.9 ms / 0.046 ms / 4.4 MB | 0.19x / 0.13x / 0.12x |
| Speed at today's 1,010 KB wasm | `unmeasured` | `unknown` until SZ-0b |

### 1.3 Findings that drive the design

1. Parser, expansion and VM are 466,129 B of code (M: 98,523 + 115,491 + 252,115), 51 % of the code section.
   Their budget is 101,000 B. The levers of section 5 alone leave the core near 245 KB gz (E, section 5.6).
2. Lazy loading does not reduce the total; the cap covers every shipped browser file. A split improves the
   cold path and turns a family cap into a file-size check, at a cost per module (U, plan dependency P3).
3. Density is uneven. Wasm bytes per non-test source line (M: audit code bytes over `kernel/src` line counts):
   `format` 9.8, `num` 10.1, `syntax` 11.6, `regex` 12.0, `glob` 17.6, `fiber` + expansion 25.0, `cmd` 26.1,
   `mem` 33.6. These modules differ in nature; 11 B per line for a new interpreter is plan dependency P2.

## 2. Budget tree (gzip-9, per-file sum; hard caps)

### 2.1 Graph definition and identity

- **`P_total`** = per-file gzip-9 sum of every file reachable from the browser entry of the default tarball:
  eager JS, lazy JS chunks, core wasm, every family wasm. The module manifest is generated into the eager JS.
- **`P_cold`** = static import closure of the browser entry + core wasm.
- **Outside `P_total`, still capped.** Node-only and agent files (`index.js`, `node/*.js`, agent entries)
  keep their Annex H budgets (`Z_cold`, `Z_total`, `T`, `N`) unchanged. `JB_TOTAL` is a browser figure, so
  they are not in the comparison.
- **`mono`.** The single-module WIT component is not in the default tarball. It ships in a separate package,
  like `@sentropic/bash-jco` (D18), with its own recorded size and no cap in this lot.

Identity (every node is a cap in `size-budget.json`; the gate checks the sum):

| Node | Gzip cap | Raw (indicative) | Today (M) |
|---|---:|---:|---:|
| JS browser graph | 29,000 | 76,000 | 31,920 |
| — eager (`browser.js` + `shared.js`, loader and manifest included) | 20,000 | 52,000 | 22,374 |
| — lazy (`core/ext.js`) | 9,000 | 24,000 | 9,546 |
| Core wasm | 67,500 | 160,000 + snapshot | about 380,000 (E) |
| Family modules, 13 files (2.3) | 74,500 | 181,000 | 12 commands in the monolith |
| Reserve, released only by the owner | 5,000 | — | — |
| **`P_total`** = 29,000 + 67,500 + 74,500 + 5,000 | **176,000** | — | 438,986 |
| **`P_cold`** = 20,000 + 67,500 | **87,500** (0.63x of `JB_EAGER`, indicative) | — | 429,440 |

The gzip caps bind. Raw values use the ratio 0.41 (plan dependency P1). The tree is an allocation. Its risks
are isolated in section 3.2 and each has a measuring gate.

### 2.2 Core wasm: derivation from measured bytes

"Today" is code plus the data the audit attributes to the area (M for code, E for the data split). Together
with the parts that leave the core (regex 37.9 KB, `format` 27.8 KB, analysis and coverage 23.0 KB, the 12
commands 53.0 KB) the column sums to 1,009 KB of the 1,010 KB file.

| Part | Today raw | Target raw | Factor | Basis |
|---|---:|---:|---:|---|
| Lexer, parser, compiler | 101,000 | 26,000 | 3.9x | section 6; P2 |
| Expansion | 118,500 | 30,000 | 4.0x | section 6; P2 |
| VM, redirections, fd table, builtins, `[[ ]]`, `test` | 264,100 | 45,000 | 5.9x | section 6; P2 |
| Glob and pattern matcher | 35,000 | 8,000 | 4.4x | one matcher; P9 |
| VFS | 35,100 | 13,000 | 2.7x | table-driven `op`; P9 |
| `mem`: allocator, budgets, erased containers | 88,100 | 12,000 | 7.3x | 5.2; P4. Call-site shims are counted in their callers |
| ABI, glue, wasm sections, module directory | 63,500 | 9,000 | 7.1x | 5.4; P5 |
| `kapi` services: VFS access for commands, input acquisition, `getopt`, number format and parse, export thunks | 37,800 | 12,000 | 3.2x | today `cmd/core` 9,267 + `support` 13,190 + `num` 15,371; P8 |
| Library residue (`core`, `alloc`, `util`, `shell`, `limits`, panic, unicode, `dec2flt`) | 99,800 | 5,000 | 20x | 5.1, 5.3; P6 |
| **Sum without snapshot** | 842,900 | **160,000** | 5.3x | 65,500 B gz at 0.41 |
| Snapshot segment (compresses to 17 %, M) | 24,804 | <= 12,000 | — | 2,000 B gz, or dropped (OD12) |

In-core commands: `echo true false pwd test bash sh time timeout alias unalias history help clear`.

### 2.3 Family modules: allocations with a re-plan trigger

The family node is what the identity leaves: 181,000 B raw for 70 names, about 2.6 KB per name, against 5,352
B per name measured today (M, audit 5). The caps below are **allocations**: none has a measured basis except
where "today" is given.

| Module | Content | Raw | Gzip cap | Today (M) |
|---|---|---:|---:|---:|
| `fs` | `cat ls mkdir rmdir rm cp mv ln touch chmod stat readlink mktemp tree du file` | 17,000 | 7,000 | `cat` 2,803, `ls` 5,832 |
| `txa` | `head tail wc tee cut tr paste rev tac nl uniq sort seq yes` | 14,000 | 5,750 | — |
| `txb` | `fold expand unexpand column comm join split strings od diff` | 12,000 | 4,950 | — |
| `re` | regex engine (library for `[[ =~ ]]`, `sed`, `awk`, `expr`, `find`), `grep egrep fgrep rg` | 25,000 | 10,250 | 64,196 (regex 37,442 + grep 26,754) |
| `sed` | `sed` | 9,000 | 3,700 | — |
| `awk` | `awk` | 21,000 | 8,650 | — |
| `jq` | `jq` and `yq` (six formats) in one module | 37,000 | 15,200 | — |
| `find` | `find xargs` | 8,000 | 3,300 | — |
| `arch` | `gzip gunzip zcat tar` | 11,000 | 4,500 | — |
| `hash` | `md5sum sha1sum sha256sum base64` | 5,000 | 2,050 | `unmeasured` |
| `fmt` | `printf date expr basename dirname env printenv which whoami hostname sleep` | 13,000 | 5,450 | 32,569 for `printf` + `format`; `basename` 4,144; `env` 3,254 |
| `net` | kernel side of `curl` (opt-in name, `@sentropic/net`) | 3,000 | 1,250 | — |
| `dev` | no command: `analyzeSites`, coverage tables | 6,000 | 2,450 | 23,044 |
| **Sum** | 70 names in families + 14 in core | 181,000 | **74,500** | — |

- **Independence.** A family imports only `k.*`. One library family exists: `re`. The manifest declares which
  families need it; the loader loads it first. No other family-to-family edge is allowed (`yq` shares a module
  with `jq` for that reason).
- **Parity count.** Target of D13: 85 reference names = the kernel-tier names + `xan`, `sqlite3`,
  `html-to-markdown`, which stay absent. The study states 82 kernel-tier names; its tier lists give 83 with
  `test` (M, study 3.1). The registry test is the authority; OD10 confirms the denominator.
- **Re-plan trigger T1 (at G2).** The 12 existing commands, ported and brought under rules R1–R13, must
  measure at most 50 % of their bytes of today, and `re`, `fmt`, `dev` must be at or under their caps. If
  not, no D lot starts and the tree returns to the owner with the measured rates.
- **Re-plan trigger T2 (every command PR).** The projection of section 8.2 uses measured per-class rates as
  soon as three commands of a class exist. A projection above 176,000 B stops the lot.

## 3. Trajectory and plan dependencies

### 3.1 Trajectory (gzip-9; E, rounded; each gate records the measured value)

| Gate | Content | `P_total` | vs `JB_TOTAL` | `P_cold` | Speed position |
|---|---|---:|---:|---:|---|
| G0 | today, 12 commands | 438,986 (M) | 1.24x | 429,440 (M) | L2 values (M); today `unknown` |
| G1 | SZ-0 + SZ-A, monolith | 357,000–389,000 (table below) | 1.01x–1.10x | `P_total` − 9,500 | caps of 8.3 hold |
| G2 | split, 12 commands in families, `re`/`fmt`/`dev` at cap | about 337,000 | 0.95x | about 291,000 | caps hold; M1c, M2 recorded |
| G3 | new interpreter, 12 commands | about 120,000 | 0.34x | <= 87,500 | new VM not slower than the old one (8.3) |
| G4 | every kernel-tier command | **<= 176,000** | **<= 0.50x** | <= 87,500 | caps hold; M4 per command |

G1 under each combination of OD2 (unstable build flags) and OD4 (flat ABI). Components, counted once (E):
`wasm-opt` flags 1.4 KB (M); `dec2flt` 11.5; `mem` 24; `fmt`/panic/unicode sweep 10 on stable or 18 with
OD2 (the two overlap; 18 is their union); error-code probe on `syntax` 3; flat ABI 20 wasm + 4 JS.

| G1 `P_total` | OD4 refused | OD4 accepted |
|---|---:|---:|
| OD2 refused | 389,000 (1.10x) | 365,000 (1.03x) |
| OD2 accepted | 381,000 (1.08x) | 357,000 (1.01x) |

At parity, refusing OD4 costs about 26 KB gz (0.57x, E) and refusing OD2 about 5–8 KB gz (the reserve).

### 3.2 Plan dependencies (every load-bearing estimate)

| Id | Estimate | Used in | Measured by | Trigger |
|---|---|---|---|---|
| P1 | wasm gzip ratio 0.41 (today 0.403, M) | raw columns | every PR, per file | a family above 0.45 is re-planned on gzip |
| P2 | new interpreter at about 11 B per line, 101,000 B | 2.2 | G-C0 projection formula (6.4) | projection > 101,000 B: OD5 options |
| P3 | split overhead <= 1,500 B raw per module, including duplicated `core`/`compiler_builtins` code | 2.3, 4.4 | G-B1 on two pilots | > 1,500 B: fewer families or monolith (OD3) |
| P4 | `mem` to 12,000 B (saving 24 KB gz) | 2.2 | A4a, A4b | `mem` > 20,000 B after A4b: owner table |
| P5 | flat ABI to 9,000 B (saving 20 KB gz + 4 KB JS) | 2.2, JS cap | A7a, A7b | saving < 12 KB gz: owner table |
| P6 | `build-std` saving 15–20 KB gz now, 5–8 KB at target | 2.2 | A3 | — |
| P7 | error codes (R2) save 10–18 KB gz over the whole kernel | 5.6 | A6a on `syntax` only (rate per `?` site) | rate reported at DP1 |
| P8 | `kapi` services 12,000 B; family shim near zero | 2.2 | G-B1 | > 16,000 B projected: owner table |
| P9 | glob 8,000 B, VFS 13,000 B | 2.2 | C7, C13 | miss: stop, dossier |
| P10 | commands at <= 50 % of today's bytes | 2.3 | G2 (T1) | T1 |
| P11 | core floor 245 KB gz without interpreter work | 1.3, OD5 | recomputed at G1 from measured levers | reported at DP1 |
| P12 | arena pages cost at most +0.5 MB RSS | 4.3 | G-B1 (M5) | > +0.5 MB: smaller stacks or fewer families |
| P13 | first use of a family <= 3 ms on Node | 8.3 | G-B1 (M1c) | miss: preload by default (OD3) |
| P14 | bytecode VM not slower than the frame VM | 8.3 | G-C0 (M3a, M3b) | miss: OD5 options |
| P15 | JS graph to 29,000 B with the loader | 2.1 | A7b, B1 | only reachable with OD4 (E) |

## 4. Architecture

### 4.1 Decision

**A minimal core module plus lazily loaded, first-party family modules sharing the core's linear memory.**
One source tree, two link modes: `split` (default tarball, flat ABI) and `mono` (separate component package,
WIT canonical ABI, D15/D16). The decision is confirmed only at DP1, on the numbers of G-B1 (OD3).

### 4.2 Linking model

1. **Memory.** Each family is a `no_std` `cdylib` with an imported memory. The build gives it a fixed slot in
   a module arena placed inside the core's initial memory, between the core's data and its heap base. The
   arena is not part of the snapshot image and is never reached by `memory.grow` (heap growth is above it).
   No position-independent code, no relocation at load. Arena total <= 512 KiB.
2. **`kapi`.** A family imports functions from the namespace `k` (short names): budgeted allocation, erased
   containers, output, input acquisition, VFS, work charge and yield test, environment, error slot, `getopt`,
   numbers, regex calls into `re`. Imports are bound directly to the core instance's exports: wasm-to-wasm
   calls, never a JS function in between. In `mono` the same declarations link statically.
3. **Entry points.** Each family exports `start`, `resume`, `drop`, all of type `(i32, i32, i32) -> i32`. The
   host grows the core's function table at load and stores them at the indices the manifest assigns; the core
   uses `call_indirect` with that one type.
4. **Loading.** The core's generated directory maps a name to a family id and index. A fiber that needs an
   absent family returns the host request `load-module(id)`; `id` is a closed enumeration. The driver
   instantiates the file named by the embedded manifest and resumes through the normal epoch (D4 unchanged).
5. **Version skew.** Core and families carry one build id. The loader compares it before instantiation and
   refuses a mismatch with a kernel error. File names carry a content hash.
6. **Instances.** Each execution store owns fresh memory (D15), so families are instantiated per store, on
   demand, from cached compiled modules. Their cost is part of M2 and M1c.

### 4.3 Concurrency, stacks and suspension

- **Run to return.** The kernel is single-threaded. A family function never suspends with a live native or
  shadow stack: it returns a `poll` value. Two fibers in one family (`grep | grep`, background jobs) are two
  heap frames; between two calls the family's stack is empty. One shadow stack per family instance is
  therefore sufficient, and native re-entry (family, core, same family) is ordinary stack discipline.
- **No mutable statics.** A family has no writable data or bss and no mutable global besides its stack
  pointer. All state lives in frames charged to the fiber's budget. Gate: writable sections of the linked
  family are empty.
- **Stack bound and guard.** The gate computes a worst-case shadow-stack depth per module from the frame
  constants of function prologues and the call graph; cycles are allowed only through functions with a
  declared depth cap. The slot's stack is twice that bound. Each stack sits above a guard gap at least as
  large as the largest single frame (rule: no frame above 2 KiB). The gap holds a pattern that the core checks
  after family calls in test and fuzz builds and at fiber end in release; a mismatch poisons the instance
  (kernel error, no further exec). An instrumented stack-check build runs in the fuzz slices (U: availability
  of the optimizer pass on the pin; G-B1).
- **Allocator shim.** Families do not link the `alloc` crate and define no global allocator. They use a
  first-party shim crate whose typed wrappers inline to `k.*` calls. Gate: no `__rust_alloc` symbol in a
  family. Its residual size is part of P3 and P8.
- **Waiting on the host.** Only core services wait. A command declares the inputs it needs (operands, stdin)
  in a non-yielding `start`; the core acquires them, including host mounts and lazy files, with its one
  resumable implementation; the command then runs over acquired input. Tree walks (`find`, `ls -R`, `cp -r`,
  `rm -r`, `tar`) use a core walker that calls the family once per entry. The only resumable shape allowed in
  a family is a loop with a saved cursor for fuel yields. This matches the no-partial-output rule of L9b-1
  section 4.1 and removes per-command poll machinery (today `VfsAccess::poll` 8,042 B, `GrepFrame::resume`
  10,519 B, M). G-B1 proves it on `cat` over a host mount and on `grep`.

### 4.4 Cost and benefit (E unless tagged)

Per module: sections 0.4–0.6 KB raw, duplicated library code 0.5–1.0 KB raw (P3). Thirteen modules: 12–20 KB
raw, 5–8 KB gz, inside the family caps. Loader and manifest: about 1,200 B gz, in the eager JS. Benefit:
`P_cold` 87,500 B against 176,000 B for a monolith at the same total; start-up compile of 160 KB instead of
341 KB; file-size family caps.

### 4.5 Security position

- **First-party only, forever.** Family modules are built from this repository and shipped in this package.
  No API loads a third-party wasm module into the kernel's memory; `load-module` accepts only ids of the
  generated directory. Custom commands stay host-side JS (existing contract). This is a MASTER default-deny
  statement and is tested: an unknown id and a foreign file are refused.
- **Not an isolation boundary.** A defect in a family can write any core state (budgets, fd tables, VFS), as
  a defect in the monolith can today. The import allow-list bounds what a family can call, not what it can
  write. The sandbox boundary remains wasm to host and is unchanged: a family has no host import.
- **Gates.** Import allow-list (`k.*` + memory only); no writable statics; stack bound; build-id check.
- **Fuzz and adversarial slices** (MASTER): F-B (hostile sizes through `kapi` container and input calls, deep
  recursion in `re`, stack-guard check) and F-C (new parser: depth, statement size, unterminated constructs).

### 4.6 Rejected alternatives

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
|---|---|---:|---|
| SZ-0a | `size-budget.json`, `tools/size-gate.mjs`, named build, job summary, ratchet and raise checks | 700 | 0; gate in force |
| SZ-0b | `bench.yml`, pinned reference fetch, ratio caps, base-vs-PR comparison | 800 | 0; speed position measured at today's size |
| A1 | `wasm-opt` flags; measure `--icf=all` | 30 | 1.4 KB (M) |
| A2 | Decimal parser in `num`; remove `dec2flt` | 300 | 11.5 KB |
| A3 | `build-std` profile and pin (if OD2) | 80 | 15–20 KB now, 5–8 KB at target |
| A4a | Erased `RawVec`; `KVec`, `KBytes`, `KString`, `KBox`, `KRc` shims | 900 | 14–16 KB |
| A4b | Erased ordered map; `KMap`, insertion map; shared budgets | 900 | 9–11 KB |
| A5 | R3/R4 sweep: `fmt` and panic sites out of non-test code; unicode residue | 1,000 | 8–12 KB (overlaps A3) |
| A6a–c | R2: `Fail` and `MemError` as codes, by area (`syntax`; `fiber`; `cmd` and the rest) | 3 x 1,000 | 10–18 KB (U; A6a measures the rate) |
| A7a | Flat ABI in the kernel: `k_call`, encoder (if OD4) | 1,100 | 18–22 KB |
| A7b | Driver on the flat ABI; canonical codecs out of the default bundle | 1,000 | 4 KB JS |
| A7c | `mono` flavour wiring; differential replay of the committed cases through both ABIs | 700 | 0 |
| A8 | Rule gates of section 7 switched on with today's counts as ceilings | 300 | 0; prevents regrowth |
| A9 | Snapshot experiment in CI; keep or drop | 150 | 0–4 KB |
| B1a | `kapi` surface; family crate layout; link with imported memory and fixed bases; manifest; import allow-list gate | 1,100 | 0 |
| B1b | Host loader, `load-module` request, table wiring; pilot module `dev` | 900 | core −23 KB raw; `P_total` about +1 KB |
| B2 | `re` module: regex engine, `grep` family, `[[ =~ ]]` through the directory | 1,000 | core −64 KB raw |
| B3 | `fmt` module: `printf` and formatting | 600 | core −33 KB raw |
| B4 | `fs`, `txa`, `fmt` (rest), `hash`: the remaining current commands; `VfsAccess` behind `kapi` | 1,100 | core −30 KB raw |
| B5a–c | Shrink `re`, `fmt` and `grep` to their caps (R6, R7, shared number formatter) | 3 x 900 | 20–25 KB |
| C0 | Interpreter spike (6.3) | 1,200 | measured rate; gate G-C0 |
| C1–C2 | Lexer, recursive parser, compiler: full grammar | 2 x 1,200 | — |
| C3–C4 | VM loop, frames, simple commands, pipelines, compound commands, functions, scopes | 2 x 1,200 | — |
| C5–C6 | Parameter expansion operators, arrays, arithmetic, brace, split | 2 x 1,200 | — |
| C7 | Pattern matcher and glob walk (8 KB budget) | 1,000 | glob −26 KB raw |
| C8 | Redirections, fd table, here-documents, process substitution | 1,200 | — |
| C9 | `[[ ]]`, `test`, options, `errexit`, `xtrace`, traps | 1,200 | — |
| C10–C12 | Shell builtins (the content of L6a, written once, on the new VM) | 3 x 1,200 | — |
| C13 | VFS to budget: table-driven `op` | 900 | vfs −21 KB raw |
| C14 | Switch the default to `sh2`; then deletion-only PRs for `kernel/src/fiber/` | 200 + deletions | core −360 KB raw at the switch |
| D* | Command lots resumed under section 10 | per lot | must fit the family caps |

Parallelism: SZ-A slices are independent of each other except A6 after A4. B1 can start after A7a or, if OD4
is refused, immediately. C0 can start as soon as SZ-0a is merged. Commands of section 10.2 can start after G2.

## 10. Command lots from now on

### 10.1 Status

- L9a-1 and L9b-1 (done: `grep`, `head`, `tail`, `wc`, `cut` and the earlier commands): their code moves to
  families in B2–B4 without behaviour change; their oracle cases are the acceptance.
- L5: the slice in review may merge for its parity cases, which become acceptance for SZ-C. No further
  feature lands on `kernel/src/fiber/`.
- L6a (builtins): not started on the current VM; delivered as C10–C12.
- Later command lots (L9a-2, L9b groups, tier 2, tier 3): paused until G2, then resumed per 10.2.

### 10.2 How a command is written

1. It lives in its family crate and calls only `kapi`. It does not name interpreter types. This is what lets
   command lots run in parallel with SZ-C after G2.
2. Options are a `getopt` byte table (R7). Usage, help and diagnostics are packed text (R11).
3. Its state is one frame struct in the shared heap; resume returns a `u32` poll. Rules of L9b-1 section 4.1
   on yielding, work charging, output order and limits stay as written.
4. Rules R1–R13 apply. Helpers used by two families or more move to the core only when the PR shows a net
   saving on `P_total`.
5. Every command PR shows, from the CI table: the command's measured bytes (named build), the family's
   measured size against its cap, the remaining headroom divided by the commands still to write in that
   family, `P_total` projected at parity, and M4 or a command-specific timing against just-bash.

### 10.3 Per-command budget

The family cap is the hard limit. Indicative shares inside a family (raw, E): a filter of `txa`/`txb` 0.8–1.5
KB (`sort`, `diff` up to 4 KB); an `fs` command 0.8–1.5 KB (`ls` 3 KB); `find` 5 KB; `tar` 4 KB with the
inflate/deflate pair at 6 KB. Today's measured commands for comparison (M): `ls` 5,832 B, `basename` 4,144 B,
`env` 3,254 B, `echo` 2,860 B, `cat` 2,803 B, average 5,352 B per command name. The budget therefore asks for
about 3x–4x fewer bytes per simple command than today, which rests on R7 (shared option parsing), R2 and the
`kapi` helpers; G2 measures it on the 12 existing commands before any new command is written.

A command that cannot fit is not merged over the cap. The lot stops and the conductor presents the dossier of
8.2. Each lot spec written after this one carries a "Size and speed position" section with its family cap,
its per-command shares and its speed metric against just-bash.

## 11. Owner decisions

| Id | Decision | Options | Recommendation |
|---|---|---|---|
| OD1 | What the cap measures, and the split | (a) `P_total <= 176,000 B` over every shipped browser file, plus `P_cold <= 86,000 B`, with the tree of section 2; (b) same total, `P_cold <= 69,000 B` (half of the reference's eager entry): needs a further 17 KB gz moved out of the core into lazy interpreter extensions; (c) cap on the cold path only | (a); (b) as a stretch reviewed at G3 with measurements |
| OD2 | Unstable build flags (`build-std`, immediate-abort panics, no location detail) | (a) none, stable only: about 15–20 KB gz more at G1, 5–8 KB gz at target (E); (b) the pinned stable compiler with its unstable switches enabled; (c) a pinned nightly | (b) if the owner accepts unstable switches on the validated compiler; otherwise (a) with A5 done first. (c) changes the compiler binary |
| OD3 | Lazy-loading behaviour | (a) load a family on first use: the first call of a command awaits one fetch and compile; `execSync` needs `await Bash.preload([...])` for the families it uses; (b) eager background preload of every family after construction: no first-call wait, cold transfer equals the total; (c) monolith | (a), plus `preload` and `preloadAll()` options and M1c as a gate |
| OD4 | Amend D2, D3, D13 and D16: flat ABI and split modules in the default package; WIT component kept as the separate `mono` artefact | (a) as described; (b) drop the component artefact until parity; (c) keep the canonical ABI in the default package: about 22–26 KB gz, 13–15 % of the cap (E) | (a) |
| OD5 | Replace the merged L5 interpreter (about 23,100 non-test lines) by the bytecode VM of section 6 | (a) spike C0, then decide at G-C0 on measured bytes; (b) shrink the current interpreter only: core floor about 245 KB gz, `P_total` near 1.0x at parity (E); (c) relax the 0.5x target | (a) |
| OD6 | Content counted in the 176 KB | (a) everything in the tree, including `dev` (analysis, coverage) and `yq` with six formats; (b) ship `dev` in a separate package: frees 2,900 B; (c) reduce the `yq` formats in the default package | (a) until G3; revisit with measurements |
| OD7 | CI benchmark against the pinned reference tarball on GitHub runners, per PR | (a) per PR; (b) nightly and on PRs that touch `kernel/` or `host/`; (c) on `main` only | (a) for the size job, (b) for the speed job if runner minutes matter |
| OD8 | Annex H rewrite | Replace the M6 lines (kernel `<= 1.5 MB` / `700 KB` gz and the five JS budgets) by `size-budget.json` and the ratios of 8.3 | accept with OD1 |
| OD9 | Paused lots | (a) section 10.1 as written; (b) keep delivering commands on the monolith during SZ-A/B | (a): commands written before `kapi` exist would be ported twice |

## 12. Amendments this lot applies once decided

- **D13.** "One kernel component contains every command" becomes: one source tree, two link modes; the default
  package is a core plus family modules sharing one memory. The rationale kept from D13: no copy across
  memories.
- **D2 / D3 / D16.** The WIT contract describes the `mono` component. The default package uses the flat ABI;
  a differential test binds the two.
- **D4.** Unchanged. One host request is added: `load-module`.
- **D6.** Unchanged in substance; `kernel::mem` keeps the single-module rule, with erased internals. Family
  modules allocate only through `kapi`.
- **D22 / Annex H.** Size budgets move to `size-budget.json`; ratio caps of 8.3 are added; the absolute
  targets stay.
- **G6 (syntactic gate).** Extended with R3 and R4.

## 13. Risks

| Risk | Tag | Mitigation |
|---|---|---|
| The interpreter does not reach 104 KB raw | E | spike C0 with a 30 KB subset criterion; gate G-C0 before any further spend |
| Family caps too small for `awk`, `jq`, `yq` | E | G2 measures the achievable rate on `re`, `fmt`, `grep`; the projection line of 8.2 shows any overshoot at the first PR of each family; OD6 options |
| Linker options for shared-memory families unavailable on the pin | U | verified in B1a before any command moves |
| Bytecode VM slower on M3a/M3b than the current VM | U | measured in C0 and every C slice by the ratio gate |
| First-use latency of a family | U | M1c gate; `preload` options |
| Two ABIs to keep in step | E | differential replay in `make check` (A7c) |
| Depth cap of the recursive parser differs from the reference's behaviour | U | oracle cases recorded before the cap is frozen |
| Help and usage text volume at 83 names | `unknown` | counted inside the family caps; packed text; measured at G2 |
