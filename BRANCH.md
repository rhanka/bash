# Fix: Set `RUSTC_BOOTSTRAP=1` on A0 `rust-src` locked fetch

## Objective

Fix the first live `size-trials.yml` (`trial=a0`, run `52447549764`) failure: Rust 1.96.0's `lib/rustlib/src/rust/library/Cargo.toml` uses `profile-rustflags`, so `cargo +1.96.0 fetch --manifest-path ... --locked --target wasm32-wasip2` requires `RUSTC_BOOTSTRAP=1`.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths**
  - `BRANCH.md`
  - `.github/workflows/size-trials.yml` (exception `BR454-EX1`)
  - `test/size-trials-ci.test.mjs`
- **Forbidden Paths**
  - Everything else (`tools/**`, `kernel/**`, `host/**`, `package.json`, `LICENSE`, `dist/`).

## Feedback Loop

- **BR454-EX1** (`.github/workflows/size-trials.yml`): First live `trial=a0` run `52447549764` confirmed `$SYSROOT/lib/rustlib/src/rust/library/Cargo.lock` exists on Rust 1.96.0, and failed in 0.9 s only because `profile-rustflags` requires `RUSTC_BOOTSTRAP=1` on the `cargo fetch` step. Adds `RUSTC_BOOTSTRAP=1` scoped exclusively to that single `cargo fetch` command (`--locked --target wasm32-wasip2` preserved; measurement arms remain strictly `--locked --offline`). Rollback: revert the single-line prefix.

## Plan / Todo

- [x] Add `RUSTC_BOOTSTRAP=1` prefix to `cargo +1.96.0 fetch` in `.github/workflows/size-trials.yml`.
- [x] Update assertion in `test/size-trials-ci.test.mjs`.
- [ ] Cross-family review, CI green, merge, and re-dispatch `trial=a0`.
