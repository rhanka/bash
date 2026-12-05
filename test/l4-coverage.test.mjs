import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";
import { Instance } from "../host/core/instance.js";
import { enc, internal, module } from "./kt.mjs";

const ALL = [
  "default_value", "assign_default", "error_if_unset", "use_alternative", "pattern_removal",
  "pattern_replacement", "length", "substring", "case_modification", "transform", "indirection",
  "array_keys", "var_name_prefix", "tilde", "word_glob", "word_split",
].map((id) => `bash:expansion:${id}`);

// Every operator once, a `:`-separated assignment tilde, then a fatal `${unset:?done}`.
const SCRIPT = [
  'HOME=/h; x=AbC; r=x; a=(1 2); P_1=9; k="${!a[*]}"; p="${!P_*}"; PATH2=a:~/b',
  'echo ${u:-d} ${v:=e} ${v:+f} ${#x} ${x:0:2} ${x#A} ${x/b/B} ${x^} ${x@Q} ${!r} $v $PATH2',
  "echo ${unset:?done}",
].join("\n");

test("l4 coverage: the 16 bash:expansion:* identifiers are all emitted", async () => {
  const hits = new Set();
  const r = await new Bash({ coverage: { hit: (f) => hits.add(f) } }).exec(SCRIPT);
  assert.equal(r.exitCode, 1);
  assert.equal(r.stdout, "d e f 3 Ab bC ABC AbC 'AbC' AbC e a:/h/b\n");
  assert.equal(r.stderr, "bash: done\n"); // the 3.6.0 snapshot form
  for (const id of ALL) assert.ok(hits.has(id), id);
  const seen = [...hits].filter((h) => h.startsWith("bash:expansion:"));
  assert.equal(seen.length, 16, seen.join(" "));
});

test("l4 coverage: substitutions, globbing and redirect targets keep word_glob / word_split", async () => {
  const hits = [];
  const b = new Bash({ coverage: { hit: (f) => hits.push(f) } });
  const r = await b.exec('echo $(echo a b) > /o; for w in $(cat /o); do echo "$w"; done; echo /o*');
  assert.equal(r.stdout, "a\nb\n/o\n");
  const exp = hits.filter((h) => h.startsWith("bash:expansion:"));
  assert.ok(exp.includes("bash:expansion:word_glob"));
  assert.ok(exp.includes("bash:expansion:word_split"));
});

test("l4 coverage: nothing is emitted when coverage capture is off", () => {
  const { engine } = new Instance(module, internal());
  engine.configure(256n << 20n);
  const shell = engine.Shell.create(engine.Vfs.create(128n << 20n), {
    limits: { profile: "contain", overrides: [] },
    grants: {},
    customCommands: [],
    env: [],
    defaultLayout: false,
    trace: false,
    coverage: false,
  });
  const fiber = engine.Fiber.spawn(shell, undefined, { script: enc(SCRIPT), args: [], env: [], replaceEnv: false, rawScript: false });
  let step;
  do step = fiber.run(10_000n);
  while (step.tag === "out-of-fuel");
  assert.equal(step.tag, "done");
  assert.equal(fiber.takeCoverage(64).length, 0);
  fiber[Symbol.dispose]();
});
