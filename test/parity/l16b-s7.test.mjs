// Pre-registration wire replay (L16b §4). S9 replays the complete scripts with curl.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";
import { CHUNK, cancelReason, loadExt, runAsync } from "../../host/core/driver.js";
import { serveFetch } from "../../host/core/serve-fetch.js";

const dir = fileURLToPath(new URL("../cases/l16b-s7", import.meta.url));
const enc = (s) => new TextEncoder().encode(s);
const dec = (bytes) => new TextDecoder().decode(bytes);

test("11-wire carries POST data, HEAD, header dump and final URL through the injected handler", async () => {
  const { cases, invalid } = loadCases(dir);
  assert.deepEqual(invalid, []);
  assert.deepEqual(cases.map((c) => c.id), ["l16b-s7/11-wire"]);
  const [c] = cases;
  const path = dir + "/11-wire.snap.json";
  const snap = validateSnapshot(JSON.parse(readFileSync(path, "utf8")), path);
  assert.equal(snap.caseHash, c.hash);
  assert.equal(snap.case, c.id);
  assert.equal(snap.steps.length, c.obj.steps.length);
  const { ext } = await loadExt();
  for (const [i, step] of c.obj.steps.entries()) {
    const args = step.script.split(" ");
    const url = args.at(-1);
    const method = args.includes("-I") ? "HEAD" : args.includes("-X") ? args[2] : "GET";
    const input = enc(args.includes("-d") ? args[args.indexOf("-d") + 1] : "");
    const val = { url, method, headers: [], inputLen: BigInt(input.length), maxResponseBytes: 1024n };
    const epoch = BigInt(i + 1);
    const out = [];
    const fiber = {
      readCallInput: (e, fd, max) => e === epoch && fd === 0 ? input.slice(0, max) : new Uint8Array(),
      pushCallData(e, channel, bytes) {
        assert.deepEqual([e, channel], [epoch, "body"]);
        out.push(dec(bytes));
      },
    };
    const B = {
      limits: { maxStringLength: 1024 }, headroom: 4096,
      async fetchHandler(req) {
        const path = new URL(req.url).pathname;
        const missing = path === "/v1/error";
        const text = path === "/v1/echo" ? req.method + "|" + path + "|-|" + dec(req.body) + "\n"
          : missing ? "absent\n" : "ok\n";
        const headers = [["connection", "close"], ["content-length", String(text.length)], ["content-type", "text/plain"]]
          .map(([name, value]) => ({ name, value: enc(value) }));
        return { url: req.url, headers, status: missing ? 404 : 200, statusText: missing ? "Not Found" : "OK",
          redirectChain: [], body: enc(req.method === "HEAD" ? "" : text) };
      },
    };
    const x = { B, fiber, inst: { call: (fn) => fn(), onPoison() {} }, scopes: new Set(), deadline: performance.now() + 5000 };
    const { outcome } = await runAsync(serveFetch(x, { epoch, req: { val } }, ext, CHUNK, cancelReason));
    assert.equal(outcome.tag, "fetched");
    const h = outcome.val;
    assert.equal(h.url, url);
    const lines = h.headers.map(({ name, value }) => name + ": " + dec(value));
    const prefix = method === "HEAD" || args.includes("-D")
      ? ["HTTP/1.1 " + h.status + " " + h.statusText, ...lines, "", ""].join("\r\n") : "";
    assert.equal(prefix + out.join(""), snap.steps[i].stdout, step.script);
  }
});
