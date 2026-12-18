import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadCases, validateSnapshot } from "../../harness/parity/validate.mjs";

// N9 owns the single port and the strict shell replay. The native Body tests
// check the corresponding requests before transport and the cookie file after it.
const dir = fileURLToPath(new URL("../cases/l16b-s6", import.meta.url));
const base = "http://127.0.0.1:47301/v1";
const { cases, invalid } = loadCases(dir);

function check(id, commands, stdout) {
  assert.deepEqual(invalid, []);
  assert.equal(cases.length, 2);
  const entry = cases.find(c => c.id === "l16b-s6/" + id);
  assert.ok(entry);
  const file = join(dir, entry.snapRel + ".snap.json");
  const snap = validateSnapshot(JSON.parse(readFileSync(file, "utf8")), file);
  assert.equal(snap.case, entry.id);
  assert.equal(snap.caseHash, entry.hash);
  assert.deepEqual(snap.engine, { name: "just-bash", version: "3.6.0" });
  assert.equal(snap.status, "recorded");
  assert.deepEqual(entry.obj.engine.network.allowedUrlPrefixes, [base]);
  assert.deepEqual(entry.obj.steps.map(s => s.script), commands);
  assert.deepEqual(snap.steps, stdout.map(text => ({
    exitCode: 0, stderr: "", stdout: text, env: { "?": "0" },
  })));
  return { input: entry.obj.files, fs: snap.fs };
}

test("l16b-s6/09-data pins all seven payload observations", () => {
  const echo = base + "/echo";
  const { input, fs } = check("09-data", [
    `curl -X PATCH -H 'X-Demo: hello' -d a -d b ${echo}`,
    `curl -d @f ${echo}`, `curl --data-raw @f ${echo}`, `curl --data-binary @f ${echo}`,
    `curl -G --data-urlencode 'k=a b' ${echo}`, `curl -T f ${echo}`, `curl -F k=value ${base}/form`,
  ], [
    "PATCH|/v1/echo|hello|a&b\n", "POST|/v1/echo|-|ab\n", "POST|/v1/echo|-|@f\n",
    "POST|/v1/echo|-|a\nb\n\n", "GET|/v1/echo?k=a+b|-|\n", "PUT|/v1/echo|-|a\nb\n\n", "true,true\n",
  ]);
  assert.deepEqual(input, { "/f": "a\nb\n" });
  assert.deepEqual(fs, {});
});

test("l16b-s6/10-meta pins headers and exact cookie jar bytes", () => {
  const { fs } = check("10-meta", [
    `curl -A demo -e ref -b n=blue ${base}/meta`,
    `curl -c cookies ${base}/cookie; cat cookies`, `curl -H 'X-Demo: xy' ${base}/echo`,
  ], ["demo|ref|n=blue\n", "ok\ndemo=green", "GET|/v1/echo|xy|\n"]);
  assert.deepEqual(fs, { "/home/user/cookies": {
    kind: "file", mode: 0o644, content: { base64: Buffer.from("demo=green").toString("base64") },
  } });
});
