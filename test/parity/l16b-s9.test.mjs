// Before production linkage, drive the granted handler with the two recorded policies.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import http from "node:http";
import { join } from "node:path";
import { Duplex } from "node:stream";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { bashState, createFacade, getNetworkCommandNames } from "../../host/core/facade.js";
import { validate } from "../../host/core/net-policy.js";
import { nodeLoader } from "../../host/node/load.js";
import { request } from "../../host/node/network.js";

const { Bash } = createFacade(nodeLoader, {}, config => {
  const policy = validate(config);
  return (req, signal) => request(policy, req, signal);
});

const dir = fileURLToPath(new URL("../cases/l16b-s9", import.meta.url));
const { cases, invalid } = loadCases(dir);
assert.deepEqual(invalid, []);
assert.deepEqual(cases.map(c => c.id), ["l16b-s9/13-grant", "l16b-s9/14-timeout"]);

for (const entry of cases) test(entry.id + " (facade and transport)", async t => {
  const file = join(dir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.status, "recorded");
  const { engine, steps } = entry.obj;
  const shell = new Bash(engine);
  const state = bashState(shell);
  assert.equal(state.config().grants.network, true);
  assert.throws(() => shell.execSync(":"), { name: "AsyncCapabilityError" });
  assert.equal(steps.length, snap.steps.length);
  const paths = [];
  t.mock.method(http.Agent.prototype, "createConnection", () => new Duplex({
    read() {},
    write(chunk, encoding, next) {
      const path = chunk.toString().split(" ")[1];
      paths.push(path);
      if (path !== "/v1/slow") {
        const redirect = path === "/v1/out" || path === "/v1/next";
        const result = redirect ? "302 Found" : path === "/v1/error" ? "404 Not Found" : "200 OK";
        const body = redirect ? "" : path === "/v1/error" ? "absent\n" : "ok\n";
        const headers = ["HTTP/1.1 " + result, "Connection: close", "Content-Length: " + body.length];
        if (redirect) headers.push("Location: " + (path === "/v1/out" ? "/other" : "/v1/ok"));
        this.push([...headers, "", body].join("\r\n"));
        this.push(null);
      }
      next();
    },
  }));
  for (const [i, { script }] of steps.entries()) {
    const { stdout, stderr, exitCode } = snap.steps[i];
    if (script === "command -v curl") {
      assert.equal(stdout, "/usr/bin/" + getNetworkCommandNames()[0] + "\n");
      continue;
    }
    const url = script.split(" ").at(-1);
    const result = state.fetchHandler({ url, method: "GET" });
    if (exitCode === 28 || exitCode === 47) {
      await assert.rejects(result, error => {
        assert.equal(error.code, exitCode === 28 ? "timeout" : "redirect-denied");
        assert.equal(stderr, "curl: (" + exitCode + ") " + Buffer.from(error.detail) + "\n");
        return true;
      });
    } else {
      const response = await result;
      if (exitCode === 22) {
        assert.equal(response.status, 404);
        assert.equal(stderr, "curl: (22) The requested URL returned error: 404\n");
      } else if (script.includes("-o kept")) {
        assert.equal(response.url, url.replace(/next$/, "ok"));
        assert.equal(Buffer.from(response.body).toString("base64"), snap.fs["/home/user/kept"].content.base64);
      } else {
        assert.equal(response.status, 200);
        assert.equal(Buffer.from(response.body).toString(), stdout);
      }
    }
  }
  assert.deepEqual(paths, entry.name === "13-grant"
    ? ["/v1/ok", "/v1/out", "/v1/error", "/v1/next", "/v1/ok"] : ["/v1/slow"]);
});
