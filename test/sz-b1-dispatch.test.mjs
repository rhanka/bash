import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { bashState, createFacade } from "../host/core/facade.js";
import { INTERNAL } from "../host/core/instance.js";
import { nodeLoader } from "../host/node/load.js";
import { familyLoader } from "../host/node/kapi-loader.js";

// The facade over the source-tree loader, with the family loader of the Node entry: the same modules the
// shipped bundle is built from, without depending on `dist/` being laid out as a package.
const { Bash } = createFacade(nodeLoader, { browser: false, loadFamily: familyLoader });

// The `re` family is built by tools/spike-b1-build.mjs (after tools/build.mjs); a test that needs it
// skips when it is absent.
const reFile = fileURLToPath(new URL("../tmp/spike-b1/re.wasm", import.meta.url));
const skip = (t) => {
  if (existsSync(reFile)) return false;
  t.skip("not built: tmp/spike-b1/re.wasm missing (run tools/build.mjs --component kernel, then tools/spike-b1-build.mjs re)");
  return true;
};
const K_EXPORTS = ["k_alloc", "k_free", "k_out", "k_inp", "k_vfs", "k_work", "k_env", "k_err",
  "k_opt", "k_num", "k_re", "k_walk", "k_ytest"];

/** A shell whose instance asked for `families`, with the family file the bench and the tests supply. */
async function shell(families) {
  await Bash.precompile();
  const b = new Bash({ [INTERNAL]: families ? { families, familyFiles: { re: reFile } } : {} });
  await bashState(b).holder.ensure();
  const inst = bashState(b).holder.instance;
  const runs = () => inst.util.guestRef((core) => core.k_family_runs());
  return { b, inst, runs };
}

/** The same setup commands on both shells, so each VFS holds the same files. */
async function setupBoth(fam, mono, commands = []) {
  for (const cmd of commands) {
    assert.equal((await fam.b.exec(cmd)).exitCode, 0, `family setup: ${cmd}`);
    assert.equal((await mono.b.exec(cmd)).exitCode, 0, `monolith setup: ${cmd}`);
  }
}

const CORPUS = [
  { name: "plain matching lines", cmd: 'printf "hit\\nmiss\\nhit\\n" | grep hit', stdout: "hit\nhit\n", exitCode: 0 },
  { name: "-c counts", cmd: 'printf "hit\\nmiss\\nhit\\n" | grep -c hit', stdout: "2\n", exitCode: 0 },
  { name: "-v inverts", cmd: 'printf "hit\\nmiss\\nhit\\n" | grep -v hit', stdout: "miss\n", exitCode: 0 },
  { name: "-i folds case", cmd: 'printf "hit\\nMISS\\n" | grep -i HIT', stdout: "hit\n", exitCode: 0 },
  { name: "-n numbers", cmd: 'printf "a\\nhit\\nb\\nhit\\n" | grep -n hit', stdout: "2:hit\n4:hit\n", exitCode: 0 },
  { name: "-E extended", cmd: 'printf "hat\\nhit\\n" | grep -E "h.t"', stdout: "hat\nhit\n", exitCode: 0 },
  { name: "-F fixed string", cmd: 'printf "hat\\nh.t\\n" | grep -F "h.t"', stdout: "h.t\n", exitCode: 0 },
  { name: "no match exits 1", cmd: 'printf "a\\nb\\n" | grep zzz', stdout: "", exitCode: 1 },
  { name: "bad regex exits 2", cmd: 'printf "a\\n" | grep "["', stdout: "", exitCode: 2 },
  {
    name: "multiple files carry names",
    setup: ['printf "hit\\na\\n" > /a.txt', 'printf "b\\nhit\\nhit\\n" > /b.txt'],
    cmd: "grep hit /a.txt /b.txt",
    stdout: "/a.txt:hit\n/b.txt:hit\n/b.txt:hit\n",
    exitCode: 0,
  },
  {
    name: "multiple files count per file",
    setup: ['printf "hit\\na\\n" > /a.txt', 'printf "b\\nhit\\nhit\\n" > /b.txt'],
    cmd: "grep -c hit /a.txt /b.txt",
    stdout: "/a.txt:1\n/b.txt:2\n",
    exitCode: 0,
  },
];

for (const { name, setup = [], cmd, stdout, exitCode } of CORPUS) {
  test(`family grep matches the monolith: ${name}`, async (t) => {
    if (skip(t)) return;
    const fam = await shell(["re"]);
    const mono = await shell(null);
    await setupBoth(fam, mono, setup);
    const famBefore = fam.runs();
    const famOut = await fam.b.exec(cmd);
    const famAfter = fam.runs();
    const monoOut = await mono.b.exec(cmd);
    // Byte-identical stdout and exit status on both paths; stderr diagnostics are not compared (the
    // monolith prints its own wording on refusal paths, the family answers with the status alone).
    assert.deepEqual({ stdout: famOut.stdout, exitCode: famOut.exitCode }, { stdout, exitCode });
    assert.deepEqual({ stdout: monoOut.stdout, exitCode: monoOut.exitCode }, { stdout, exitCode });
    assert.ok(famAfter > famBefore, `oracle: family runs ${famBefore} -> ${famAfter}`);
    assert.equal(mono.runs(), 0, "oracle: the monolith shell ran no family call");
  });
}

test("a shell without a family runs the monolith grep unchanged", async () => {
  const { b, runs } = await shell(null);
  const out = await b.exec('printf "hit\\nhit\\nmiss\\n" | grep -c hit');
  assert.equal(out.stdout, "2\n");
  assert.equal(out.exitCode, 0);
  assert.equal(runs(), 0);
});

test("the family binds to this instance's memory and k.* exports", async (t) => {
  if (skip(t)) return;
  const { inst } = await shell(["re"]);
  const loaded = await inst.loadFamilies();
  assert.equal(loaded.length, 1);
  assert.equal(loaded[0].name, "re");
  const mod = await WebAssembly.compile(readFileSync(reFile));
  const imports = WebAssembly.Module.imports(mod);
  assert.deepEqual(imports.filter((i) => i.kind === "memory").map((i) => `${i.module}.${i.name}`), ["memory.memory"]);
  const named = imports.filter((i) => i.kind === "function").map((i) => i.name);
  assert.ok(named.every((n) => K_EXPORTS.includes(`k_${n}`)), `unexpected k.* import in ${named.join(",")}`);
  const core = inst._kernel;
  assert.equal(core.memory, inst.util.guestRef((c) => c.memory));
});

test("family_take refuses a bad index and keeps the recorded dispatch", async (t) => {
  if (skip(t)) return;
  const { b, inst, runs } = await shell(["re"]);
  await inst.loadFamilies();
  const core = inst.util.guestRef((c) => c);
  assert.equal(core.family_take(0), 0, "index 0 is the null reference");
  assert.equal(core.family_take(-3), 0, "a negative index is refused");
  // The refusals recorded nothing: the loaded family still dispatches and only it moves the oracle.
  const before = runs();
  const out = await b.exec('printf "hit\\n" | grep -c hit');
  assert.equal(out.stdout, "1\n");
  assert.ok(runs() > before);
  // On an instance with no family, a refused take leaves the monolith in charge.
  const bare = await shell(null);
  const bareCore = bare.inst.util.guestRef((c) => c);
  assert.equal(bareCore.family_take(0), 0);
  const bareOut = await bare.b.exec('printf "hit\\n" | grep -c hit');
  assert.equal(bareOut.stdout, "1\n");
  assert.equal(bare.runs(), 0);
});
