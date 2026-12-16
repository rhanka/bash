import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash, bytesOutput, defineCommand, stdoutAsBytes } from "../host/index.js";

// Round-five B1 (review 138): raw sentinel-pattern bytes in host byte output are
// borne as Latin-1 text on capture pipes, stay raw on byte-kind exec stdout, and
// never decode as a generated lone surrogate through text paths.
test("custom byte output: captured sentinel pattern stays Latin-1, direct bytes stay raw", async () => {
  const rawb = defineCommand("rawb", async () => bytesOutput(Uint8Array.of(0xf5, 0x98, 0x81)));
  const b = new Bash({ customCommands: [rawb] });
  const direct = await b.exec("rawb");
  assert.equal(direct.stdoutKind, "bytes");
  assert.deepEqual([...Buffer.from(stdoutAsBytes(direct), "latin1")], [0xf5, 0x98, 0x81]);
  const captured = await b.exec("v=$(rawb); echo $v; echo rc:$?");
  assert.equal(captured.stdout, "\u00f5\u0098\u0081\nrc:0\n");
  assert.equal(captured.env.v, "\u00f5\u0098\u0081");
  const piped = await b.exec("rawb | cat");
  assert.equal(piped.stdout, "\u00f5\u0098\u0081");
});
