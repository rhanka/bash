// S4a differential tests (shipped vs candidate) and random fuzzer for lexing & quoting.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Bash, INTERNAL, dec, enc, internal } from "./kt.mjs";

const load = path => new WebAssembly.Module(readFileSync(path));
const shipped = load(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url));
const candidate = process.env.SZBC2_CORE && load(process.env.SZBC2_CORE);
const fuels = [1n, 7n, 4096n, (1n << 64n) - 1n];

function execBytes(mod, rawBytes, fuel, overrides = []) {
  let engine;
  const hooks = internal({ onEngine: e => { engine = e; } });
  hooks.kernel.module = mod;
  new Bash({ [INTERNAL]: hooks });
  const vfs = engine.Vfs.create(1000000n);
  const shell = engine.Shell.create(vfs, {
    limits: { profile: "contain", overrides }, grants: { customCommands: true, hostFs: true },
    customCommands: ["foo"], env: [], defaultLayout: false, trace: true, coverage: true,
  });
  const fiber = engine.Fiber.spawn(shell, undefined, { script: rawBytes, args: [], env: [], replaceEnv: false, rawScript: false });
  const calls = [];
  let step = fiber.run(fuel);
  for (let i = 0; i < 40000 && step.tag !== "done"; i++) {
    if (step.tag === "out-of-fuel") { step = fiber.run(fuel); continue; }
    assert.equal(step.tag, "host-call");
    calls.push(step.val.req.tag === "custom-command" ? step.val.req.val.args.map(dec) : step.val.req.tag);
    step = fiber.resume(step.val.epoch, { tag: "command-exit", val: 0 });
  }
  assert.equal(step.tag, "done");
  const out = {
    exit: step.val.exitCode, status: step.val.status, limit: step.val.limitName,
    calls, dirty: vfs.takeDirty().length, env: step.val.env.map(v => `${dec(v.name)}=${dec(v.value)}`),
    stdout: Array.from(fiber.takeStdout(65536)), stderr: dec(fiber.takeStderr(65536)),
  };
  fiber[Symbol.dispose]?.(); vfs[Symbol.dispose]?.();
  return out;
}

function diffBytes(rawBytes, label, { allowUnsup = false, overrides = [] } = {}) {
  const base = execBytes(shipped, rawBytes, fuels.at(-1), overrides);
  let unsup = false;
  for (const fuel of fuels) {
    assert.deepEqual(execBytes(shipped, rawBytes, fuel, overrides), base, `shipped @${fuel}: ${label}`);
    if (!candidate) continue;
    const cur = execBytes(candidate, rawBytes, fuel, overrides);
    if (allowUnsup && cur.stderr === "sh2: unsupported\n") {
      assert.deepEqual([cur.exit, cur.status, cur.stdout.length, cur.calls.length, cur.dirty], [2, "completed", 0, 0, 0], label);
      unsup = true;
    } else assert.deepEqual(cur, base, `cand @${fuel}: ${label}`);
  }
  return { base, unsup };
}

test("SZ-BC2 S4a quoting forms, continuations, NUL, surrogates and late errors match on both cores", () => {
  const exact = [
    "echo $'a\\nb\\tc\\\\\\'\"'; echo -n $'\\a\\b\\e\\E\\f\\r\\v'",
    "echo -n $'\\x41\\x9\\xz\\xc3\\xa9\\xff\\x00\\xED\\xA0\\x80\\xF0\\x9F\\x98\\x80'",
    "echo -n $'\\u03b1-\\u41' $'\\u41'x $'\\x9\\'' $'\\u41\\'x' $'\\uD800\\uDFFF'",
    "echo -n $'\\101-\\0101-\\061-\\400-\\377' $'\\cA\\ca\\c@\\c' $'\\U0041-\\?\\q' $'a\\\nb'",
    "echo -n \"$'a\\nb'\" $ $\"+$\" $/ '' \"\" $'' $\"\" \"\"''$''$\"\"",
    "u=bob; echo $\"hi $u\" $\"a\\\n  b\" \"$(echo $'x\\'y')\" $\"$(echo hi)\"",
    "echo \\", "echo a\\", "echo a\\ b \\; \\' \\\" \\` \\$ \"\\`\\$\\\"\\\\\\a\\n\\'\"",
    "ec\\\nho hi; i\\\nf true; th\\\nen echo ok; f\\\ni",
    "xy=B; x=A; a\\\nb=1; echo $x\\\ny \"$x\\\ny\" $x\\\n\\\ny $ab; x=; echo a $x\\\n b; x=1; echo a $x\\\n b",
    "x=A; echo $x" + "a".repeat(100) + "\\\ny",
    "echo \"${u:-a\\\nb}\" $((1\\\n+2)) \"$(ec\\\nho hi)\" \"$(echo a # )\n)\"",
    "\"echo\" a; \\echo b; $'ec\\x68o' c; $\"echo\" d; a\"\"=1; echo $?; a''=1; echo $?; a\"b\"=1; echo $?; a\\b=1; echo $?",
    "[[ $'a\\nb' == $'a\\nb' ]] && [[ $\"hi\" == 'hi' ]] && [[ a\\\nb == ab ]] && echo eq",
    "for i in $'a\\nb' $\"c d\" e\\ f g\\\nh $'' $\"\"; do printf '[%s]' \"$i\"; done; echo",
    "x=$'a\\0b'; [[ \"$x\" == $'a\\0b' ]] && echo \"$x\" | wc -c",
    "IFS=$'\\0'; x=$'a\\0b'; for i in $x; do printf '[%s]' \"$i\"; done; echo",
    "echo a\u3000b; echo \\\u{1F600}; echo '\u{1F600}' \"\u{1F600}\"",
    "foo; echo $'unclosed\\'", "foo; echo $\"unclosed\\\"", "foo; echo ${x:-'abc}", "foo; echo \"$(echo hi\"",
    "foo; echo a\u3000# it's\n echo b", "foo; echo \u{1F600}; fi",
    "echo -n $'" + "\\x41".repeat(512) + "'", "echo " + "a".repeat(600) + "\\\nb",
    "echo \\$\\\n'a\\' \"$\\\n'a\\'\"",
  ];
  for (const s of exact) diffBytes(enc(s), s);
  // S3b admits `set -u`, quoted or not.
  if (candidate) assert.equal(diffBytes(enc("foo; \\set -u"), "quoted-set-u", { allowUnsup: true }).unsup, false);
  for (const raw of [
    new Uint8Array([...enc("printf '%s' 'a"), 0, ...enc("b' \"c"), 0, ...enc("d\" a\\"), 0, ...enc("b")]),
    new Uint8Array([...enc("echo \\"), 0xc0, ...enc("a \\"), 0xff, ...enc("b")]),
    new Uint8Array([...enc("echo '"), 0xed, 0xa0, 0x80, ...enc("' \""), 0xf5, 0x80, 0x80, ...enc("\"")]),
    new Uint8Array([...enc("foo; echo 'a"), 0, ...enc("unclosed")]),
  ]) diffBytes(raw, "raw-bytes");
  for (const v of [1n, 2n, 3n]) diffBytes(enc(": $'\\xF0\\x9F\\x98\\x80'"), `lim=${v}`, { overrides: [{ name: "maxStringLength", value: v }] });
  for (const s of [
    "foo; \"set\" -x", "foo; $'s\\x65t' -x", "foo; b\\ash -c 'echo a'", "foo; \"sh\" -c hi",
    "echo $\\\n'a\\'", "x=$\\\n'a\\'", "[[ $\\\n'a\\' == \"a'\" ]] && echo y", "echo $\\\n\\\n'a\\'",
    "foo; echo $\\\n'a\\'", "foo; echo \"$(echo $\\\n'a\\')\"'b)'",
  ]) {
    const r = diffBytes(enc(s), s, { allowUnsup: true });
    if (candidate) assert.equal(r.unsup, true, s);
  }
  const seed3 = new Uint8Array([...enc("echo -n \\c$\\\n'\\c\\')"), 0xf0, ...enc("$(A")]);
  assert.equal(diffBytes(seed3, "b1-seed3", { allowUnsup: true }).unsup, Boolean(candidate));
  for (const snip of ["echo $'a\\''", "echo $\"a $x\"", "echo \"$(echo $'x\\'')\"", "[[ $'a\\nb' == \"a\" ]]"]) {
    for (let k = 1; k <= snip.length; k++) {
      const f = fuels[k % fuels.length];
      for (const s of [snip.slice(0, k), snip.slice(0, k) + "\\\n" + snip.slice(k)]) {
        if (!candidate) continue;
        const old = execBytes(shipped, enc(s), f), cur = execBytes(candidate, enc(s), f);
        if (cur.stderr === "sh2: unsupported\n") assert.deepEqual([cur.exit, cur.status, cur.stdout.length, cur.calls.length, cur.dirty], [2, "completed", 0, 0, 0], s);
        else assert.deepEqual(cur, old, `sweep @${f}: ${JSON.stringify(s)}`);
      }
    }
  }
  const [c, snap] = ["case", "snap"].map(k => JSON.parse(readFileSync(new URL(`./cases/szbc2/quoting.${k}.json`, import.meta.url))));
  c.steps.forEach((step, k) => {
    const { base } = diffBytes(enc(step.script), `quoting#${k}`);
    assert.equal(base.exit, snap.steps[k].exitCode);
    assert.equal(dec(new Uint8Array(base.stdout)), snap.steps[k].stdout);
  });
});

if (candidate) test("SZ-BC2 S4a random differential fuzzer agrees across fuels", () => {
  let seed = 0x54a0c0de;
  const rng = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  const pick = a => a[Math.floor(rng() * a.length)];
  const atoms = [
    "a", "b", "x", "1", "''", "\"\"", "$''", "$\"\"", "'a b'", "'a\\nb'", "'a\\\n b'",
    "\"a b\"", "\"$x\"", "\"\\$\"", "\"\\\"\"", "\"\\\\\"", "\"\\`\"", "\"\\a\"", "\"a\\\n  b\"", "\"$'a'\"",
    "$'a\\nb'", "$'\\x41\\x9\\xz'", "$'\\xc3\\xa9\\xff'", "$'\\u03b1\\u41'", "$'\\uD800'", "$'\\0\\101\\0101'",
    "$'\\cA\\c@\\c'", "$'a\\'b'", "$'a\\\nb'", "$\"hi $x\"", "$\"a\\\nb\"",
    "a\\ b", "\\\"", "\\'", "\\$", "\\`", "\\\\", "\\;", "a\\\nb", "$x\\\ny", "\"$x\\\ny\"",
    "$", "$+", "$/", "\\\n", "\u{1F600}", "\u3000", "a\0b", "'a\0b'", "\"a\0b\"",
  ];
  const cmds = [
    () => pick(["echo", "\"echo\"", "\\echo", "$'ec\\x68o'", "ec\\\nho"]) + " " + pick(atoms) + " " + pick(atoms),
    () => pick(["x=", "xy=", "a\\\nb="]) + pick(atoms) + "; echo \"$x$xy$ab\"",
    () => `[[ ${pick(atoms)} == ${pick(atoms)} ]] && echo y || echo n`,
    () => `for i in ${pick(atoms)} ${pick(atoms)}; do printf '[%s]' "$i"; done; echo`,
    () => `echo "$(echo ${pick(atoms)})"`,
  ];
  let ran = 0;
  for (let i = 0; i < 600; i++) {
    let s = pick(cmds)();
    if (rng() < 0.3) s += "; " + pick(cmds)();
    if (rng() < 0.08) s = "foo; " + s + pick([" 'unclosed", " \"unclosed", " $'unclosed\\'", " $\"unclosed\\\"", "; fi"]);
    const fuel = fuels[i % fuels.length];
    const old = execBytes(shipped, enc(s), fuel);
    const cur = execBytes(candidate, enc(s), fuel);
    if (cur.stderr === "sh2: unsupported\n") {
      assert.deepEqual([cur.exit, cur.status, cur.stdout.length, cur.calls.length, cur.dirty], [2, "completed", 0, 0, 0], s);
    } else {
      assert.deepEqual(cur, old, `fuzz #${i} @${fuel}: ${JSON.stringify(s)}`);
      ran++;
    }
  }
  assert.ok(ran > 500, String(ran));
});
