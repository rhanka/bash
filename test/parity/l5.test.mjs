// L5 parity replay (slices l5-1..l5-7) + direct Group F divergence assertions.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Bash, defineCommand } from "@sentropic/bash";
import { buildReport, evaluateCase, writeReport } from "../../harness/parity/replay.mjs";
import sentropic from "../../harness/parity/sentropic-adapter.mjs";
import { loadCases } from "../../harness/parity/validate.mjs";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const casesDir = path("../cases/l5");
const reportPath = path("../../tmp/parity-report-l5.json");
const ACTIVE_SLICES = new Set(["l5-1", "l5-2", "l5-3a", "l5-3b", "l5-4", "l5-6", "l5-7"]);

const l5Adapter = {
  ...sentropic,
  async create(init) {
    const customExec = init.engine?.customExecCommands;
    if (!customExec) return sentropic.create(init);
    const { customExecCommands: _, ...rest } = init.engine;
    const customCommands = Object.entries(customExec).map(([name, script]) =>
      defineCommand(name, (_args, ctx) => ctx.exec(script)),
    );
    return sentropic.create({ ...init, engine: { ...rest, customCommands } });
  },
};

// Registered divergences from test/parity/exclusions.json (V17-V27) plus L5-6 / pending exclusions.
const baseExclusions = JSON.parse(readFileSync(path("./exclusions.json"), "utf8"));
const L5_EXCLUSIONS = {
  divergences: { V10: "upstream-defect", V16: "upstream-defect", V28: "sandbox", V29: "upstream-defect", V30: "sandbox", ...baseExclusions.divergences },
  cases: {
    "l5/37-redir-loop-stdin-ownership": "pending-l6a: read lands in L6a",
    "l5/47-xtrace-format": "V17",
    "l5/62-dispatch-prefix-assign-special": "V22",
    "l5/72-div-trap-subset": "V29",
    "l5/72b-div-trap-depth": "V30",
    "l5/73-div-eval-depth": "V28",
    "l5/75-case-extglob-depth": "upstream-defect",
    "l5/77-dispatch-command-builtin": "pending-l6a: command, builtin and read land in L6a",
    "l5/85-div-trap-options-and-reset": "V29",
    ...baseExclusions.cases,
  },
};

if (existsSync(casesDir)) {
  const { cases, invalid } = loadCases(casesDir);
  const selected = cases.filter((c) => (c.obj.tags ?? []).some((t) => ACTIVE_SLICES.has(t)));
  const outcomes = [];
  for (const entry of selected) {
    test(entry.id, async (t) => {
      const o = await evaluateCase({ adapter: l5Adapter, entry, snapshotsDir: casesDir, exclusions: L5_EXCLUSIONS });
      outcomes.push(o);
      if (o.status === "failed") throw new Error(o.message);
      if (o.status === "excluded") t.skip(`excluded: ${o.reason}`);
      else if (o.status === "not-covered") t.skip("not covered");
    });
  }
  test("l5 parity report (l5-1..l5-7)", () => {
    const report = buildReport(outcomes, invalid);
    writeReport(report, reportPath);
    assert.equal(report.failed, 0);
    assert.equal(report.notCovered, 0);
  });
}

test("l5/69a-div-shared-sink-order (V17): stdout and stderr written in production order on >/f 2>&1", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec("{ echo 1; nosuch; echo 2; } >/f 2>&1; cat /f");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["1\nbash: nosuch: command not found\n2\n", "", 0]);
});

test("l5/69b-div-group-inner-append (V18): inner >>/g preserved inside { ...; } >/g", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec("{ echo a; echo b >>/g; } >/g; cat /g");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["a\nb\n", "", 0]);
});

test("l5/74-redir-fd-bounds (V19): fd >= u32::MAX fails cleanly without creating target file", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec(
    "exec 99999999999>/big; echo s:$?; exec 4294967295>/max; echo t:$?; exec 4294967294>/ok; echo u:$?; echo v >&4294967294; cat /ok",
  );
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "s:1\nt:1\nu:0\nv\n");
  assert.equal(r.stderr, "bash: 99999999999: Bad file descriptor\nbash: 4294967295: Bad file descriptor\n");
  assert.equal(await bash.fs.exists("/big"), false);
  assert.equal(await bash.fs.exists("/max"), false);
});

test("l5/78-redir-dual-open-same-file (V20): independent per-open offsets from 0 on >f 2>f", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "{ printf E >&2; printf O; } >/h1 2>/h1; cat /h1; echo --; { printf OOOOO; printf E >&2; } >/h2 2>/h2; cat /h2; echo --; { printf OOOOO; } >/h3 2>/h3; cat /h3",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["O--\nEOOOO--\nOOOOO", "", 0]);
});

test("l5/33-redir-readwrite (V17): shared ReadWrite sink writes in production order without truncating", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec(
    "printf abcdef >f; { echo X; echo Y >&2; } 1<>f 2>&1; cat f; : <>new; [[ -e new ]] && echo created; exec 3<>f; cat <&3; exec 3>&-",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["X\nY\nefcreated\nX\nY\nef", "", 0]);
  assert.equal(await bash.fs.readFile("/home/user/f"), "X\nY\nef");
  assert.equal(await bash.fs.readFile("/home/user/new"), "");
});

test("l5/79-redir-subshell-and-unlink-identity (V22): subshell shares inherited offsets without creating /dev/null", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec(
    "exec 3>/subf; (printf sub >&3; exec 3>&-); printf par >&3; exec 3>&-; cat /subf; echo; printf 'keep\\n' >/unl; exec 4</unl; cat <&4 | :; exec 4</unl; (cat <&4 >/dev/null); cat <&4",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["subpar\n", "", 0]);
  assert.equal(await bash.fs.readFile("/subf"), "subpar");
  assert.equal(await bash.fs.readFile("/dev/null"), "");
});

test("l5/47-xtrace-format (V17): xtrace quoting, PS4, and write-through order on 2>&1", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "set -x; echo a 'b c' '' \"it's\" $'t\\tx' 'q\\x'; x=$'v w'; f(){ :; }; f arg; [[ a ]]; echo hi 2>/dev/null; echo to-out 2>&1; PS4='>> '; echo ps4; PS4=''; echo bare_ps4; set +x",
  );
  assert.equal(r.exitCode, 0);
  assert.equal(r.stdout, "a b c  it's t\tx q\\x\nhi\n+ echo to-out\nto-out\nps4\nbare_ps4\n");
  assert.equal(
    r.stderr,
    "+ echo a 'b c' '' \"it's\" $'t\\tx' $'q\\\\x'\n+ x=v w\n+ f arg\n+ :\n+ PS4=>> \n>> echo ps4\n>> PS4=\necho bare_ps4\nset +x\n",
  );
});

test("l5/62-dispatch-prefix-assign-special (V22): POSIX special-builtin prefix assignment rules without /dev/null leak", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r1 = await bash.exec('x=1 :; echo "[${x-unset}]"; y=2 eval \'echo in:$y\'; echo "[${y-unset}]"');
  assert.deepEqual([r1.stdout, r1.stderr, r1.exitCode], ["[unset]\nin:2\n[unset]\n", "", 0]);
  const r2 = await bash.exec(
    'eval(){ echo F-eval; }; eval \'echo nonposix\'; set -o posix; eval \'echo posix_real\'; x=1 :; echo "[${x-unset}]"; y=2 eval \'echo in:$y\'; echo "[${y-unset}]"; z=3 exec >/dev/null; echo "[${z-unset}]"',
  );
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["F-eval\nposix_real\n[1]\nin:2\n[unset]\n", "", 0]);
  assert.equal(r2.env.x, "1");
});

test("l5/71-div-pipeline-isolation (V16): pipeline stages and command substitutions isolate cwd, functions, options and BASHPID", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "cd /tmp | true; pwd; f(){ :; } | true; f 2>/dev/null; echo f:$?; x=$(g(){ :; }; set -e); g 2>/dev/null; echo g:$?; echo $-; echo $BASHPID | cat",
  );
  assert.deepEqual([r.stderr, r.exitCode], ["", 0]);
  const lines = r.stdout.trimEnd().split("\n");
  assert.deepEqual(lines.slice(0, 4), ["/home/user", "f:127", "g:127", "hBs"]);
  assert.notEqual(lines[4], "1");
});

test("l5/73-div-eval-depth (V28): recursive eval bounded by maxSourceDepth with exit 126", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", executionLimits: { maxSourceDepth: 10 } });
  const r = await bash.exec("s='eval \"$s\"'; eval \"$s\"");
  assert.equal(r.exitCode, 126);
  assert.equal(r.stderr, "bash: eval: maximum nesting depth (10) exceeded, increase executionLimits.maxSourceDepth\n");
});

test("l5/72-div-trap-subset (V29): EXIT and ERR across commands, subshells, and exit", async () => {
  const hits = [];
  const bash = new Bash({ executionLimitProfile: "normal", coverage: { hit: (f) => hits.push(f) } });
  const r = await bash.exec(
    "trap 'echo bye:$?' EXIT; trap 'echo err:$?' ERR; false; ( trap 'echo sub' EXIT; exit 2 ); trap -p EXIT; exit 3",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["err:1\nsub\nerr:2\ntrap -- 'echo bye:$?' EXIT\nbye:3\n", "", 3]);
  assert.ok(hits.filter((h) => h === "bash:builtin:trap").length >= 4);
});

test("l5/72b-div-trap-depth (V30): recursive trap handler chain bounded by maxSourceDepth", async () => {
  const bash = new Bash({ executionLimitProfile: "normal", executionLimits: { maxSourceDepth: 6 } });
  const r = await bash.exec("trap 'eval \"trap -p >/dev/null; false\"' ERR; s='eval \"$s\"'; trap 'eval \"$s\"' EXIT; exit 0");
  assert.equal(r.exitCode, 126);
  assert.equal(r.stderr, "bash: eval: maximum nesting depth (6) exceeded, increase executionLimits.maxSourceDepth\n");
});

test("l5/85-div-trap-options-and-reset (V29): options, reset forms, subshell display, fn/pipefail rules, and errors", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "trap -l | grep -E 'SIGHUP|SIGTERM' >/dev/null; echo l:$?; trap 'echo err:$?' ERR; trap 'echo hup' HUP; trap; " +
      "trap -p ERR HUP; ( trap -p ERR; false ); f(){ false; echo fn_ok; }; f; false | true; set -o pipefail; " +
      "false | true; set +o pipefail; trap '' ERR; false; trap - ERR; false; trap 'echo bye' EXIT; trap 0; " +
      "trap 'echo bye2' EXIT; trap EXIT; trap -Z; echo z:$?; trap 'x' NOSIG; echo ns:$?",
  );
  assert.equal(r.exitCode, 0);
  assert.equal(
    r.stdout,
    "l:0\ntrap -- 'echo hup' SIGHUP\ntrap -- 'echo err:$?' ERR\ntrap -- 'echo err:$?' ERR\n" +
      "trap -- 'echo hup' SIGHUP\ntrap -- 'echo err:$?' ERR\nerr:1\nfn_ok\nerr:1\nz:2\nns:1\n",
  );
  assert.equal(
    r.stderr,
    "bash: trap: -Z: invalid option\ntrap: usage: trap [-lp] [[arg] signal_spec ...]\nbash: trap: NOSIG: invalid signal specification\n",
  );
});
