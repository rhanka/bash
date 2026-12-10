# Lot SZ — Size redesign: half of just-bash at full parity

Design spec (rung 2 amendment plus lot plan), revision 3 after the two spec reviews of PR #83. Sources of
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
| Core wasm | 67,500 | 160,000 + 11,000 snapshot | about 385,000 (E) |
| Family modules, 13 files (2.3) | 74,500 | 181,000 | 12 commands in the monolith |
| Reserve, released only by the owner | 5,000 | — | — |
| **`P_total`** = 29,000 + 67,500 + 74,500 + 5,000 | **176,000** | — | 438,986 |
| **`P_cold`** = 20,000 + 67,500 | **87,500** (0.63x of `JB_EAGER`, indicative) | — | 429,440 |

The gzip caps bind and are in force from G-0 as the owner's stated target; OD1 can only confirm or change
them. Raw values use the ratio 0.41 (P1) and 0.17 for the snapshot (M). Checks, digits shown: core 160,000 x
0.41 = 65,600, snapshot 11,000 x 0.17 = 1,870, 65,600 + 1,870 = 67,470 <= 67,500; families 181,000 x 0.41 =
74,210 <= 74,500; JS 20,000 + 9,000 = 29,000. The tree is an allocation; section 3.2 isolates its risks.

### 2.2 Core wasm: derivation from measured bytes

"Today" is code plus the data the audit attributes to the area (M for code, E for the data split). Parts
that leave the core: regex 37.9 KB, `format` 27.8 KB, analysis and coverage 23.0 KB (88.7 KB), and the 12
commands 53.0 KB. One figure is used everywhere for **today's core without the 12 commands: 956,400 B raw**
(842,900 + 24,800 + 88,700; about 385 KB gz at 0.403). It is above the audit's 944 KB because the command
support code (22.5 KB) stays in the core as `kapi` services. With the commands the column sums to 1,009 KB of
the 1,010 KB file.

| Part | Today raw | Target raw | Factor | Basis |
|---|---:|---:|---:|---|
| Lexer, parser, compiler | 101,000 | 26,000 | 3.9x | section 6; P2 |
| Expansion | 118,500 | 30,000 | 4.0x | section 6; P2 |
| VM, redirections, fd table, builtins, `[[ ]]`, `test` | 264,100 | 45,000 | 5.9x | section 6; P2 |
| Glob and pattern matcher | 35,000 | 8,000 | 4.4x | one matcher; P9 |
| VFS | 35,100 | 12,000 | 2.9x | table-driven `op`; P9 |
| `mem`: allocator, budgets, erased containers | 88,100 | 10,000 | 8.8x | 5.2; P4 |
| `mem` caller shims in the core (argument setup at call sites) | in the line above | 4,000 | — | P4; 17,600 B expected with today's callers (E), fewer call sites after section 6 |
| ABI, glue, wasm sections, module directory | 63,500 | 8,000 | 7.9x | 5.4; P5 |
| `kapi` services: VFS access for commands, input acquisition, `getopt`, number format and parse, export thunks | 37,800 | 12,000 | 3.2x | today `cmd/core` 9,267 + `support` 13,190 + `num` 15,371; P8 |
| Library residue (`core`, `alloc`, `util`, `shell`, `limits`, panic, unicode, `dec2flt`) | 99,800 | 5,000 | 20x | 5.1, 5.3; P16 |
| **Sum without snapshot**: 26 + 30 + 45 + 8 + 12 + 10 + 4 + 8 + 12 + 5 | 842,900 | **160,000** | 5.3x | 65,600 B gz at 0.41 |
| Snapshot segment (compresses to 17 %, M) | 24,804 | <= 11,000 | — | 1,870 B gz; allocation, or dropped (OD12) |

Residue, bottom-up (M today): 50,940 B disappears with A2 and A5 (`fmt` 8,153; `dec2flt` 14,614; unicode
11,248; panic 16,925). The remaining 48,860 B (`core` helpers 25,755, `alloc` 4,814, `util`/`shell`/`limits`
11,164, helpers and `compiler_builtins` 6,658, restore 484) is allocated 5,000 B: it shrinks only with its
callers, so it is an allocation checked at G1 and G3 (P16).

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
- **Name count.** Shipped: 84 names = the 83 names of the study's tier lists (M, study 3.1: 59 + 2 + 22) +
  `curl`. The reference has 85 standard names (owner-given) = kernel-tier names + `xan`, `sqlite3`,
  `html-to-markdown`, which stay absent (D13); `curl` is an opt-in name outside the 85. The study states 82
  kernel-tier names where its lists give 83: one listed name is not a reference standard name (which one:
  `unknown` to this lane). G-0 records the reference's black-box `getCommandNames()` in CI and settles it.
  The budget covers all 84, so the cap is on the conservative side either way.
- **Re-plan trigger T1 (at G2).** Attribution: the 12 commands' bytes in their families **plus** the `kapi`
  service bytes in the core, against today's 53,000 + 22,500 = 75,500 B. The sum must be at most 37,750 B (50
  %), so support code moved into the core earns no credit; `re`, `fmt`, `dev` must be at or under their caps.
  If not, no D lot starts and the tree returns to the owner with the measured rates.
- **Re-plan trigger T2 (every command PR).** The projection of section 8.2 uses measured per-class rates as
  soon as three commands of a class exist. A projection above 176,000 B stops the lot.

## 3. Trajectory and plan dependencies

### 3.1 Trajectory (gzip-9; E, rounded; each gate records the measured value)

| Gate | Content | `P_total` | vs `JB_TOTAL` | `P_cold` | Speed position |
|---|---|---:|---:|---:|---|
| G0 | today, 12 commands | 438,986 (M) | 1.24x | 429,440 (M) | L2 values (M); today `unknown` |
| G1 | SZ-0 + the SZ-A slices that precede DP1, monolith | about 389,000 | 1.10x | about 379,500 | caps of 8.3 hold |
| G1+ | A3 and A7 after DP1, if decided | 357,000–381,000 (table below) | 1.01x–1.08x | `P_total` − 9,500 | caps hold |
| G2 | split, 12 commands in families, `re`/`fmt`/`dev` at cap | about 337,000 | 0.95x | about 291,000 | caps hold; M1c, M2 recorded |
| G3 | new interpreter, 12 commands | about 120,000 | 0.34x | <= 87,500 | new VM not slower than the old one (8.3) |
| G4 | every kernel-tier command | **<= 176,000** | **<= 0.50x** | <= 87,500 | caps hold; M4 per command |

G1 credits only slices merged before DP1 (E, counted once): `wasm-opt` flags 1.4 KB (M); `dec2flt` 11.5;
`mem` 24 (58,500 B raw = 76,100 removed − 17,600 of caller shims); `fmt`/panic/unicode sweep 10;
error-code probe on `syntax` 3. 439 − 49.9 = 389. OD2 and OD4 land after DP1; their expected effect (E) is:

| `P_total` after G1+ | OD4 refused | OD4 accepted (20 wasm + 4 JS) |
|---|---:|---:|
| OD2 refused | 389,000 (1.10x) | 365,000 (1.03x) |
| OD2 accepted (8 beyond the sweep) | 381,000 (1.08x) | 357,000 (1.01x) |

DP1 does not decide on this table. Two unmerged probes run before DP1 and replace the estimates by
measurements: **A3p** (the `build-std` profile built in CI on the tree after A5) and **A7p** (flat encoding of
the full request and outcome set on both sides, replaying the committed L2 cases; kernel and eager-JS deltas
by file size). At parity, refusing OD4 costs about 26 KB gz (0.57x, E) and refusing OD2 about 5–8 KB gz.

### 3.2 Plan dependencies (every load-bearing estimate)

| Id | Estimate | Used in | Measured by | Trigger |
|---|---|---|---|---|
| P1 | wasm gzip ratio 0.41 (today 0.403, M) | raw columns | every PR, per file | a family above 0.45 is re-planned on gzip |
| P2 | new interpreter at about 11 B per line, 101,000 B | 2.2 | G-C0 projection formula (6.4) | projection > 101,000 B: OD5 options |
| P3 | split overhead <= 1,500 B raw per module, including duplicated `core`/`compiler_builtins` code | 2.3, 4.4 | G-B1 on two pilots | > 1,500 B: fewer families or monolith (OD3) |
| P4 | `mem` to 10,000 B + caller shims (17,600 B with today's callers, 4,000 B at target); saving 24 KB gz at G1 | 2.2 | A4a, A4b; shims again at G3 | implementation > 16,000 B or implementation + shims > 34,000 B after A4b: owner table |
| P5 | flat ABI to 8,000 B (saving 20 KB gz + 4 KB JS) | 2.2, JS cap | probe A7p before DP1; A7a, A7b | saving < 12 KB gz: owner table |
| P6 | `build-std` saving 15–20 KB gz now, 5–8 KB at target | 2.2 | probe A3p before DP1; A3 | reported at DP1 |
| P7 | error codes (R2) save 10–18 KB gz over the whole kernel | 5.6 | A6a on `syntax` only (rate per `?` site) | rate reported at DP1 |
| P8 | `kapi` services 12,000 B; family shim near zero | 2.2 | G-B1 formula (9.2); G2 | `kapi_proj` > 12,000 B: G-B1 fails |
| P9 | glob 8,000 B, VFS 12,000 B | 2.2 | C7, C13 | miss: stop, dossier |
| P10 | commands at <= 50 % of today's bytes | 2.3 | G2 (T1) | T1 |
| P11 | core floor 245 KB gz without interpreter work | 1.3, OD5 | recomputed at G1 from measured levers | reported at DP1 |
| P12 | arena pages cost at most +0.5 MB RSS | 4.3 | G-B1 (M5) | > +0.5 MB: smaller stacks or fewer families |
| P13 | first use of a family <= 3 ms on Node | 8.3 | G-B1 (M1c) | miss: preload by default (OD3) |
| P14 | bytecode VM not slower than the frame VM | 8.3 | G-C0 (M3a, M3b) | miss: OD5 options |
| P15 | JS graph to 29,000 B with the loader | 2.1 | A7p, A7b, B1 | only reachable with OD4 (E) |
| P16 | library residue to 5,000 B; snapshot to 11,000 B raw | 2.2 | G1: residue <= 48,860 B (removable part gone); G3: <= 5,000 B; A9 | miss at G1 or G3: owner table; snapshot: OD12 |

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
  declared depth cap. Edges across modules: a `k.*` import or a call into `re` runs on the callee's own stack
  and adds nothing to the caller's bound; a core-walker callback re-enters the calling family and is added as
  an edge from the import to the registered callback, one level deep (the walker never nests callbacks). The
  module graph is acyclic by gate (families, then `re`, then core); `re` never calls back. The slot's stack is
  twice that bound. Each stack sits above a guard gap at least as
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
| Monolith in the default tarball | Same total only with the same interpreter work; cold path equals total. Kept as `mono` and as the fallback of P3. |
| One module per command | 70 modules at P3 cost: 70–105 KB raw (E), over half of the family node. |
| One memory per module, host-mediated ABI | Copies every chunk through JS; one allocator and container set per module (E: 8–10 KB each); rejected by D13 already. |
| Component per family | Needs a component runtime and canonical-ABI copies in the browser package. |
| Position-independent side modules | Dynamic-linking support on the pin is `unverified`; adds indirection. Fixed slots suffice for a closed set. |
| JSPI, recursive kernel calling out | Not available on every runtime of D15 (U); D4 chose inverted control. |
| Commands in host JS | Contradicts WASM-first. |
| Commands in a bytecode DSL | A first-party language and compiler; interpreted inner loops put M4 at risk (E). |

## 5. Shrinking the core: levers

### 5.1 Build levers

| Lever | Saving | Tag | Decision |
|---|---|---|---|
| `wasm-opt --converge --low-memory-unused --zero-filled-memory --strip-producers` | 1.4 KB gz | M, audit 6 | apply (A1) |
| Keep `--no-inline=*` | removing it costs 7.9 KB gz | M, audit 6 | keep |
| `--icf=all` | `unmeasured` | — | measure in A1 |
| `build-std=core,alloc`, immediate-abort panics, no location detail | P6 | E, audit 6 | OD2 |

Trade-off of the last lever: the flags are unstable and need the `rust-src` component. They run either on the
pinned stable compiler with its unstable switches enabled or on a pinned nightly. Flag spellings on the pin
are (U). Without it, 789 panic `Location`s and 71 path strings (15,095 B, M) remain until R4 removes their
sources.

### 5.2 `mem`: type-erased containers (P4)

Measured: 682 functions, 87,588 B; `KVec::try_push` x63, `KMap::try_insert` x13, `KVec::grow_amortized` x32;
every `KVec` holds a `Budget` handle. Design: one erased vector (grow, push slot, insert, drop take element
size and alignment); `KVec<T>` is an inlined shim emitting one call; one erased ordered map with a comparator
pointer, or a sorted vector under 32 entries; containers of one owner share its budget.

### 5.3 Library residue (P6)

| Item | Today (M) | Action |
|---|---:|---|
| `dec2flt` + power-of-five table | 4,305 B code + 10,309 B data (10.3 KB gz) | bounded decimal parser in `num` (A2) |
| `core::fmt` | 8,153 B; 66 `write!`/`format_args!` sites outside tests | R3 (A5) |
| Unicode tables | 2,919 B + 8,329 B data | pulled by `Debug` escapes and panics; gone with R3/R4. Tables that commands need live in their family |
| Panic machinery | 1,830 B + 15,095 B data | R4, then 5.1 |
| Analysis and coverage tables | 13,475 B + 9,569 B | `dev` family |
| `printf` formatting | 27,759 B + 4,810 B | `fmt` family, sharing the number formatter |

### 5.4 Flat ABI in the default package (OD4, P5)

Measured: `abi/exports` 26,255 B without analysis, `glue` 29,387 B, about 7.9 KB of wasm sections; and 52,453
B of `host/core/abi/*.js` source in the browser graph. Design: a few plain exports (`k_call(op, ptr, len)`
and the take functions) and one compact byte encoding with a single encoder and decoder per side. The WIT
remains the contract of `mono`; a differential test replays the committed cases through both.

### 5.5 Snapshot

24,804 B raw / 4,250 B gz (M). A9 measures M1 with and without it. The keep/drop rule is OD12.

### 5.6 Without interpreter work (E; recomputed from measurements at G1, P11)

| Step | Core raw | Core gz |
|---|---:|---:|
| Today, without the 12 commands (2.2) | 956 KB | 385 KB |
| After 5.1–5.4 and R2 (about −209 KB) | about 747 KB | about 301 KB |
| After `re`, `fmt`, `dev` leave (−89 KB) and glob, VFS reach budget (−50 KB) | about 608 KB | about 245 KB |
| Target | 160 KB + 11 KB snapshot | 67.5 KB |

## 6. Interpreter restructuring

### 6.1 Diagnosis (M)

- The parser is an explicit-frame machine (`step_one_frame` 35,193 B, 23 frame kinds; `step_word_dollar` 6,580
  B) although parsing never waits on the host.
- Arithmetic is one resumable function (`eval_arith_core`, 18,964 B) over already expanded text.
- The VM hand-codes one continuation per construct: `step_redirs` 11,674 B, `step_cold_ctrl` 10,636 B,
  `step_simple_cmd` 9,587 B, `step_conditional` 9,248 B, `advance` 8,294 B, `run_assigns` 7,919 B, `apply_op`
  13,772 B, `run_tasks` 7,274 B.
- `Fail` is an enum of 30+ variants with owned payloads, returned by value (byte share: P7).

### 6.2 Two paths, costed (decision OD5 at DP1)

| | Path R: bytecode rewrite | Path I: incremental de-framing |
|---|---|---|
| Content | recursive front end emitting bytecode; one resumable dispatch loop; arena values; error codes | recursive parser and arithmetic on the current AST and VM; R1, R2, R8 applied to the current frames |
| Interpreter bytes (E) | 101,000 B if P2 holds | about 330,000 B: parser 55, expansion 85, VM 190 |
| `P_total` at parity (E) | <= 176,000 B (0.50x) | about 265,000 B (0.75x); `P_cold` about 181,000 B |
| Work (E) | 16–20 slices: about 9,200 new lines, tests adapted, builtins of L6a included; count fixed after C0 | about 6 slices |
| Risk | parity regressions across the L5 corpus; P14 | the cap is missed by design |

### 6.3 Path R design

1. **Front end.** Recursive descent with a depth counter and a per-statement work cap; both return a limit
   result. It compiles one top-level statement at a time and can yield between statements (cursor = source
   offset), so fuel still bounds a `run` slice. A single statement cannot yield mid-parse; its work cap is
   set so that the worst case stays under the fuel slice time (U; F-C measures it). Cap values that differ
   from the reference's observable behaviour are Annex I entries (OD11).
2. **Bytecode.** Chunks in one arena per script and per function; no boxed tree. Source spans are kept for
   diagnostics and function printing. Memory side: live heap after compiling the bench corpus must not exceed
   the current AST's (measured in C0).
3. **One resumable loop.** Operand stack and frame stack in the fiber. Suspension is "save the program
   counter and return". Word expansion is opcodes, so it is resumable without code of its own.
4. **Handlers** are small functions in a table, hot and cold groups; R6 caps their size.
5. **Errors** by code (R2). **D4** is unchanged at the ABI level; its acceptance tests are replayed.

### 6.4 Spike C0 and gate G-C0 (not merged; measurements archived in the PR and in Track)

- **Two stages**, frozen in the spike's branch file before coding. Stage A: simple commands, pipelines, lists,
  `if`, `while`, `for`, assignments, `$name`/`${name}`, quoting, exit status. Stage B adds `$(...)`,
  redirections to VFS files, and at least one construct of every later slice group: one parameter operator and
  one arithmetic form (C5–C6), one `[[ ]]` operator (C9), one builtin with options (C10). The file also
  freezes, per stage, the current-interpreter functions that implement it and the ids of the committed L5
  parity cases it must pass (at least 120 at stage B, all green).
- **One byte basis: code + data by file delta.** `D(x)` = file bytes of a build with interpreter `x` minus
  file bytes of the same build with a stub interpreter. `S_A`, `S_B` = `D` of the spike at each stage.
  `W_full` = `D` of the current interpreter (M at spike time; 466,129 B of code today plus its data). A
  function list has no file delta, so its code bytes are scaled by the measured code-to-delta factor of its own
  build: `W_A`, `W_B` = list code bytes x `W_full` / 466,129; `F` (dispatch loop, frames, arena, emitter) =
  list code bytes x `S_B` / code bytes of the spike. The uniform data share is an assumption (E), reported.
- **Projection.** `projected = F + (S_B − F) × W_full / W_B`, compared with the 101,000 B code + data budget.
- **Validity of the extrapolation.** `W_A >= 0.15 × W_full` and `W_B >= 0.30 × W_full`; the same formula
  applied at stage A must predict the measured `S_B` within ±15 %. Otherwise the projection is void and the
  spike is extended before G-C0 is judged. Linearity beyond stage B stays (U): the cumulative caps of 9.3
  carry it slice by slice and stop SZ-C on the first miss.
- **Exit criteria.** `projected <= 101,000 B`. Speed, from the bench job run on the spike build with the
  base-commit judges of 8.1, for the workloads inside stage B (M1, M2, M3a, M3b, M5): each passes the
  three-part rule of 8.3, and M3a, M3b are <= 1.00x of the current VM on the same commit. Live heap after
  compile <= 1.00x. Commands: the spike calls `echo`, `cat` and `grep`, unmodified, only through a
  command-call interface listed in the branch file (argv, fds, environment, cwd, budget, input and output
  services); the review checks that this list names no interpreter type and is a subset of the service list
  of 4.2, so that commands are not ported twice.

## 7. Coding rules (gates on the named build; they apply to every later lot)

| Rule | Pattern found (M) | Rule and gate |
|---|---|---|
| R1 | Generics per element type: `mem` 682 functions | Generics are shims over erased code. Gate: a generic with more than 4 instances above 64 B fails. |
| R2 | `Fail` with owned payloads returned by value | A 16-bit code; detail text in one fiber slot; `MemError` shares the space. Gate: `size_of::<Result<(), Fail>>() <= 4`. |
| R3 | `core::fmt`: 8,153 B, 66 sites | No `write!`, `format_args!`, `{:?}`, `Debug` derive outside tests. Gate: no `core::fmt` symbol. |
| R4 | 1,701 `unwrap/expect/assert/panic` matches (tests included); 789 `Location`s | None in non-test code. Gate: panic call sites only decrease; end value at G3: at most 10, each listed. |
| R5 | `dec2flt` | Floats through `num`. Gate: no `dec2flt`/`flt2dec` symbol. |
| R6 | 18 functions above 6.5 KB | Only the VM loop is resumable. Gate: no function above 6,000 B; exception list of at most 3 entries at G3, each with an expiry gate. |
| R7 | `cmd_grep::parse_args` 6,387 B | One `getopt` interpreter in the core; a command supplies a byte table. |
| R8 | Wide values moved by value | Above 16 B: by reference or arena index. No shadow-stack frame above 2 KiB (4.3). |
| R9 | String comparison chains | One sorted-table lookup to an id; dispatch on small integers. |
| R10 | Drop code for owned trees | Arenas with bulk release. Gate: `drop_in_place` instances only decrease; end value at G3: 20 % of the SZ-0a count. |
| R11 | Tables of `&'static str` | Packed blobs with 16-bit offsets, generated. |
| R12 | Iterator chains and closures in cold code | Plain loops; covered by R1. |
| R13 | Long import/export names (export section 3,943 B) | Short names inside the package. |

Every PR touching `kernel/` reports bytes per area, the 15 largest functions and bytes per non-test line of
the changed modules; above 14 B per line needs a reviewer note.

## 8. Gates

### 8.1 Integrity of the gates

- **CI only.** Size and speed gates run in GitHub CI. The bench refuses to run outside a GitHub-hosted runner
  (`GITHUB_ACTIONS` and runner-environment checks). Gate evidence is a CI run, never a number typed in a PR.
- **Base-commit judges.** The workflow takes `size-budget.json`, the gate scripts, the bench workloads with
  their expected outputs, and `tools/pins.json` from the **base** commit. A PR cannot weaken the gate, edit
  the oracle outputs or change the reference pin that judge it; such changes take effect for later PRs only.
- **Protected paths.** `size-budget.json`, `tools/size-gate.mjs`, `tools/pins.json`,
  `tools/fetch-tools.mjs`, `bench/**`, `.github/workflows/**` and the bench oracle outputs require owner
  review (OD13).
- **Reference tooling.** The pinned 3.6.0 tarball is fetched in CI into the git-ignored `tmp/bench-engines/`
  by hash. It is test tooling under the zero-dependency rule (measurement authority of D22), executed as a
  black box; no lane reads it (D20).

### 8.2 Size gate (job `size`, in `make check`)

- **Initial caps (SZ-0a).** Existing artefacts: the value measured on the base commit. Nodes not yet built:
  the caps of section 2.
- **Ratchet (report only).** The gate prints the lower cap for any node more than 0.5 % under it; lowering it is
  optional. The no-growth rule below already blocks silent use of cap slack (amended 07/12 by the SZ-0a review).
- **No growth.** A slice that increases `P_total`, `P_cold` or any node fails. Infrastructure that adds bytes
  merges in the same PR as a saving that offsets it. One exception, not a growth allowance: a family that flips
  from unbuilt to built is a new node, and the growth it adds to its derived ancestors (families, `P_cold`,
  `P_total`) by exactly its measured gz is allowed without a decision, provided every node stays within its cap.
- **Raise.** A cap increases only if `size-budget.json` carries a `raise` record `{decision, node, bytes}`
  whose Track decision id resolves, through the `track` CLI, to an owner decision **already present on the
  base branch**, recorded outside and before the PR. The decision carries the node id and the bytes; the gate
  requires exact equality with the record and with the cap increase of that node, and an id authorizes one
  raise only. A raise record whose decision is already in the base raise history was consumed by the PR that
  merged it: it is reported and ignored, never validated, so an ordinary PR neither clears it nor fails on it,
  and only a new record is checked. The raise travels in the PR whose code needs it: that PR may grow the
  named node and every derived ancestor of it by at most the decided bytes, and may raise each such cap by at
  most those bytes (amended 07/12: a raise-only PR deadlocked the follow-up code PR; amended fix6: the bytes
  propagate up the budget DAG instead of net cap deltas). Moving bytes between nodes and releasing the reserve
  follow the same rule.
- **Dossier for a raise.** Bytes asked and why; alternatives that fit; ratios to `JB_TOTAL` and `JB_EAGER`
  before and after; the speed table of the same commit.
- **Projection, three states.** `P_total` at parity = measured JS + measured core + for each family: measured
  bytes + for each name not yet merged, the larger of its allocated share and the measured mean of its class
  (simple, medium, heavy; classes fixed in `size-budget.json`). `fail`: above 176,000 B. `pass`: at or under
  it **and** every class has three merged samples or no name left. Otherwise `unproven`: the table lists the
  names still on an allocated share. `unproven` never satisfies a gate of 8.4; before G2 the projection is
  reported only, since no command is yet measured under the new rules.
- **Rule gates** of section 7 and of 4.5, on the named build.

### 8.3 Speed gate (workflow `bench.yml`, every PR touching `kernel/`, `host/`, `tools/` or manifests)

Annex H protocol; ours at the PR, ours at the base and the reference run interleaved in one job. A metric
passes only if **all three** hold: (a) ratio to the reference on the runner <= ratio cap; (b) ours <= the
absolute target, unconditionally; (c) no regression against the base beyond the Annex H rule. Validity is
per metric: the reference's value for that metric on the runner must be within 0.6x–1.25x of its recorded
value (Annex H; for M1b, M1c and M1d the G-0 baseline). An invalid metric voids the run; a void run is
rerun, at most three times, and is never a pass. Runners persistently outside the band go to the owner
(OD7); the absolute targets are not waived.

| Metric | Ratio cap (Annex H target / reference) | Absolute target | L2 (M) |
|---|---:|---:|---:|
| M1 Node cold start | 0.21x | 25 ms | 0.19x |
| M2 warm `new Bash()`, with zero and with two families loaded | 0.54x | 0.20 ms | not in L2 table |
| M3a `echo hi` | 0.20x | 0.070 ms | 0.13x |
| M3b 1,000-iteration loop | 0.20x | 1.5 ms | — |
| M4 `grep -c` / `sed` / `awk` / `sort`, 10k lines | 0.18x / 0.11x / 0.13x / 0.43x | 2 / 8 / 8 / 4 ms | — |
| M5 RSS delta | 0.28x | 10 MB | 0.12x |
| M1c: Node, first exec of a command from an unloaded family in a warm shell, load included (new) | 0.50x of max(reference's first exec of that command in a warm shell, 6.0 ms) | 3.0 ms | — |
| M1b: browser cold start, headless Chrome for Testing: time to first `echo`; bytes transferred must equal `P_cold` (new) | 0.50x, provisional | set at G-0 (OD14) | — |
| M1d: browser, first `grep` in a started shell: fetch + compile of `re`; bytes transferred must equal the family file (new) | 0.50x of max(reference, floor set at G-0), provisional | set at G-0 (OD14) | — |

The browser metrics use a first-party local server (Node built-ins) with a fixed 20 ms latency per request
and a 5 Mbit/s rate, so fetch time follows bytes. M1d is measured on the monolith until B1 exists (zero extra
fetch) and on the split from G-B1. OD14 freezes the absolute values and floors on the G-0 baseline before
either spike is judged. SZ-0b records today's values first. A cap already breached at 1,010 KB is listed as
an open breach that G1 must close. At G3 the new VM must also satisfy M3a and M3b <= 1.00x of the old VM on the same commit.

### 8.4 Gate sequence (a miss stops the next stage; only an owner decision restarts it)

| Gate | Condition |
|---|---|
| G-0 | SZ-0a and SZ-0b merged; baseline table published; reference name list recorded; OD14 values frozen |
| G-B1 | link spike exit criteria (9.2) |
| G-C0 | interpreter spike exit criteria (6.4) |
| G1 | SZ-A neutral levers merged and ratcheted; probes A3p and A7p measured; residue check P16; open speed breaches closed |
| DP1 | owner decides OD2, OD3, OD4, OD5 on measured tables only: G1, A3p, A7p, G-B1, G-C0 |
| G2 | split merged; trigger T1 satisfied; M1c and M2 under cap |
| G3 | new interpreter default; core <= 67,500 B gz; `P_cold` <= 87,500 B; rule end values reached |
| G4 | every kernel-tier command; `P_total` <= 176,000 B; all speed caps |

## 9. Slices

### 9.1 Rules

- One PR per slice, at most 1,200 changed lines, commits of at most 150 lines, measured delta from CI.
- Counting rule (OD15): a file moved with less than 5 % content change counts its changed lines only;
  deletion of whole files is not counted, in at most three deletion PRs, for `kernel/src/fiber/` only.
- No slice grows a cap (8.2). During SZ-C the unshipped `sh2` build has a cumulative raw cap per slice.
- Spikes are not merged.

### 9.2 Spike B1 and gate G-B1 (parallel with C0)

Pilots, built from the current sources: `dev`; `re` with the regex engine and `grep`, also serving
`[[ =~ ]]` from the core through the directory; `fs` with `cat` and `ls -R` (walker callback); and a
test-only family `tp`, never shipped, that calls `re` as a library from another family and every `k.*`
function the other pilots do not use. Exit criteria, all measured in CI:

| Item | Criterion |
|---|---|
| Link | imported memory, fixed slot base and per-module stack size on the pinned 1.96.0 toolchain. If a second Rust target is needed, it is named in `rust-toolchain.toml` of the spike, installs and builds in the GitHub job from an empty cache, and two CI builds give byte-identical family files; otherwise the criterion fails |
| Coverage | every name of the `k.*` allow-list is imported by a pilot and executed by a test; the gate lists any name that is not |
| Binding | `k.*` imports bound to core exports with no JS function; table growth and fixed-type `call_indirect` work |
| Memory | arena inside the initial memory; snapshot restore and `memory.grow` leave slots intact |
| Bytes: overhead | for each shipped pilot `m`: `overhead(m) = file(m) − A(m)` <= 1,500 B raw (P3), where `A(m)` is the code and attributed data, in the monolith named build of the same commit, of the functions `m` contains; functions that exist only in the split count as overhead |
| Bytes: `kapi` | `kapi_proj = B + rho x 37,800` <= 12,000 B (P8). `B` = split core file − monolith file + sum of `A(m)` (export thunks, sections, lost inlining). `rho` = bytes of the spike's input-acquisition and `getopt` services, written under R1–R13, over today's bytes of the frozen list of functions they replace (`VfsAccess`, `support/inputs`, `cmd_grep::parse_args`) |
| Bytes: total | `P_total` of the spike <= monolith + 2,000 B gz |
| Call cost | M4 `grep -c` in split <= 1.05x of the monolith on the same commit |
| Start | M2 with two families <= cap; M1c <= 3.0 ms on Node; instantiate per family <= 0.05 ms median (P13) |
| RSS | M5 <= monolith + 0.5 MB (P12) |
| Model | `cat` on a host mount, `grep | grep`, `ls -R` and `[[ =~ ]]` pass through the models of 4.3; stack bound computed with the callback edge; guard check fires on a forced overflow |
| Skew | a family with a different build id is refused |
| Browser | the pilot passes in headless Chrome for Testing; other engines `unverified` (OD9) |

### 9.3 Slice table (savings: gzip on `P_total`, E until measured)

| Slice | Content | Lines (E) | Saving |
|---|---|---:|---|
| SZ-0a | `size-budget.json`, `tools/size-gate.mjs`, named build, summary table, ratchet, raise and base-commit rules | 800 | gate in force |
| SZ-0b | `bench.yml`, pinned fetch, three-part speed rule, M2/M1b harness, reference file sizes | 900 | baseline measured |
| B1 spike | 9.2 | 1,200 | G-B1 |
| C0 spike | 6.4 | 1,200 | G-C0 |
| A1 | `wasm-opt` flags; measure `--icf=all` | 30 | 1.4 KB (M) |
| A2 | decimal parser in `num`; `dec2flt` removed | 300 | 11.5 KB |
| A4a | erased vector; `KVec`, `KBytes`, `KString`, `KBox`, `KRc` shims | 900 | 14 KB |
| A4b | erased ordered map; shared budgets | 900 | 10 KB |
| A5 | R3/R4 sweep outside `kernel/src/fiber/` | 800 | 6–10 KB |
| A6a | R2 on `syntax` only: rate probe (P7) | 900 | about 3 KB |
| A8 | rule gates on, today's counts as ceilings | 300 | prevents regrowth |
| A9 | snapshot measurement | 150 | 0–4 KB (OD12) |
| A3p, A7p | unmerged probes for OD2 and OD4 (3.1) | 80; 1,200 | measured evidence for DP1 |
| — | **G1, then DP1** | | |
| A3 | `build-std` profile (if OD2) | 80 | 8 KB beyond A5 |
| A7a–c | flat ABI: kernel; driver and removal of canonical codecs; `mono` wiring and differential replay (if OD4) | 3 x 1,000 | 20 KB + 4 KB JS |
| B1a | `kapi`, shim crate, family layout, link, manifest, allow-list and static gates | 1,100 | 0 (unshipped until B1b) |
| B1b | loader, `load-module`, table wiring, `dev` family; merges after A7b or carries its own offset | 900 | <= 0 by rule |
| B2a | regex engine into `re`; `[[ =~ ]]` through the directory | 900 | core −38 KB raw |
| B2b | `grep` family into `re` on the input model | 900 | — |
| B3 | `fmt`: `printf` and formatting | 700 | core −33 KB raw |
| B4a | `fs`: `cat`, `ls` | 600 | — |
| B4b | `txa`: `head`, `tail`, `wc`, `cut` and the slice/count support | 800 | — |
| B4c | `fmt` rest (`basename`, `env`), `hash` (`hash.rs`, `base64.rs`), in-core `echo`, `pwd` | 700 | — |
| B5a–c | `re`, `fmt`, `grep` to their caps (R6, R7) | 3 x 900 | 20–25 KB |
| F-B | fuzz and adversarial tests of `kapi`, `re` recursion, stack guard | 700 | 0 |
| — | **G2** | | |
| C1–C2 | front end, full grammar; cumulative `sh2` cap 26,000 B | 2 x 1,200 | — |
| F-C | parser fuzz: depth, statement size, unterminated input; worst-case parse time | 700 | 0 |
| C3–C4 | VM loop, commands, pipelines, compound commands, functions, scopes; cap 46,000 B | 2 x 1,200 | — |
| C5–C6 | parameter operators, arrays, arithmetic, brace, split; cap 76,000 B | 2 x 1,200 | — |
| C7 | pattern matcher and glob walk; own cap 8,000 B | 1,000 | glob −27 KB raw |
| C8 | redirections, fd table, here-documents, process substitution; cap 83,000 B | 1,200 | — |
| C9 | `[[ ]]`, `test`, options, `errexit`, `xtrace`, traps; cap 89,000 B | 1,200 | — |
| C10–C12 | shell builtins (L6a content, written once); cap 101,000 B | 3 x 1,200 | — |
| C13 | VFS to 12,000 B | 900 | vfs −23 KB raw |
| C14 | default switch; up to three deletion PRs | 200 | core −360 KB raw |
| — | **G3** | | |
| D* | command lots, each with its own spec and slice table (section 10) | per lot | inside family caps |

The C rows describe path R; their count is fixed after C0 (16–20, section 6.2). Under path I they are
replaced by about six de-framing slices and G3/G4 are re-planned with the owner. B2–B5 port commands to the
input model of 4.3 through `kapi`, which G-C0 shows to be independent of the interpreter.

## 10. Command lots from now on

- **Status.** L9a-1/L9b-1 commands move to families in B2–B4; their oracle cases are the acceptance. The L5
  slice in review may merge for its parity cases; no further feature lands on `kernel/src/fiber/`. L6a is
  delivered inside SZ-C. Later command lots resume after G2 (families whose dependencies exist) and G3.
- **How a command is written.** In its family crate; `kapi` only; no interpreter type; no writable static;
  inputs declared in `start`; options as a `getopt` table; texts packed; state in one heap frame; at most one
  cursor loop for fuel; rules R1–R13 and the L9b-1 section 4.1 rules on work, output order and limits.
- **What each command PR shows** (from the CI table): its bytes in the named build; its family against the
  cap; the remaining headroom per name still to write; `P_total` projected at parity; its timing against
  just-bash (M4 or a command-specific workload).
- **Per-command budget.** The family cap is the hard limit. Indicative shares (E): a text filter or `fs`
  command 0.8–1.5 KB raw; `ls` 3 KB; `sort`, `diff` up to 4 KB; `find` 5 KB; `tar` 4 KB plus 6 KB for
  inflate/deflate. Measured today (M): `ls` 5,832, `basename` 4,144, `env` 3,254, `echo` 2,860, `cat` 2,803.
  The shares assume trigger T1 (at most 50 % of today's bytes). `sed`, `awk`, `jq`, `yq` have no measured
  basis; each of their lots starts with a one-slice measurement on a subset before the rest is scheduled.
- **A command that cannot fit** is not merged. The lot stops; the conductor presents the dossier of 8.2. Every
  later lot spec carries a "Size and speed position" section: family cap, shares, speed metric.

## 11. Owner decisions

**Decided by the owner on 07/12** (native question, with the just-bash comparison): OD1 (a), OD7 (a), OD13 approve, and OD18 (a) (the command pause, decided earlier the same day). The owner also approved starting the measurement-only slices SZ-0a and SZ-0b once this spec merges. The other decisions stay open: OD2 and OD4 at DP1, OD14 on the G-0 baseline table.

| Id | Question | Options | Recommendation |
|---|---|---|---|
| OD1 | Confirm what "half" measures (in force from G-0 as (a) until changed) | (a) `P_total` <= 176,000 B over the browser graph and `P_cold` <= 87,500 B, tree of 2.1, Node/agent JS kept under Annex H; (b) same with `P_cold` <= 69,000 B; (c) cold path only | (a); revisit (b) at G3 |
| OD2 | Toolchain additions: unstable build flags with `rust-src`, and a second Rust target for families if G-B1 needs it | (a) none: +5–8 KB gz at target; (b) pinned stable compiler with unstable switches; (c) pinned nightly; second target: yes / no (no = monolith) | (b) and the second target if required; decided at DP1 on A3p and G-B1 measurements |
| OD3 | Split with lazy loading, or monolith? | (a) families loaded on first use; (b) families, all preloaded in the background; (c) monolith: `P_cold` = `P_total` | (a) if G-B1 passes, with `preload([...])` and `preloadAll()` |
| OD4 | Flat ABI in the default package; WIT component as a separate `mono` package (amends D2, D3, D13, D16)? Asked at DP1 with the A7p measurement | (a) yes; (b) yes, and suspend the component until parity; (c) keep the canonical ABI: about +26 KB gz, 0.57x at parity (E) | (a) |
| OD5 | Interpreter: rewrite or de-frame? Asked at DP1 with G1 rates and the C0 projection | (R) bytecode rewrite: 16–20 slices, 0.50x if P2 holds; (I) incremental: about 6 slices, about 0.75x (E); (c) relax the target | none before DP1; (R) if `projected <= 101,000 B` and the speed criteria pass |
| OD6 | What counts in the 176 KB? | (a) everything in 2.3, including `dev`, `net` and `yq` with six formats; (b) `dev` in a separate package (−2,450 B); (c) fewer `yq` formats in the default package | (a) until G3 |
| OD7 | CI spend: size job on every PR, speed job on every PR touching kernel, host, tools or manifests, with the pinned reference tarball | (a) approve; (b) owner supplies another runner | (a) |
| OD8 | Annex H: replace only the M6 kernel line by `size-budget.json` and add the ratio caps of 8.3; JS budgets stay | accept / amend | accept with OD1 |
| OD9 | Which runtimes gate the split (imported memory, table mutation)? | (a) Node >= 22 and Chrome for Testing gated, others documented `unverified`; (b) add a second browser engine to CI | (a) now; (b) before release |
| OD10 | Parity denominator: we ship 84 names (83 listed + `curl`); the reference's 85 = kernel-tier names + 3 absent (`xan`, `sqlite3`, `html-to-markdown`); the study's 82 vs 83 is settled by the black-box name list at G-0 | confirm / change | confirm; all 84 stay inside the 176 KB |
| OD11 | Parser caps (nesting depth, single-statement work) may differ from the reference: allowed as Annex I entries? | (a) yes, values from F-C and oracle cases; (b) no: path R must match the reference on deep input | (a) |
| OD12 | Snapshot segment (4,250 B gz today) | (a) drop it whenever M1 stays under its cap without it; (b) keep it if it saves at least 1 ms of M1 | (a) — **decided (a)**: A9 measured M1 at 17.2 ms without it (cap 25 ms); the shipped build now carries none (−4,900 B gz of the graph) |
| OD13 | Gate protection: owner review required on the protected paths of 8.1, and raises only by a Track decision already on the base branch | approve / amend | approve |
| OD14 | Browser caps M1b and M1d and the M1d floor: provisional 0.50x of the reference | freeze ratios, absolute values and floor on the G-0 baseline, before either spike is judged | owner sets the values on the baseline table |
| OD15 | Line-counting rule of 9.1 for moves and whole-file deletions | approve / every PR counts all lines (B2–B4 and C14 split further) | approve |
| OD16 | `execSync` with lazy families: it fails with a typed error unless the family was preloaded | (a) accept this behaviour change; (b) `precompile()` preloads every family, so `execSync` never changes | (b) |
| OD17 | Module integrity | (a) build-id equality and content-hashed names; (b) add a SHA-256 check per module at load (JS bytes and time); (c) leave to the bundler | (a) |
| OD18 | Paused lots | (a) as in section 10; (b) keep writing commands on the monolith now | (a): commands written before `kapi` are ported twice |

## 12. Amendments applied once decided

- **D13.** One source tree, two link modes; default tarball = core + first-party families in one memory.
- **D2 / D3 / D16.** The WIT contract describes `mono`; the default package uses the flat ABI; a differential
  test binds them.
- **D4.** Unchanged; one host request added (`load-module`, closed id set).
- **D6.** `kernel::mem` keeps the single-module rule with erased internals; families allocate through `kapi`.
- **D15.** `precompile()` semantics per OD16; families instantiated per store.
- **D22 / Annex H.** M6 kernel line replaced by `size-budget.json`; ratio caps, M1b, M1c added; JS budgets and
  absolute targets stay.
- **Annex I.** Parser caps, if OD11 (a).
- **G6.** Extended with R3 and R4.

## 13. Risks

| Risk | Tag | Control |
|---|---|---|
| Interpreter above 101,000 B | E (P2) | G-C0 formula; cumulative caps in C; OD5 |
| Family allocations too small (`awk`, `jq`, `yq`, `sed` unmeasured) | E (P10) | T1 at G2; T2 projection; subset measurement first; OD6 |
| Shared-memory link or its costs fail | U (P3, P8, P12, P13) | G-B1 before any production split slice; fallback monolith |
| A family defect corrupts core state | M (design property) | first-party only; static gates; stack bound and guard; fuzz F-B |
| New VM slower | U (P14) | G-C0 and G3 criteria against the old VM |
| Speed already regressed at 1,010 KB | `unknown` | SZ-0b baseline; open breaches block G1 |
| Two ABIs drift | E | differential replay in `make check` |
| Long single-statement parse exceeds a fuel slice | U | statement work cap; F-C |
| Help and usage text volume | `unknown` | inside family caps; measured at G2 |
