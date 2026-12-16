import { test } from "node:test";
import assert from "node:assert/strict";
import { Bash, bytesOutput, defineCommand } from "../host/index.js";

// Round-six B1 (review 138): a host byte-output triple now reaches a *file* borne as
// Latin-1 text like every other kernel byte store, so no file can hold a raw
// sentinel-pattern triple that a generated lone surrogate would also produce. A
// generated half is the one form that encodes as U+FFFD in a file, a pipe or a
// here-string, while capture and kernel text keep the half itself.
const rawb = () => defineCommand("rawb", async () => bytesOutput(Uint8Array.of(0xf5, 0x98, 0x81)));

test("host byte output round-trips a file as Latin-1 text, never as a lone surrogate", async () => {
  const bash = new Bash({ customCommands: [rawb()] });
  const round = await bash.exec('rawb > /f; v=$(cat /f); echo "$v"');
  assert.equal(round.exitCode, 0);
  assert.equal(round.stdout, "\u00f5\u0098\u0081\n");
  assert.equal(round.stderr, "");
  assert.equal((await bash.exec("wc -c < /f")).stdout, "6\n");
  const direct = await bash.exec("rawb 1>&2");
  assert.equal(direct.stderr, "\u00f5\u0098\u0081");
});

test("a generated lone surrogate takes the U+FFFD byte form in byte sinks", async () => {
  const bash = new Bash();
  const setup = "v=$(IFS=\u{1F600} compgen -W '\u{1F601}\u{1F600}x')";
  assert.equal((await bash.exec(setup + '; echo "$v"')).stdout, "\ude01\nx\n");
  assert.equal((await bash.exec(setup + '; echo "$v" > /f; cat /f')).stdout, "\u{FFFD}\nx\n");
  assert.equal((await bash.exec(setup + '; echo "$v" > /f; wc -c < /f')).stdout, "6\n");
  assert.equal((await bash.exec(setup + '; echo "$v" | wc -c')).stdout, "6\n");
  assert.equal((await bash.exec(setup + '; cat <<< "$v"')).stdout, "\u{FFFD}\nx\n");
});
