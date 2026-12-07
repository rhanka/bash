// L5 gate 9: deterministic fuzz gate over L5-1..L5-7 (seed 0x5345_4E54_4C35_465A, >= 2 500 scripts).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

const SEED = 0x5345_4E54_4C35_465An;
const COUNT = 2_500;
const WALL_MS = 60_000;

function makeRng(seed) {
  let s = seed & 0xffff_ffff_ffff_ffffn;
  return () => {
    s ^= s >> 12n;
    s ^= (s << 25n) & 0xffff_ffff_ffff_ffffn;
    s ^= s >> 27n;
    return Number(((s * 0x2545_f491_4f6c_dd1dn) >> 32n) & 0xffff_ffffn);
  };
}

const FRAGS = [
  "x=1", "local y=2", "echo $x", "eval 'a=$((a+1))'", "eval ''", "eval -x", "eval 'if then'",
  ". /f.sh", "source /g.sh a b", ". /missing.sh", "f(){ local x=$1; return 3; }; f 9",
  "case $x in 1) echo one;; *) :;; esac", "[[ $x == 1 && a < b ]]", "[[ ab =~ ^(a)(b)$ ]]",
  "for i in 1 2; do eval 'break'; done", "while false; do continue; done",
  "(x=9; exit 2)", "{ echo g; } >/tmp_out", "exec 3>/f3; echo hi >&3; exec 3>&-",
  "set -e; false || true", "set -u; eval 'echo $nope'", "set -o posix; x=1 :",
  "shopt -s extglob; shopt -q extglob", "declare -n r=x; r=5", "true | false; echo ${PIPESTATUS[0]}",
  "eval 'eval \"echo deep\"'", "source -- /f.sh x", "return 1", "break 0", "continue abc",
  "trap 'echo ex:$?' EXIT", "trap 'echo er:$?' ERR", "trap -p", "trap -l >/dev/null",
  "trap - ERR", "trap 0", "trap '' ERR", "trap 'echo h' HUP", "( trap -p EXIT; false )",
  "trap -Z", "trap 'x' NOSIG", "trap 'eval \"echo t\"' EXIT",
];

const SEPS = ["; ", "\n", " && ", " || ", " | "];
const MUTS = ["'", '"', "(", ")", "{", "}", "$", "\\", "\0", ";", "`", "eval ", ". "];

function genScript(rng, i) {
  const n = 1 + (rng() % 4);
  let s = "";
  for (let k = 0; k < n; k++) {
    if (k > 0) s += SEPS[rng() % SEPS.length];
    s += FRAGS[rng() % FRAGS.length];
  }
  if (i % 4 === 0 && s.length > 0) {
    const pos = rng() % s.length;
    const m = MUTS[rng() % MUTS.length];
    s = s.slice(0, pos) + m + s.slice(pos + (rng() % 3));
  }
  return s;
}

test("L5 gate 9: 2 500 seeded grammar+mutated scripts never trap, panic, hang, or poison the shell", async () => {
  const rng = makeRng(SEED);
  const bash = new Bash({
    files: { "/f.sh": "echo f:$1\nreturn 0\n", "/g.sh": "x=$((x+1))\n" },
    executionLimitProfile: "normal",
    executionLimits: {
      maxWorkUnits: 200_000,
      maxCommandCount: 2_000,
      maxCallDepth: 50,
      maxSourceDepth: 20,
      maxLoopIterations: 1_000,
    },
  });
  const t0 = performance.now();
  for (let i = 0; i < COUNT; i++) {
    const script = genScript(rng, i);
    const r = await bash.exec(script);
    assert.equal(typeof r.exitCode, "number", `case ${i}`);
    if (i % 25 === 0 || r.exitCode === 126) {
      const ok = await bash.exec("echo ok");
      assert.equal(ok.stdout, "ok\n", `shell poisoned after case ${i}: ${script}`);
      assert.equal(ok.exitCode, 0);
    }
    assert.ok(performance.now() - t0 < WALL_MS, `fuzz wall cap exceeded at case ${i}`);
  }
  const ok = await bash.exec("echo ok");
  assert.deepEqual([ok.stdout, ok.exitCode], ["ok\n", 0]);
  console.log(`# l5-fuzz: ${COUNT} cases in ${(performance.now() - t0).toFixed(0)} ms`);
});
