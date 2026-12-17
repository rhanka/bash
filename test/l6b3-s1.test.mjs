import assert from "node:assert/strict";
import { test } from "node:test";
import { registryExpectations } from "./registry/index.mjs";

const od = { name: "od", kind: "Standard", flags: ["-A", "-c", "-N", "-t"] };
const network = { name: "curl", kind: "Network", flags: ["--help"] };

test("registry fragments sort command names and preserve each flag order", () => {
  const { standardNames, flagTail } = registryExpectations([[od], [network]]);
  const odIndex = standardNames.indexOf("od");
  assert.deepEqual(standardNames.slice(odIndex - 1, odIndex + 2), ["nl", "od", "paste"]);
  assert.ok(!standardNames.includes("curl"));
  assert.deepEqual(flagTail.slice(flagTail.indexOf("cmd:flag:od:-A"), flagTail.indexOf("cmd:flag:paste:-d")), [
    "cmd:flag:od:-A", "cmd:flag:od:-c", "cmd:flag:od:-N", "cmd:flag:od:-t",
  ]);
  assert.equal(flagTail[flagTail.indexOf("cmd:flag:cut:-d") - 1], "cmd:flag:curl:--help");
  assert.equal(flagTail.at(-1), "cmd:flag:unalias:-a");
});

test("missing fragments and surprise flags differ from the independent expectations", () => {
  const expected = registryExpectations([[od]]);
  const missing = registryExpectations([]);
  const extraFlag = registryExpectations([[{ ...od, flags: [...od.flags, "-v"] }]]);
  assert.notDeepEqual(missing.standardNames, expected.standardNames);
  assert.notDeepEqual(missing.flagTail, expected.flagTail);
  assert.deepEqual(extraFlag.standardNames, expected.standardNames);
  assert.notDeepEqual(extraFlag.flagTail, expected.flagTail);
});

test("registry fragments reject duplicate names, duplicate flags and unknown kinds", () => {
  assert.throws(() => registryExpectations([[od], [od]]), /Duplicate command: od/);
  assert.throws(() => registryExpectations([[{ ...od, name: "cat" }]]), /Duplicate command: cat/);
  assert.throws(() => registryExpectations([[{ ...od, kind: "Custom" }]]), /Unknown command kind: Custom/);
  assert.throws(() => registryExpectations([[{ ...od, flags: ["-A", "-A"] }]]), /Duplicate registry coverage flag/);
  assert.throws(() => registryExpectations([[{ ...od, name: "unalias", flags: ["-a"] }]]), /Duplicate registry coverage flag/);
});
