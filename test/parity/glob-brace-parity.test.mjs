import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash, InMemoryFs, MountableFs } from "@sentropic/bash";
import { defineParityTests } from "../../harness/parity/replay.mjs";
import adapter from "../../harness/parity/sentropic-adapter.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));

defineParityTests({
  adapter,
  casesDir: path("../cases/glob-brace-parity"),
  snapshotsDir: path("../cases/glob-brace-parity"),
  exclusions: path("./exclusions.json"),
  reportPath: path("../../tmp/parity-report-glob-brace-parity.json"),
});

// Brace-produced fields glob over a host mount as ordinary words do (resumed host listing).
test("glob-brace-parity: brace fields glob over a host mount", async () => {
  const rows = [
    ["echo /g/k{1,2}*", "/g/k1 /g/k2\n", 0],
    ["a=(/g/k{1,2}*); echo ${#a[@]} ${a[@]}", "2 /g/k1 /g/k2\n", 0],
    ["for i in /g/k{1,2}*; do echo $i; done", "/g/k1\n/g/k2\n", 0],
    ["echo /g/k{1,2}* /g/k{1,2}*[!1]", "/g/k1 /g/k2 /g/k1*[!1] /g/k2*[!1]\n", 0],
    ["f() { echo /g/k{1,2}*; }; f", "/g/k1 /g/k2\n", 0],
    ["echo pre$(echo /g/k{1,2}*)post", "pre/g/k1 /g/k2post\n", 0],
    ["ls /g/k{1,2}*", "/g/k1\n/g/k2\n", 0],
    ["echo /g/{k,a}* /g/a{b,c}; echo /g/k{1,2}$((i++))*; echo $i", "/g/k1 /g/k2 /g/ab /g/ac /g/ab /g/ac\n/g/k10* /g/k21*\n2\n", 0],
    ["shopt -s nullglob; echo /g/z{1,2}* x; shopt -u nullglob; set -f; echo /g/k{1,2}*", "x\n/g/k1* /g/k2*\n", 0],
  ];
  for (const [script, stdout, exitCode] of rows) {
    const host = new InMemoryFs();
    for (const f of ["k1", "k2", "ab", "ac"]) await host.writeFile(`/${f}`, "");
    const fs = new MountableFs({ mounts: [{ mountPoint: "/g", filesystem: host }] });
    const r = await new Bash({ fs }).exec(script);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, "", exitCode], script);
  }
});
