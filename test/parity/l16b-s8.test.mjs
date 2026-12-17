import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

// N8 drives Finish natively with injected wire replies. N9 runs the shell and fixture.
const dir = fileURLToPath(new URL("../cases/l16b-s8", import.meta.url));
const base = "http://127.0.0.1:47301/v1";
const ok = base + "/ok";
const error = base + "/error";
const { cases, invalid } = loadCases(dir);

function recorded(id, scripts) {
  const entry = cases.find(c => c.id === "l16b-s8/" + id);
  const path = join(dir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(path, "utf8")), path);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.equal(snap.status, "recorded");
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.deepEqual(entry.obj.engine.network.allowedUrlPrefixes, [base]);
  assert.deepEqual(entry.obj.steps.map(s => s.script), scripts);
  return snap;
}

const step = (exitCode = 0, stdout = "", stderr = "") =>
  ({ exitCode, stdout, stderr, env: { "?": String(exitCode) } });
const file = text => ({ kind: "file", mode: 0o644, content: { base64: Buffer.from(text).toString("base64") } });

test("l16b-s8/12-output pins all five probes and the complete VFS diff", () => {
  assert.deepEqual(invalid, []);
  assert.equal(cases.length, 2);
  const snap = recorded("12-output", [
    `curl -o result ${ok}`, `curl -O ${ok}`, `curl -D headers -o body ${error}`,
    `curl -sS -f ${error}`, `curl -w '%{url_effective} %{http_code} %{size_download}' ${ok}`,
  ]);
  assert.deepEqual(snap.steps, [
    step(), step(), step(), step(22, "", "curl: (22) The requested URL returned error: 404\n"),
    step(0, `ok\n${ok} 200 3`),
  ]);
  assert.deepEqual(snap.fs, {
    "/home/user/body": file("absent\n"),
    "/home/user/headers": file("HTTP/1.1 404 Not Found\r\nconnection: close\r\ncontent-length: 7\r\ncontent-type: text/plain\r\n\r\n"),
    "/home/user/ok": file("ok\n"),
    "/home/user/result": file("ok\n"),
  });
});

test("l16b-s8/15-failure pins the public socket diagnostic and no writes", () => {
  const snap = recorded("15-failure", [`curl ${base}/closed`]);
  assert.deepEqual(snap.steps, [step(1, "", "curl: (1) fetch failed\n")]);
  assert.deepEqual(snap.fs, {});
});
