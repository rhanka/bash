// L6b-1 S6 review fix (B3): complete/compopt work is metered prospectively.
// A spec with thousands of repeated `-o` options must hit maxWorkUnits
// (exit 126) instead of performing unmetered quadratic scans in printing,
// compopt editing, or registry deletion.
import assert from "node:assert/strict";
import { test } from "node:test";
import { bash as ktBash } from "./kt.mjs";

/** A test-kernel Bash recording the status and limit name of the last finished run. */
function probed(executionLimits = {}) {
  const last = {};
  const hooks = {
    onEngine({ Fiber }) {
      for (const name of ["run", "resume"]) {
        const original = Fiber.prototype[name];
        Fiber.prototype[name] = function (...args) {
          const result = original.apply(this, args);
          if (result.tag === "done") Object.assign(last, { status: result.val.status, limit: result.val.limitName });
          return result;
        };
      }
    },
  };
  return { bash: ktBash({ executionLimitProfile: "normal", executionLimits }, hooks), last };
}

const manyOpts = (n) => "-o nospace ".repeat(n);
const bigWord = "a".repeat(50000);

test("l6b1-s6 caps: registering thousands of -o options then printing hits maxWorkUnits", async () => {
  // Measured post-fix: registration plus the probe echo costs 1633 units
  // and printing the 4408-byte spec needs 32 more, so 1648 lets
  // registration complete and fails inside printing, before any line.
  const { bash, last } = probed({ maxWorkUnits: 1648 });
  const r = await bash.exec(`complete ${manyOpts(400)}-W w cmd; echo registered; complete -p cmd; echo unreachable`);
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxWorkUnits");
  assert.equal(last.status, "limit-exceeded");
  assert.ok(r.stdout.includes("registered\n"), r.stdout);
  assert.ok(!r.stdout.includes("complete -o"), r.stdout.slice(0, 80));
  assert.ok(!r.stdout.includes("unreachable"), r.stdout);
  const ok = await bash.exec("echo ok");
  assert.equal(ok.exitCode, 0);
  assert.equal(ok.stdout, "ok\n");
});

test("l6b1-s6 caps: compopt editing a huge spec hits maxWorkUnits after registration", async () => {
  const { bash, last } = probed({ maxWorkUnits: 1500 });
  const r = await bash.exec(`complete ${manyOpts(300)}cmd; echo registered; compopt -o nospace cmd; echo unreachable`);
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxWorkUnits");
  assert.equal(last.status, "limit-exceeded");
  assert.ok(r.stdout.includes("registered\n"), r.stdout);
  assert.ok(!r.stdout.includes("unreachable"), r.stdout);
});

test("l6b1-s6 caps: printing a huge spec hits maxWorkUnits before the line is written", async () => {
  // Registration of the 50 KB wordlist now charges its spec copy too
  // (406 units with the probe echo); printing needs about 200 more.
  const { bash, last } = probed({ maxWorkUnits: 500 });
  const r = await bash.exec(`complete -W ${"a".repeat(50000)} cmd; echo registered; complete -p cmd; echo unreachable`);
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxWorkUnits");
  assert.equal(last.status, "limit-exceeded");
  assert.ok(r.stdout.includes("registered\n"), r.stdout);
  assert.ok(!r.stdout.includes("complete -W"), r.stdout.slice(0, 80));
  assert.ok(!r.stdout.includes("unreachable"), r.stdout);
});

test("l6b1-s6 caps: deleting the whole registry hits maxWorkUnits after registration", async () => {
  const { bash, last } = probed({ maxWorkUnits: 500 });
  const r = await bash.exec(`complete -W ${"a".repeat(50000)} cmd; echo registered; complete -r; echo unreachable`);
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxWorkUnits");
  assert.equal(last.status, "limit-exceeded");
  assert.ok(r.stdout.includes("registered\n"), r.stdout);
  assert.ok(!r.stdout.includes("unreachable"), r.stdout);
});

test("l6b1-s6 caps: printing under a generous limit still works", async () => {
  const { bash } = probed({});
  const r = await bash.exec(`complete ${manyOpts(50)}-W w cmd; complete -p cmd; echo rc:$?`);
  assert.equal(r.exitCode, 0, r.stderr);
  assert.equal(r.stdout, `complete ${"-o nospace ".repeat(50)}-W w cmd\nrc:0\n`);
});

test("l6b1-s6 caps: multi-target registration charges the spec copy per target", async () => {
  // The whole script completes at 1015 units with a spec-copy charge per
  // target and at 819 if that charge runs once for both targets (196
  // units saved). 900 sits between the two costs, so hoisting the charge
  // out of the target loop completes the script, prints unreachable and
  // fails this test instead of hitting the limit.
  const { bash, last } = probed({ maxWorkUnits: 900 });
  const r = await bash.exec(`complete -W ${bigWord} firstcmd; echo registered; complete -W ${bigWord} cmd_a cmd_b; echo unreachable`);
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxWorkUnits");
  assert.equal(last.status, "limit-exceeded");
  assert.ok(r.stdout.includes("registered\n"), r.stdout);
  assert.ok(!r.stdout.includes("unreachable"), r.stdout);
});

test("l6b1-s6 caps: repeated compopt toggles on a huge spec hit maxWorkUnits", async () => {
  // Each toggle moves the 50 KB suffix (about 200 units); ten pairs far
  // exceed what option scanning alone would cost under this limit.
  const { bash, last } = probed({ maxWorkUnits: 1200 });
  const toggles = "compopt -o nospace cmd; compopt +o nospace cmd; ".repeat(10);
  const r = await bash.exec(`complete -W ${bigWord} cmd; echo registered; ${toggles}echo unreachable`);
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxWorkUnits");
  assert.equal(last.status, "limit-exceeded");
  assert.ok(r.stdout.includes("registered\n"), r.stdout);
  assert.ok(!r.stdout.includes("unreachable"), r.stdout);
});

test("l6b1-s6 caps: compopt toggles preserve the wordlist under a generous limit", async () => {
  const { bash } = probed({});
  const r = await bash.exec(`complete -W ${bigWord} cmd; compopt -o nospace cmd; compopt +o nospace cmd; compopt -o nospace cmd; complete -p cmd; echo rc:$?`);
  assert.equal(r.exitCode, 0, r.stderr);
  assert.equal(r.stdout, `complete -o nospace -W ${bigWord} cmd\nrc:0\n`);
});

test("l6b1-s6 caps: named deletion before a huge entry charges the shifted registry", async () => {
  // Registration with the probe echo measures about 642 units; deleting
  // `target` must then charge for shifting the 50 KB entry behind it.
  const { bash, last } = probed({ maxWorkUnits: 800 });
  const r = await bash.exec(`complete -W a aaa; complete -W t target; complete -W ${bigWord} big; echo registered; complete -r target; echo unreachable`);
  assert.equal(r.exitCode, 126, r.stderr);
  assert.equal(last.limit, "maxWorkUnits");
  assert.equal(last.status, "limit-exceeded");
  assert.ok(r.stdout.includes("registered\n"), r.stdout);
  assert.ok(!r.stdout.includes("unreachable"), r.stdout);
});
