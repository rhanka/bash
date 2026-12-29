# Feature: Park resolved launches before fd setup

## Objective

Implement Browser Lazy Opt Lot 4a. The AST VM parks resolved jq and yq launches before command I/O until their readiness bits are installed.

## Scope / Guardrails

- Branch `feat/lazy-park-launch`, based on `53127f4688`, in worktree `tmp/lazy-lot4a-park`.
- Keep `split-loader` opt-in. Use the fixed jq and yq pilot masks. Leave the private JS carrier to Lot 4b.
- Local validation is static only because the checkout volume is below the 50 GB free-space floor. GitHub CI owns the default and split-loader Rust build and test gates.
- Zero Python and runtime dependencies. All new text is in English. No commits or pushes for this implementation.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/Cargo.toml`
  - `kernel/build.rs`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/fd_sched.rs`
  - `kernel/src/fiber/dispatch_tests.rs`
  - `kernel/src/fiber/nested_tests.rs`
  - `kernel/src/glue/adapt.rs`
- **Allowed local report**
  - `tmp/REPORT-lazy-lot4a.md`
- **Forbidden Paths**
  - All other paths, including public WIT, generated bindings, host JS, and CI workflows.
- **Conditional Paths**
  - None.

## Feedback Loop

- The experimental `bc2` interpreter owns a separate host protocol outside Lot 4a. The build script rejects combining it with `split-loader`.

## Plan / Todo (lot-based)

- [x] Confirm branch, base, allowed paths, and resource limits.
- [x] Add readiness masks and park resolved launches before command I/O.
- [x] Validate module replies, resume through the VM, and trap at the public adapter.
- [x] Add feature-gated dispatch and nested tests and complete the static review.
- [ ] Verify default and split-loader builds and tests in GitHub CI.
