import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

test("L6a reports every state-coupled builtin", async () => {
  const seen = new Set();
  const bash = new Bash({ files: { "/s": ":" }, coverage: { hit: (f) => seen.add(f) } });
  const r = await bash.exec("declare x=1; typeset y=2; f(){ local z=3; }; f; readonly ro=1; export x; unset y; eval ':'; source /s; . /s; read v <<< x; mapfile -t <<< x; readarray -t arr <<< x; command builtin exec true");
  assert.equal(r.exitCode, 0);
  for (const name of ["declare", "typeset", "local", "readonly", "export", "unset", "eval", "source", ".", "command", "builtin", "exec", "read", "mapfile", "readarray", "true"]) {
    assert.ok(seen.has(`bash:builtin:${name}`), name);
  }
});
