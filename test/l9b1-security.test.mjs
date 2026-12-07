// L9b-1 gate 8 (S1): host env non-disclosure and zero foreign imports in kernel.core.wasm.
import assert from "node:assert/strict";
import { join } from "node:path";
import { test } from "node:test";
import { Bash } from "../host/index.js";
import { coreImports, foreignImports, repoRoot } from "../tools/lib.mjs";

test("l9b1 S1 security: env never discloses host process.env unless explicitly passed", async () => {
  const prev = process.env.L9B1_HOST_SECRET_PROBE;
  process.env.L9B1_HOST_SECRET_PROBE = "do_not_leak";
  try {
    const b = new Bash();
    const r = await b.exec("env");
    assert.equal(r.exitCode, 0);
    assert.equal(r.stderr, "");
    assert.ok(!r.stdout.includes("L9B1_HOST_SECRET_PROBE"));
    assert.ok(!r.stdout.includes("do_not_leak"));

    const rExplicit = await b.exec("env", { env: { EXPLICIT_PASS: "yes" } });
    assert.equal(rExplicit.exitCode, 0);
    assert.match(rExplicit.stdout, /^EXPLICIT_PASS=yes$/m);
    assert.ok(!rExplicit.stdout.includes("L9B1_HOST_SECRET_PROBE"));
  } finally {
    if (prev === undefined) delete process.env.L9B1_HOST_SECRET_PROBE;
    else process.env.L9B1_HOST_SECRET_PROBE = prev;
  }
});

test("l9b1 S1 security: kernel.core.wasm has zero foreign imports (G1)", () => {
  const core = join(repoRoot, "dist", "js", "kernel", "kernel.core.wasm");
  const imports = foreignImports(coreImports(core));
  assert.deepEqual(imports, []);
});

test("l9b1 S2 security: head & tail refuse outside-volume and empty/NUL paths as typed (S7)", async () => {
  const b = new Bash();
  for (const cmd of ["head", "tail"]) {
    const r1 = await b.exec(`${cmd} /etc/passwd ../secret ''`);
    assert.equal(r1.exitCode, 1);
    assert.equal(r1.stdout, "");
    assert.equal(
      r1.stderr,
      `${cmd}: /etc/passwd: No such file or directory\n${cmd}: ../secret: No such file or directory\n${cmd}: : No such file or directory\n`,
    );
  }
});

test("l9b1 S3 security: wc and cut reject outside-volume and empty operands safely", async () => {
  const b = new Bash();
  for (const [script, wantErr] of [
    ["wc /etc/passwd", "wc: /etc/passwd: No such file or directory\n"],
    ["cut -c 1 /etc/passwd", "cut: /etc/passwd: No such file or directory\n"],
    ["wc ''", "wc: : No such file or directory\n"],
    ["cut -f 1 ''", "cut: : No such file or directory\n"],
  ]) {
    const r = await b.exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", wantErr, 1], script);
  }
});
