# Fix | Secondary dispatch table audit and installation

Branch `fix/audit-secondary-table` starts at commit `321fcd2597`. Audit secondary imports of the registry and dispatch tables, and carry the verified dispatch table name through browser staging and installation.

## Allowed Paths

- `BRANCH.md`
- `tools/lazy/{audit,stage}.mjs`
- `host/core/install.js`
- `test/lazy/{audit,entries,install,pilot-ci}.test.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

None.

## Verification

Check available memory with `free -m`, then run `node --test --test-concurrency=2 test/lazy/*.test.mjs`. Run `BASE_SHA=321fcd25973d4082cf11b793b9951a918c7b90e4 node tools/ci-scope.mjs` for branch scope.
