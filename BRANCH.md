# Feature | Browser Lazy Opt Lot 4b

Transfer the module request mask and epoch through the private split-loader core exports. Preserve the public WIT, generated bindings, and default loader ABI.

## Scope and guardrails

- Branch `feat/lazy-private-carrier`, based on `feat/lazy-park-launch` at `aecabf8c35`, in `tmp/lazy-lot4b-carrier`.
- Assign module bits from `tools/lazy/groups.json`. Install readiness per Wasm instance and lift module waits in the synchronous host binding.
- Use Node built-ins and run the protocol suite only when `free -m` reports more than 8000 MB available. Zero local Rust or Wasm builds, Python, and runtime dependencies. Work stays local to this worktree.

## Allowed paths

- `BRANCH.md`
- `kernel/src/glue/mod.rs`
- `kernel/src/glue/adapt.rs`
- `kernel/src/glue/modules.rs`
- `kernel/build.rs`
- `tools/abi-check.mjs`
- `host/core/abi/binding.js`
- `host/core/abi/split-binding.js`
- `tools/lazy/stage.mjs`
- `test/lazy/protocol.test.mjs`
- `tmp/REPORT-lazy-lot4b.md` (ignored local report)
- `tmp/REPORT-fix-lot4b-zero-eager.md` (ignored local report)

## Forbidden paths

Every other path, including `wit/`, `kernel/src/bindings/`, `kernel/src/fiber.rs`, `host/core/driver.js`, `size-budget.json`, `package.json`, and `.github/workflows/`.

## Conditional paths

None.

## CI gate

Verify default ABI conformance and default registry output against `53127f4688`. Run split-loader kernel tests and a `wasm32-wasip2` split-loader check, retain the incompatible-feature check, and validate the split loader core's three private exports with `tools/abi-check.mjs`.
