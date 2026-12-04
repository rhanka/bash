import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { Bash as BrowserBash } from "../host/browser.js";
import { Bash } from "../host/index.js";
import { INTERNAL } from "../host/core/instance.js";
import { linkEngine } from "../host/core/abi/binding.js";

function inspectShell(options = {}) {
  let seen;
  const bash = new Bash({ ...options, [INTERNAL]: { inspect: (value) => { seen = value; } } });
  return { bash, seen };
}

test("the private analysis slot is bounded, exclusive and reusable", async () => {
  const { bash, seen } = inspectShell();
  const core = seen.exports;
  const clean = core.__snapshot_probe();
  assert.equal(core.__analysis_reserve(16_385), 0);
  const ptr = core.__analysis_reserve(3) >>> 0;
  assert.notEqual(ptr, 0);
  try {
    assert.equal(core.__analysis_reserve(3), 0);
    assert.equal(core.__snapshot_probe() & 1n, 0n);
    new Uint8Array(core.memory.buffer, ptr, 3).set(new TextEncoder().encode("pwd"));
    assert.equal(core.__analyze_sites(ptr + 1, 3, ptr + 3, 65536, 100000, 65536, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 2, 65536, 100000, 65536, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 3, 65537, 100000, 65536, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 3, 65536, 1, 65536, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 3, 65536, 100000, 1, 1024), -1);
    assert.equal(core.__analyze_sites(ptr, 3, ptr + 3, 65536, 100000, 65536, 1024), 20);
    assert.deepEqual([...new Uint8Array(core.memory.buffer, ptr + 3, 4)], [0, 1, 1, 0]);
  } finally {
    core.__analysis_release();
  }
  assert.equal(core.__snapshot_probe(), clean);
  assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
});

test("the binding releases the slot on malformed lifts", () => {
  const good = new Uint8Array([0, 1, 1, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 2, 0, 0xc3, 0xa9]);
  const variants = [
    good.slice(0, -1), new Uint8Array([...good, 0]),
    ...[[0, 4], [1, 2], [2, 129], [4, 1], [8, 3], [12, 4], [13, 64], [17, 0xff]].map(([i, v]) => {
      const bad = good.slice();
      bad[i] = v;
      return bad;
    }),
  ];
  for (const wire of variants) {
    const memory = new WebAssembly.Memory({ initial: 2 });
    const events = [];
    const { _util } = linkEngine(() => ({
      memory,
      __analysis_reserve: () => 16,
      __analyze_sites(_ptr, _len, output) {
        memory.grow(1);
        new Uint8Array(memory.buffer, output, wire.length).set(wire);
        return wire.length;
      },
      __analysis_release() { events.push("release"); },
    }), { onTrap: () => events.push("trap") }, []);
    assert.throws(() => _util.analyzeSites(Uint8Array.of(0xc3, 0xa9), 1000, 1000, 1000),
      WebAssembly.RuntimeError);
    assert.deepEqual(events, ["release", "trap"]);
  }
});
const refusal = (reason) => ({ complete: false, reason, pilotSyntax: false, sites: [] });
const site = (startByte, endByte, name, args, dynamic = false, indeterminate = false) =>
  ({ startByte, endByte, name, args, dynamic, indeterminate });

test("Node and browser analyze exact UTF-8 source without executing it", async () => {
  await BrowserBash.precompile(readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  for (const Shell of [Bash, BrowserBash]) {
    const bash = new Shell();
    assert.deepEqual(await bash.analyze("# é\n  printf '%s' \"a b\" '' | grep -n a"), {
      complete: true, reason: null, pilotSyntax: true,
      sites: [site(7, 13, "printf", ["%s", "a b", ""]), site(30, 34, "grep", ["-n", "a"])],
    });
    assert.deepEqual(await bash.analyze("pwd '"), refusal("syntax"));
    assert.deepEqual(await bash.analyze("é".repeat(8193)), refusal("limit"));
    assert.deepEqual(await bash.analyze(""), { complete: true, reason: null, pilotSyntax: true, sites: [] });
  }
});

test("analysis reports both branches and substitutions without dispatch", async () => {
  let calls = 0;
  const command = { name: "mcp_read", execute() { calls++; return { stdout: "", stderr: "", exitCode: 0 }; } };
  const { bash, seen } = inspectShell({ customCommands: [command] });
  const before = seen.calls.length;
  assert.deepEqual(await bash.analyze('if pwd; then cat \'a b\'; else "$C" x; fi'), {
    complete: true, reason: null, pilotSyntax: false,
    sites: [site(3, 6, "pwd", []), site(13, 16, "cat", ["a b"]), site(29, 33, null, ["x"], true, true)],
  });
  assert.deepEqual(await bash.analyze('printf \'%s\' "$(mcp_read \'x\')"'), {
    complete: true, reason: null, pilotSyntax: false,
    sites: [site(0, 6, "printf", ["%s", null], true), site(15, 23, "mcp_read", ["x"])],
  });
  assert.equal(calls, 0);
  assert.deepEqual(seen.calls.slice(before), ["__analysis_reserve", "__analyze_sites", "__analysis_release",
    "__analysis_reserve", "__analyze_sites", "__analysis_release"]);
});

test("an unavailable analysis slot leaves the shell usable", async () => {
  const { bash, seen } = inspectShell();
  assert.notEqual(seen.exports.__analysis_reserve(0), 0);
  try {
    assert.deepEqual(await bash.analyze("pwd"), refusal("limit"));
  } finally {
    seen.exports.__analysis_release();
  }
  assert.deepEqual((await bash.analyze("pwd")).sites, [site(0, 3, "pwd", [])]);
  assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
});

test("analysis reports rebuilt expression origins and raw expansion forms", async () => {
  const bash = new Bash();
  assert.deepEqual((await bash.analyze("(( $(pwd) + 1 ))")).sites, [site(5, 8, "pwd", [])]);
  assert.deepEqual((await bash.analyze('[[ a =~ "$(cat)" ]]')).sites, [site(11, 14, "cat", [])]);
  const opaque = await bash.analyze("printf @($(pwd)|a)");
  assert.deepEqual(opaque, {
    complete: false, reason: "opaque", pilotSyntax: false,
    sites: [site(0, 6, "printf", [null], true), site(7, 18, null, [], true, true)],
  });
});

test("source and lower instance work budgets include the exact boundary", async () => {
  const exact = "#" + "é".repeat(8191) + "x";
  const { bash, seen } = inspectShell();
  assert.equal((await bash.analyze(exact)).complete, true);
  assert.deepEqual(await bash.analyze(exact + "x"), refusal("limit"));
  const core = seen.exports;
  const ptr = core.__analysis_reserve(3) >>> 0;
  assert.notEqual(ptr, 0);
  try {
    new Uint8Array(core.memory.buffer, ptr, 3).set([112, 119, 100]);
    const analyze = (work) => core.__analyze_sites(ptr, 3, ptr + 3, 65536, work, 65536, 1024);
    let units = 1;
    while (units < 100 && analyze(units) === -1) units++;
    assert.ok(units < 100);
    assert.equal(analyze(units), 20);
    assert.equal(analyze(units - 1), -1);
  } finally {
    core.__analysis_release();
  }
  assert.deepEqual(await new Bash({ executionLimits: { maxWorkUnits: 1 } }).analyze("pwd"), refusal("limit"));
});

test("one unit of work cannot lower a long analysis script", async () => {
  const { bash, seen } = inspectShell({ executionLimits: { maxWorkUnits: 1 } });
  const before = seen.calls.length;
  assert.deepEqual(await bash.analyze("#" + "x".repeat(2048)), refusal("limit"));
  assert.equal(seen.calls.length, before);
});

test("arithmetic array keys with substitutions are opaque", async () => {
  const bash = new Bash();
  for (const source of ['(( a["$($C)"] ))', '(( a["$($C)"]=1 ))']) {
    assert.deepEqual(await bash.analyze(source), {
      ...refusal("opaque"), sites: [site(0, source.length, null, [], true, true)],
    }, source);
  }
  assert.deepEqual(await bash.analyze('(( a["key"] ))'), {
    complete: true, reason: null, pilotSyntax: false, sites: [],
  });
});

test("analysis adds inline nesting to the enclosing groups", async () => {
  const bash = new Bash();
  const grouped = (depth, command) => "{ ".repeat(depth) + command + "; " + "}; ".repeat(depth);
  assert.equal((await bash.analyze(grouped(64, "pwd"))).complete, true);
  assert.deepEqual(await bash.analyze(grouped(65, "pwd")), refusal("limit"));
  for (const [depth, command] of [[63, "printf @(a)"], [62, "printf @(@(a))"],
    [61, 'printf @(@("a"))'], [62, "printf $(printf @(a))"]]) {
    assert.equal((await bash.analyze(grouped(depth, command))).complete, true, command);
    assert.deepEqual(await bash.analyze(grouped(depth + 1, command)), refusal("limit"), command);
  }
});

test("literal dispatch outside the closed set is opaque", async () => {
  const bash = new Bash();
  for (const [name, args] of [["python3.12", ["-c", "pass"]], ["timeout", ["1", "pwd"]],
    ["eval", ["pwd"]], ["./script", []]]) {
    assert.deepEqual(await bash.analyze([name, ...args].join(" ")), {
      ...refusal("opaque"), sites: [site(0, name.length, name, args, false, true)],
    });
  }
  assert.deepEqual(await bash.analyze("pwd; pwd() { echo x; }"), {
    ...refusal("opaque"), sites: [site(0, 3, "pwd", [], false, true), site(13, 17, "echo", ["x"])],
  });
});

test("analysis walks substitution operands in defaults, here-strings, patterns and loop lists", async () => {
  const bash = new Bash();
  for (const [script, sites] of [
    ['printf "%s" "${x:-$(pwd)}"', [site(0, 6, "printf", ["%s", null], true), site(20, 23, "pwd", [])]],
    ['cat <<< "$(pwd)"', [site(0, 3, "cat", []), site(11, 14, "pwd", [])]],
    ['case x in "$(pwd)") pwd;; esac', [site(13, 16, "pwd", []), site(20, 23, "pwd", [])]],
    ['for x in "$(pwd)"; do pwd; done', [site(12, 15, "pwd", []), site(22, 25, "pwd", [])]],
  ]) {
    assert.deepEqual(await bash.analyze(script), { complete: true, reason: null, pilotSyntax: false, sites });
  }
});

test("select and coproc are opaque and retain visible body and operand sites", async () => {
  const bash = new Bash();
  const select = 'select x in "$(pwd)"; do pwd; done';
  assert.deepEqual(await bash.analyze(select), {
    ...refusal("opaque"),
    sites: [site(0, select.length, null, [], true, true), site(15, 18, "pwd", []), site(25, 28, "pwd", [])],
  });
  for (const script of ['coproc cat <<< "$(pwd)"', 'coproc JOB { cat <<< "$(pwd)"; }', 'coproc (cat <<< "$(pwd)")']) {
    const cat = script.indexOf("cat");
    const pwd = script.indexOf("pwd");
    assert.deepEqual(await bash.analyze(script), {
      ...refusal("opaque"),
      sites: [site(0, script.length, null, [], true, true), site(cat, cat + 3, "cat", []), site(pwd, pwd + 3, "pwd", [])],
    });
  }
});
