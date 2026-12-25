import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { Bash as BrowserBash } from "../host/browser.js";
import { Bash } from "../host/index.js";
import { analyze, forAgent } from "../host/agent.js";
import { forAgent as browserForAgent } from "../host/agent-browser.js";
import { analyzeCore } from "../host/core/analysis.js";
import { INTERNAL } from "../host/core/instance.js";
import { linkEngine } from "../host/core/abi/binding.js";

function inspectShell(options = {}) {
  let seen;
  const bash = new Bash({ ...options, [INTERNAL]: { inspect: (value) => { seen = value; } } });
  // A validated default shell defers its instantiation (owner decision), so the inspected store exists
  // at the first need: this helper takes it, then hands over the shell as it is.
  if (!seen) bash.getCwd();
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
    assert.throws(() => _util.guest((core, calls) =>
      analyzeCore(core, calls, Uint8Array.of(0xc3, 0xa9), 1000, 1000, 1000)),
      WebAssembly.RuntimeError);
    assert.deepEqual(events, ["release", "trap"]);
  }
});
const refusal = (reason) => ({ complete: false, reason, pilotSyntax: false, sites: [] });
const site = (startByte, endByte, name, args, dynamic = false, indeterminate = false) =>
  ({ startByte, endByte, name, args, dynamic, indeterminate });

test("Node and browser analyze exact UTF-8 source without executing it", async () => {
  await BrowserBash.precompile(readFileSync(new URL("../dist/js/kernel/kernel.core.wasm", import.meta.url)));
  for (const factory of [forAgent, browserForAgent]) {
    const bash = factory({ files: {}, read: async ({ key }) => key });
    assert.deepEqual(await analyze(bash, "# é\n  printf '%s' \"a b\" '' | grep -n a"), {
      complete: true, reason: null, pilotSyntax: true,
      sites: [site(7, 13, "printf", ["%s", "a b", ""]), site(30, 34, "grep", ["-n", "a"])],
    });
    assert.deepEqual(await analyze(bash, "pwd '"), refusal("syntax"));
    assert.deepEqual(await analyze(bash, "é".repeat(8193)), refusal("limit"));
    assert.deepEqual(await analyze(bash, ""), { complete: true, reason: null, pilotSyntax: true, sites: [] });
    assert.equal((await bash.exec(`mcp_read '{"key":"browser"}'`)).stdout, '{"key":"browser","value":"browser"}\n');
  }
});

test("analysis reports both branches and substitutions without dispatch", async () => {
  let calls = 0;
  const command = { name: "mcp_read", execute() { calls++; return { stdout: "", stderr: "", exitCode: 0 }; } };
  const { bash, seen } = inspectShell({ customCommands: [command] });
  const before = seen.calls.length;
  assert.deepEqual(await analyze(bash, 'if pwd; then cat \'a b\'; else "$C" x; fi'), {
    complete: true, reason: null, pilotSyntax: false,
    sites: [site(3, 6, "pwd", []), site(13, 16, "cat", ["a b"]), site(29, 33, null, ["x"], true, true)],
  });
  assert.deepEqual(await analyze(bash, 'printf \'%s\' "$(mcp_read \'x\')"'), {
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
    assert.deepEqual(await analyze(bash, "pwd"), refusal("limit"));
  } finally {
    seen.exports.__analysis_release();
  }
  assert.deepEqual((await analyze(bash, "pwd")).sites, [site(0, 3, "pwd", [])]);
  assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
});

test("analysis reports rebuilt expression origins and raw expansion forms", async () => {
  const bash = new Bash();
  assert.deepEqual((await analyze(bash, "(( $(pwd) + 1 ))")).sites, [site(5, 8, "pwd", [])]);
  assert.deepEqual((await analyze(bash, '[[ a =~ "$(cat)" ]]')).sites, [site(11, 14, "cat", [])]);
  // A substitution inside an unquoted bracket or extglob runs, so its command is a site.
  for (const [open, close] of [["@(", "|a)"], ["[", "]"]]) {
    const at = 7 + open.length + 2;
    assert.deepEqual(await analyze(bash, `printf ${open}$(pwd)${close}`), {
      complete: true, reason: null, pilotSyntax: false,
      sites: [site(0, 6, "printf", [null], true), site(at, at + 3, "pwd", [])],
    });
  }
  const opaque = await analyze(bash, "printf @(<(pwd)|a)");
  assert.deepEqual(opaque, {
    complete: false, reason: "opaque", pilotSyntax: false,
    sites: [site(0, 6, "printf", [null], true), site(7, 18, null, [], true, true)],
  });
});

test("source and lower instance work budgets include the exact boundary", async () => {
  const exact = "#" + "é".repeat(8191) + "x";
  const { bash, seen } = inspectShell();
  assert.equal((await analyze(bash, exact)).complete, true);
  assert.deepEqual(await analyze(bash, exact + "x"), refusal("limit"));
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
  assert.deepEqual(await analyze(new Bash({ executionLimits: { maxWorkUnits: 1 } }), "pwd"), refusal("limit"));
});

test("one unit of work cannot lower a long analysis script", async () => {
  const { bash, seen } = inspectShell({ executionLimits: { maxWorkUnits: 1 } });
  const before = seen.calls.length;
  assert.deepEqual(await analyze(bash, "#" + "x".repeat(2048)), refusal("limit"));
  assert.equal(seen.calls.length, before);
});

test("public pilot preflight refuses the whole script before spawning a fiber", async (t) => {
  const { Instance } = await import("../host/core/instance.js");
  const call = Instance.prototype.call;
  const engines = new Set();
  t.mock.method(Instance.prototype, "call", function (fn) {
    engines.add(this.engine);
    return call.call(this, fn);
  });
  const read = `mcp_read '{"key":"topic"}'`;
  let entries = 0;
  const bash = forAgent({ files: {}, read: async () => { entries++; return "ok"; } });
  assert.deepEqual(await bash.fs.readdir("/scratch"), []);
  await analyze(bash, "pwd");
  let spawns = 0;
  let hostCalls = 0;
  for (const { Fiber } of engines) {
    const spawn = Fiber.spawn;
    t.mock.method(Fiber, "spawn", function (...args) {
      spawns++;
      return spawn.apply(this, args);
    });
    for (const method of ["run", "resume"]) {
      const step = Fiber.prototype[method];
      t.mock.method(Fiber.prototype, method, function (...args) {
        const result = step.apply(this, args);
        if (result.tag === "host-call") hostCalls++;
        return result;
      });
    }
  }
  const unresolved = `${read}; "$UNRESOLVED"`;
  assert.deepEqual((await analyze(bash, unresolved)).sites[1], site(28, 41, null, [], true, true));
  for (const script of [unresolved, `if pwd; then ${read}; else "$UNRESOLVED"; fi`,
    `printf x > /scratch/note; ${unresolved}`, `${read}; printf '%s' "$("$UNRESOLVED")"`]) {
    const result = await bash.exec(script);
    assert.deepEqual([result.stdout, result.stderr, result.exitCode],
      ["", "bash: agent script refused\n", 126]);
    assert.deepEqual(result.env, bash.getEnv());
    assert.equal(result.metrics.status, "refused");
    assert.equal(Object.hasOwn(result, "stdoutKind"), false);
  }
  for (const prefix of ["", "printf x > /scratch/note; "]) {
    const result = await bash.exec(`${prefix}${read}; mcp_read '{}'`);
    assert.deepEqual([result.stdout, result.stderr, result.exitCode],
      ["", "mcp_read: invalid arguments\n", 2]);
    assert.deepEqual({ ...result.env }, { ...bash.getEnv(), "?": "2" });
    assert.equal(result.metrics.status, "refused");
  }
  assert.deepEqual([entries, spawns, hostCalls], [0, 0, 0]);
  assert.deepEqual(await bash.fs.readdir("/scratch"), []);
  assert.equal((await bash.exec(read)).stdout, '{"key":"topic","value":"ok"}\n');
  assert.deepEqual([entries, spawns], [1, 1]);
  assert.ok(hostCalls > 0);
});

test("public analysis covers literal and opaque syntax and enforces each reachable cap", async () => {
  const bash = forAgent({ files: {}, read: async () => assert.fail("analysis invoked the read port") });
  const { sites } = await analyze(bash, "# é\n  printf '%s' \"a b\" | grep -n a");
  assert.deepEqual(sites, [site(7, 13, "printf", ["%s", "a b"]), site(27, 31, "grep", ["-n", "a"])]);
  const conditional = await analyze(bash, 'if pwd; then cat \'a b\'; else "$C" x; fi');
  assert.deepEqual(conditional, { complete: true, reason: null, pilotSyntax: false,
    sites: [site(3, 6, "pwd", []), site(13, 16, "cat", ["a b"]), site(29, 33, null, ["x"], true, true)] });
  const nested = await analyze(bash, 'printf \'%s\' "$(mcp_read \'x\')"');
  assert.deepEqual(nested, { complete: true, reason: null, pilotSyntax: false,
    sites: [site(0, 6, "printf", ["%s", null], true), site(15, 23, "mcp_read", ["x"])] });
  const redirect = await analyze(bash, 'pwd > "$(cat)"');
  assert.equal(redirect.pilotSyntax, false);
  assert.deepEqual(redirect.sites, [site(0, 3, "pwd", []), site(9, 12, "cat", [])]);
  assert.deepEqual((await analyze(bash, 'p\'rint\'f "%s" \'$(pwd); *\'; pwd')).sites,
    [site(0, 8, "printf", ["%s", "$(pwd); *"]), site(27, 30, "pwd", [])]);
  for (const script of ["pwd() { cat; }; pwd", "eval pwd"]) {
    assert.equal((await analyze(bash, script)).reason, "opaque");
    assert.equal((await bash.exec(script)).metrics.status, "refused");
  }
  const groups = (count) => "{ ".repeat(count) + "pwd;" + " };".repeat(count);
  for (const [equal, above] of [
    ["#" + "é".repeat(8191) + "x", "#" + "é".repeat(8192)],
    ["pwd;".repeat(128), "pwd;".repeat(129)],
    ["cat" + " x".repeat(63), "cat" + " x".repeat(64)],
    [`cat '${"é".repeat(512)}'`, `cat '${"é".repeat(512)}x'`],
    [`pwd > '${"x".repeat(1024)}'`, `pwd > '${"x".repeat(1025)}'`],
    [groups(64), groups(65)],
  ]) {
    assert.equal((await analyze(bash, equal)).complete, true);
    assert.deepEqual(await analyze(bash, above), refusal("limit"));
    assert.equal((await bash.exec(above)).metrics.status, "refused");
  }
  assert.equal((await bash.exec("pwd")).stdout, "/input\n");
});

test("public pilot refuses busy and absent private analysis support", async (t) => {
  await Bash.precompile();
  const WasmInstance = WebAssembly.Instance;
  let core;
  let hideAnalysis = false;
  t.mock.method(WebAssembly, "Instance", function (...args) {
    const instance = new WasmInstance(...args);
    core = instance.exports;
    if (hideAnalysis) return { exports: { ...core, __analysis_reserve: undefined } };
    return instance;
  });
  const options = { files: {}, read: async () => assert.fail("read should not dispatch") };
  const bash = forAgent(options);
  await bash.fs.stat("/scratch");
  const clean = core.__snapshot_probe();
  assert.notEqual(core.__analysis_reserve(0), 0);
  try {
    assert.deepEqual(await analyze(bash, "pwd"), refusal("limit"));
    assert.equal((await bash.exec("pwd")).metrics.status, "refused");
  } finally {
    core.__analysis_release();
  }
  assert.equal(core.__snapshot_probe(), clean);
  assert.equal((await bash.exec("pwd")).stdout, "/input\n");
  hideAnalysis = true;
  const unsupported = forAgent(options);
  assert.deepEqual(await analyze(unsupported, "pwd"), refusal("opaque"));
  assert.equal((await unsupported.exec("pwd")).metrics.status, "refused");
});

test("pilot admission checks one unit of work before validating a long format or site list", async () => {
  const { admitAgentScript } = await import("../host/core/agent.js");
  const bash = forAgent({ files: {}, read: async () => assert.fail("read should not dispatch") });
  for (const script of [`printf '${"%s".repeat(512)}'`, "pwd;".repeat(128)]) {
    const analysis = await analyze(bash, script);
    assert.equal(analysis.pilotSyntax, true);
    let remaining = 1;
    assert.equal(admitAgentScript(analysis, (units) => (remaining -= units) >= 0), undefined);
  }
  const format = await analyze(bash, `printf '${"%s".repeat(512)}'`);
  let remaining = 2;
  assert.equal(admitAgentScript(format, (units) => (remaining -= units) >= 0), undefined);
});

test("arithmetic array keys with substitutions are opaque", async () => {
  const bash = new Bash();
  for (const source of ['(( a["$($C)"] ))', '(( a["$($C)"]=1 ))']) {
    assert.deepEqual(await analyze(bash, source), {
      ...refusal("opaque"), sites: [site(0, source.length, null, [], true, true)],
    }, source);
  }
  assert.deepEqual(await analyze(bash, '(( a["key"] ))'), {
    complete: true, reason: null, pilotSyntax: false, sites: [],
  });
});

test("analysis adds inline nesting to the enclosing groups", async () => {
  const bash = new Bash();
  const grouped = (depth, command) => "{ ".repeat(depth) + command + "; " + "}; ".repeat(depth);
  assert.equal((await analyze(bash, grouped(64, "pwd"))).complete, true);
  assert.deepEqual(await analyze(bash, grouped(65, "pwd")), refusal("limit"));
  for (const [depth, command] of [[63, "printf @(a)"], [62, "printf @(@(a))"],
    [61, 'printf @(@("a"))'], [62, "printf $(printf @(a))"]]) {
    assert.equal((await analyze(bash, grouped(depth, command))).complete, true, command);
    assert.deepEqual(await analyze(bash, grouped(depth + 1, command)), refusal("limit"), command);
  }
});

test("literal dispatch outside the closed set is opaque", async () => {
  const bash = new Bash();
  for (const [name, args] of [["python3.12", ["-c", "pass"]], ["timeout", ["1", "pwd"]],
    ["eval", ["pwd"]], ["./script", []]]) {
    assert.deepEqual(await analyze(bash, [name, ...args].join(" ")), {
      ...refusal("opaque"), sites: [site(0, name.length, name, args, false, true)],
    });
  }
  assert.deepEqual(await analyze(bash, "pwd; pwd() { echo x; }"), {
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
    assert.deepEqual(await analyze(bash, script), { complete: true, reason: null, pilotSyntax: false, sites });
  }
});

test("select and coproc are opaque and retain visible body and operand sites", async () => {
  const bash = new Bash();
  const select = 'select x in "$(pwd)"; do pwd; done';
  assert.deepEqual(await analyze(bash, select), {
    ...refusal("opaque"),
    sites: [site(0, select.length, null, [], true, true), site(15, 18, "pwd", []), site(25, 28, "pwd", [])],
  });
  for (const script of ['coproc cat <<< "$(pwd)"', 'coproc JOB { cat <<< "$(pwd)"; }', 'coproc (cat <<< "$(pwd)")']) {
    const cat = script.indexOf("cat");
    const pwd = script.indexOf("pwd");
    assert.deepEqual(await analyze(bash, script), {
      ...refusal("opaque"),
      sites: [site(0, script.length, null, [], true, true), site(cat, cat + 3, "cat", []), site(pwd, pwd + 3, "pwd", [])],
    });
  }
});

test("a coproc name precedes every compound keyword without hiding its sites", async () => {
  const bash = new Bash();
  const compounds = [
    ['select x in "$(pwd)"; do pwd; done', [[15, 18, "pwd"], [25, 28, "pwd"]], true],
    ['for x in "$(pwd)"; do pwd; done', [[12, 15, "pwd"], [22, 25, "pwd"]]],
    ["while true; do pwd; done", [[6, 10, "true"], [15, 18, "pwd"]]],
    ["until false; do pwd; done", [[6, 11, "false"], [16, 19, "pwd"]]],
    ["if true; then pwd; fi", [[3, 7, "true"], [14, 17, "pwd"]]],
    ["case x in x) pwd;; esac", [[13, 16, "pwd"]]],
    ["{ pwd; }", [[2, 5, "pwd"]]],
    ["(pwd)", [[1, 4, "pwd"]]],
    ['[[ -n "$(pwd)" ]]', [[9, 12, "pwd"]]],
    ["(( 1 + $(pwd) ))", [[9, 12, "pwd"]]],
  ];
  for (const [body, inside, select] of compounds) {
    for (const script of [`coproc JOB ${body}`, `coproc JOB ${body} > out`]) {
      const at = (index) => 11 + index;
      const head = site(0, script.length, null, [], true, true);
      const opaque = select ? [site(script.indexOf("select"), script.length, null, [], true, true)] : [];
      const sites = [head, ...opaque,
        ...inside.map(([start, end, name]) => site(at(start), at(end), name, []))];
      sites.sort((left, right) => left.startByte - right.startByte);
      assert.deepEqual(await analyze(bash, script), { ...refusal("opaque"), sites }, script);
    }
  }
});

