import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import http from "node:http";
import { join } from "node:path";
import { Duplex } from "node:stream";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { decide, validate } from "../../host/core/net-policy.js";
import { resolveTarget } from "../../host/node/net-address.js";
import { exchange } from "../../host/node/net-request.js";

const dir = fileURLToPath(new URL("../cases/l16b-s3", import.meta.url));
const { cases, invalid } = loadCases(dir);
assert.deepEqual(invalid, []);
assert.deepEqual(cases.map(c => c.id), ["l16b-s3/04-transport", "l16b-s3/05-size"]);

// N9 owns port 47301 and strict shell replay. Feed the HTTP parser independent
// wire inputs here so every probe exercises the transport without a listener.
function inject(t) {
  const paths = [];
  t.mock.method(http.Agent.prototype, "createConnection", () => new Duplex({
    read() {},
    write(chunk, encoding, next) {
      const path = chunk.toString().split(" ")[1];
      paths.push(path);
      const missing = path === "/v1/error";
      const body = missing ? "absent\n" : path === "/v1/big" ? "x".repeat(64) : "ok\n";
      this.push([
        missing ? "HTTP/1.1 404 Not Found" : "HTTP/1.1 200 OK", "Content-Type: text/plain",
        "Connection: close", "Content-Length: " + body.length, "", body,
      ].join("\r\n"));
      this.push(null);
      next();
    },
  }));
  return paths;
}

for (const entry of cases) test(entry.id + " (transport)", async t => {
  const file = join(dir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.fs, {});
  const { steps, engine } = entry.obj;
  const policy = validate(engine.network);
  assert.equal(snap.steps.length, steps.length);
  const paths = inject(t);
  for (const [i, { script }] of steps.entries()) {
    const url = script.split(" ").at(-1);
    assert.equal(decide(policy, url), policy.allowedUrlPrefixes[0]);
    const target = await resolveTarget(url, policy.denyPrivateRanges);
    const result = exchange(target, { url }, undefined, policy.maxResponseSize);
    const { exitCode, env, stdout, stderr } = snap.steps[i];
    assert.deepEqual(env, { "?": String(exitCode) });
    if (entry.name === "05-size") {
      assert.equal(exitCode, 1);
      assert.equal(stdout, "");
      await assert.rejects(result, error => {
        assert.equal(error.code, "response-too-large");
        assert.equal(stderr, "curl: (1) " + error.message + "\n");
        return true;
      });
      continue;
    }
    const { body, status, statusText, headers } = await result;
    assert.equal(status, url.endsWith("/error") ? 404 : 200);
    assert.equal(exitCode, script.includes(" -f ") ? 22 : 0);
    if (exitCode === 22) {
      assert.equal(stderr, "curl: (22) The requested URL returned error: " + status + "\n");
      assert.equal(stdout, "");
      assert.equal(Buffer.from(body).toString(), snap.steps[2].stdout);
      continue;
    }
    assert.equal(stderr, "");
    let text = Buffer.from(body).toString();
    if (script.includes(" -i ")) {
      const lines = headers.map(h => h.name + ": " + Buffer.from(h.value).toString("latin1")).sort();
      text = ["HTTP/1.1 " + status + " " + statusText, ...lines, "", text].join("\r\n");
    }
    if (script.includes(" -w ")) text += "(" + status + ")";
    assert.equal(text, stdout);
  }
  assert.deepEqual(paths, steps.map(({ script }) => new URL(script.split(" ").at(-1)).pathname));
});
