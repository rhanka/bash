# Bench hooks for SZ B1 (M4/M2/M1c/RSS)

CI bench merged on main defines rebase context. This lane works on current tree per instruction (git read-only).
Workloads hook families:
- M4 grep -c 10k lines: measure re/grep split vs monolith.
- M2 warm new Bash() with 0/2 families.
- M1c first exec of unloaded family.
- RSS delta via process.memoryUsage.

See tools/spike-b1-measure.mjs and host/node/kapi-loader.js.

Planned CI values: see tmp/REPORT.md.
