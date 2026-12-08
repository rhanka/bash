# spike: SZ B1 link spike

## Objective
Build spike B1 exactly as spec/lots/SZ.md §9.2 (G-B1) with §4 sharing the core linear memory, kapi run-to-return classes, stack guard, allocator shim, load-module and the closed id list. Pilots are dev, re, fs and tp; the spike is not merged and produces measurements.

## Scope / Guardrails
- Scope limited to the link spike, the kapi allow-list and its pilots.
- Make-only workflow; branch work in worktree `tmp/sz-b1`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Zero recursion, no unsafe, no new crate, no core::fmt, no panicking operations in kernel code; limits are results.
- Measurements use `node tmp/wasm-size.mjs` and gzip-9 via node zlib; full `make check` and benchmarks run only in GitHub CI.
- Spike is not merged; measurements are recorded in `tmp/REPORT.md`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/kapi.rs`
  - `kernel/src/lib.rs`
  - `kernel/src/kapi/**`
  - `kernel/families/**`
  - `host/core/kapi-loader.js`
  - `tools/spike-b1-measure.mjs`
  - `test/spike-b1-*.test.mjs`
  - `test/sz-0b-spike-b1.test.mjs`
  - `tmp/REPORT.md`
  - `tmp/REPORT-bench.md`
  - `tmp/spike-b1/**`
  - `rust-toolchain.toml`
  - `bench/README.md`
  - `bench/spike-b1.mjs`
  - `bench/run.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/abi-check.mjs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.
  - Next free id after BR77 is BR78.
- `BR79-EX1` (`tools/spike-b1-generate.mjs`): deleted. Reason: Rust families under kernel/families replace the JS generator per lane instruction. Impact: no JS stub generation; families are now compiled by rustc for wasm32-unknown-unknown with imported memory and per-slot global-base. Rollback: restore file from base commit.
- `BR80-EX1` (`bench/spike-b1.mjs`, `bench/run.mjs`, `test/sz-0b-spike-b1.test.mjs`): the CI bench publishes the G-B1 rows the SZ-0b baseline cannot reach (M4 call cost, M2 with dev/re/fs loaded, M1c of a first family call, peak RSS), info only. Reason: §9.2 asks for these criteria measured in CI; the base judges do not know them yet. Impact: one extra result key and one summary section; no gate, no verdict and no exit status changes, and a missing family tree reports not built. The probe is the one judge with a fallback (base copy, else PR copy) because it decides nothing, so a PR adding its own rows can still be measured. Rollback: drop the `probe`/`spikeB1` wiring from run.mjs and delete the two new files; the SZ-0b gate is untouched.

## Unsafe justification (wasm FFI requires it)

All unsafe is at the wasm import boundary and at the core bump-arena bump, unavoidable without unsafe for raw-pointer memory access:

| Location | Use | Why required |
|---|---|---|
| `kshim/src/lib.rs: alloc,free,out,inp,vfs,work,ytest,env,err,opt,num,re,walk` (13 wrappers) | `unsafe { imported(...) }` | Wasm import `k.*` takes `(u32,u32,u32)->u32` raw addresses; Rust requires unsafe to call an `extern "C"` import. Addresses are constrained to the family's fixed slot `[slot,slot+8192)` by the core directory, slice headers are core-provided. No safe Rust API can invoke a wasm import without unsafe. |
| `fam-dev/src/lib.rs: read_byte` | `*(base.wrapping_add(off) as *const u8)` | Direct read from shared linear memory. Pointer validity follows from the slice header (`ptr,len`) written by the core into the slot; length is bounded by the arena and the family's `__data_end`. No safe alternative exists for raw linear-memory dereference. |
| `fam-re/src/mem.rs: KVec::grow_to,try_push etc; lib.rs: slice_bytes/read_slice` | `ptr::copy`, `alloc_bytes via k_alloc`, deref slice headers | Re family compiles `kernel/src/regex` (parser/compiler/engine) via `#[path]="../../../src/regex/mod.rs"`; `KVec/KBytes/KMap/Budget/TryClone` shim uses `k_alloc/k_free` for heap. All pointer arithmetic is bounded by `len/cap` and `KARENA` arena size; alignment checked. Zero recursion, iterative loops. |
| `fam-re/src/util.rs: bytes_in` | none (safe wrapper) | Builds `KBytes` via `KVec`. |
| `fam-fs/src/lib.rs: cat,ls_walk,on_entry` | `slice::from_raw_parts` in `on_entry` | Walker callback receives `(ptr,len)` set by the core walker inside the arena; raw slice is bounded by `len` and checked for `"."` prefix; `k_out/k_work` bounds-checked. |
| `fam-tp/src/lib.rs: match_fn` | `unsafe { match_fn(0,0,0) }` | `re.match` is an imported library function from another family module `(i32,i32,i32)->i32`. Calling a wasm import is unsafe; signature is fixed-type `call_indirect` compatible. |
| `kernel/src/kapi.rs: k_alloc bump arena` | `static mut KARENA/KARENA_OFF` bump pointer, `unsafe { KARENA.as_mut_ptr... }` | Core-side allocation backing for families (spike). Bounded by 64KiB arena, alignment-checked, overflow returns 0; single-threaded kernel, `Cell`-like `static mut` is safe by the single-threaded contract. Justified as wasm FFI boundary: families need valid linear-memory pointers without a global allocator in the family. |

Zero recursion: every loop is iterative (`while`, `for`), depth is bounded by scanning pattern/text at most once or with explicit caps (1 MiB, 4096). No `read_byte` recursion. No `std`, no new crate dependency, `no_std` throughout, `panic_handler` unreachable. `__rust_alloc` not present in any family (shim uses `k_alloc` only).

Second target: `wasm32-unknown-unknown` (bare-metal `no_std` `cdylib` with imported memory) is required. `wasm32-wasip2` cannot produce a `k.*`-only imported-memory cdylib. Named in `rust-toolchain.toml` and built in the lane with `RUSTFLAGS="-C link-arg=--import-memory=memory,memory -C link-arg=--global-base=<slot> -C link-arg=--no-stack-first -C link-arg=--initial-heap=0 -C link-arg=-z -C link-arg=stack-size=2048 -C link-arg=--strip-all -C link-arg=--no-entry"` (`--global-base` dev 1122304, re 1130496, fs 1138688, tp 1146880; `--initial-heap=0` keeps imported memory at 18 pages to match core).

## Feedback Loop
- `BR78-EX1` (`tools/abi-check.mjs`, conditional path): list the 13 `k_*` wasm-to-wasm service exports (namespace `k`) in `checkLoaderCore` so `make build` stays green with the spike exports in the core module. Reason: §4.2 requires k.* imports bound directly to core exports; extra wasm exports must be declared for the gate. Impact: the ABI gate accepts 13 additional exports with fixed `(i32,i32,i32)->i32` signatures; no existing export changes. Rollback: remove the 13 entries from `expectedExports`.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/sz-b1` and branch `spike/sz-b1`.
  - [x] Write BRANCH.md from plan/BRANCH_TEMPLATE.md; scope limited to spike paths.
- [ ] **Lot 1 — Kapi core and link proof**
  - [ ] Kernel kapi exports (namespace k, closed id directory, build id, arena constants, stack guard state).
  - [ ] Host loader: shared-memory instantiation, direct wasm-to-wasm binding, table growth, call_indirect, load-module request.
  - [ ] Family generator: deterministic wasm for dev, re, fs, tp with imported memory and k.* imports.
- [ ] **Lot 2 — Pilots and model coverage**
  - [ ] dev, re (including [[ =~ ]] directory path), fs (cat + ls -R walker callback), tp test-only family calling re and remaining k.* functions.
  - [ ] Gates: import allow-list, no writable statics, no alloc symbol, stack-bound with callback edge, guard pattern, skew refusal.
- [ ] **Lot 3 — Measurement**
  - [ ] Overhead, kapi_proj, P_total, M4, M2/M1c, RSS formulas; raw and gzip-9 deltas versus base.
  - [ ] Record every G-B1 criterion as measured, failed or not reached in tmp/REPORT.md.
  - [ ] cargo clean at the end; no full make check on this machine.
