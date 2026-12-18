import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import http from "node:http";
import { join } from "node:path";
import { Duplex } from "node:stream";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { validate } from "../../host/core/net-policy.js";
import { request } from "../../host/node/network.js";

const dir = fileURLToPath(new URL("../cases/l16b-s4", import.meta.url));
const { cases, invalid } = loadCases(dir);
assert.deepEqual(invalid, []);
assert.deepEqual(cases.map(c => c.id), ["l16b-s4/06-hops", "l16b-s4/07-transform"]);

// N9 owns the shell and loopback port. Exercise the real HTTP writer and
// parser here, with an in-memory peer for the five recorded commands.
function peer(t) {
  const paths = [];
  const locations = { "/v1/next": "/v1/ok", "/v1/out": "/other", "/v1/loop": "/v1/loop" };
  t.mock.method(http.Agent.prototype, "createConnection", () => new Duplex({
    read() {},
    write(chunk, encoding, next) {
      const wire = chunk.toString("latin1");
      const [method, path] = wire.split(" ");
      paths.push(path);
      const location = locations[path];
      const lines = [location ? "HTTP/1.1 302 Found" : "HTTP/1.1 200 OK"];
      if (location) lines.push("Location: " + location);
      let body = location ? "" : "ok\n";
      if (path === "/v1/echo") {
        const values = [...wire.matchAll(/^x-demo: (.*)$/gim)].map(m => m[1]);
        body = [method, path, values.join(", "), ""].join("|") + "\n";
      }
      lines.push("Connection: close", "Content-Length: " + body.length, "", body);
      this.push(lines.join("\r\n"));
      this.push(null);
      next();
    },
  }));
  return paths;
}

for (const entry of cases) test(entry.id + " (Node adapter)", async t => {
  const file = join(dir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.fs, {});
  const paths = peer(t);
  const { engine, steps } = entry.obj;
  const policy = validate(engine.network);
  assert.equal(steps.length, snap.steps.length);
  for (const [i, { script }] of steps.entries()) {
    const { exitCode, stdout, stderr, env } = snap.steps[i];
    assert.deepEqual(env, { "?": String(exitCode) });
    const url = script.split(" ").at(-1);
    const header = script.match(/-H '([^:]+): (.+)'/);
    const max = script.match(/--max-redirs (\d+)/);
    const headers = header ? [{ name: header[1], value: Buffer.from(header[2]) }] : [];
    const result = request(policy, { url, headers, maxRedirects: max ? Number(max[1]) : undefined });
    if (exitCode === 47) {
      await assert.rejects(result, e => {
        assert.equal(e.code, url.endsWith("/out") ? "redirect-denied" : "too-many-redirects");
        assert.equal("curl: (47) " + Buffer.from(e.detail) + "\n", stderr);
        assert.equal(stdout, "");
        return true;
      });
    } else {
      const reply = await result;
      assert.equal(reply.status, 200);
      assert.equal(Buffer.from(reply.body).toString(), stdout);
      assert.equal(exitCode, 0);
      assert.equal(stderr, "");
      assert.deepEqual(reply.redirectChain.map(h => [h.status, h.url]),
        header ? [] : [[302, url]]);
    }
  }
  assert.deepEqual(paths, entry.name === "06-hops" ? [
    "/v1/next", "/v1/ok", "/v1/out", "/v1/loop", "/v1/loop", "/v1/loop", "/v1/loop", "/v1/loop",
  ] : ["/v1/echo"]);
});
