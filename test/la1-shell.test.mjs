import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Bash, InMemoryFs } from "../host/index.js";

async function expectExec(bash, script, expected, options) {
  const { stdout, stderr, exitCode } = await bash.exec(script, { rawScript: true, ...options });
  assert.deepEqual([stdout, stderr, exitCode], expected, script);
}

test("pwd prints the shell cwd and respects command filtering", async () => {
  await expectExec(new Bash({ cwd: "/input" }), "pwd", ["/input\n", "", 0]);
  await expectExec(new Bash({ cwd: "/input", commands: [] }), "pwd",
    ["", "bash: pwd: command not found\n", 127]);
});

function oracle(directory, name, suffix) {
  return JSON.parse(readFileSync(new URL(`./${directory}/la1/${name}.${suffix}.json`, import.meta.url), "utf8"));
}

const quotes = oracle("cases", "quotes", "case");
const quotedResults = oracle("snapshots", "quotes", "snap").steps;
for (const [{ script }, { stdout, stderr, exitCode }] of quotes.steps.map((step, i) => [step, quotedResults[i]])) {
  test(`printf oracle: ${script}`, async () => {
    await expectExec(new Bash({ cwd: quotes.cwd }), script, [stdout, stderr, exitCode]);
  });
}

test("printf applies the output cap to formatted bytes and cumulative output", async () => {
  const output = oracle("cases", "output-limit", "case");
  const [{ stdout, stderr, exitCode }] = oracle("snapshots", "output-limit", "snap").steps;
  await expectExec(new Bash({ executionLimits: { maxOutputSize: output.engine.maxOutput } }),
    output.steps[0].script, [stdout, stderr, exitCode]);
  await expectExec(new Bash({ executionLimits: { maxOutputSize: 1 } }), "printf '%s' x", ["x", "", 0]);
});

test("printf rejects a long %s at the output cap under tight live memory", async () => {
  const bash = new Bash({ executionLimits: { maxOutputSize: 1, maxLiveBytes: 180_000 } });
  const options = { env: { VALUE: "x".repeat(50_000) } };
  await expectExec(bash, 'printf "%c" "$VALUE"', ["x", "", 0], options);
  await expectExec(bash, 'printf "%s" "$VALUE"',
    ["", "bash: pipeline: total output size exceeded (>1 bytes), increase executionLimits.maxOutputSize\n", 126], options);
});

test("printf yields during format reuse under one-unit fuel", async () => {
  const script = 'printf "$FMT" ' + "café % Z ".repeat(512);
  const control = oneUnitFuel();
  await expectExec(control.bash, script, ["<%>", "", 0], { env: { FMT: "<%%>" } });
  const reuse = oneUnitFuel();
  await expectExec(reuse.bash, script, ["<café><%><Z>".repeat(512), "", 0], { env: { FMT: "<%s>" } });
  assert.ok(reuse.yields > control.yields, "format reuse adds fuel yields for the same script and arguments");
});

test("printf yields while decoding the format under one-unit fuel", async () => {
  const script = 'printf "$FMT" "$VALUE"';
  const prefix = "café".repeat(512);
  const hex = "\\xc3\\xa9".repeat(1024);
  const escaped = prefix + hex + "|" + hex + "\\xff\\n";
  const literal = prefix + "é".repeat(1024) + "|" + "Ã©".repeat(1024) + "ÿ\n";
  const control = oneUnitFuel();
  await expectExec(control.bash, script, [literal, "", 0], { env: { FMT: literal, VALUE: escaped } });
  const decode = oneUnitFuel();
  await expectExec(decode.bash, script, [literal, "", 0], { env: { FMT: escaped, VALUE: literal } });
  assert.ok(decode.yields > control.yields, "the same decoded format takes extra fuel to scan more escape bytes");
});

test("printf yields while scanning a single %s argument under one-unit fuel", async () => {
  const script = 'printf "$FMT" "$VALUE"';
  const value = "A".repeat(63) + "😀café".repeat(512) + "!";
  const control = oneUnitFuel();
  await expectExec(control.bash, script, ["       A", "", 0], { env: { FMT: "%8c", VALUE: value } });
  const scan = oneUnitFuel();
  await expectExec(scan.bash, script, [value, "", 0], { env: { FMT: "%8s", VALUE: value } });
  assert.ok(scan.yields > control.yields, "%s uses extra fuel to scan the same argument");
  const prefix = "A".repeat(63) + "😀café".repeat(400);
  await expectExec(scan.bash, `printf '%*.*s|%s' -${prefix.length + 3} ${prefix.length + 1} "$VALUE" end`,
    [prefix + "\uFFFD  |end", "", 0], { env: { VALUE: value } });
});

for (const spec of ["s", "c", "b", "d"]) {
  test(`printf yields while padding a %${spec} field under one-unit fuel`, async () => {
    const script = `printf '%*${spec}' "$WIDTH" 7`;
    const narrowBytes = [];
    const narrow = oneUnitFuel({}, narrowBytes);
    await expectExec(narrow.bash, script, ["7", "", 0], { env: { WIDTH: "1" } });
    assert.deepEqual(Buffer.concat(narrowBytes), Buffer.from("7"));
    const wideBytes = [];
    const wide = oneUnitFuel({}, wideBytes);
    const spaces = " ".repeat(99_999);
    await expectExec(wide.bash, script, [spaces + "7", "", 0], { env: { WIDTH: "100000" } });
    assert.deepEqual(Buffer.concat(wideBytes), Buffer.from(spaces + "7"));
    assert.ok(wide.yields > narrow.yields, "wider fields add fuel yields");
    await expectExec(wide.bash, `printf '%*${spec}|%s' "$WIDTH" 7 end`,
      ["7" + spaces + "|end", "", 0], { env: { WIDTH: "-100000" } });
  });

  test(`printf charges work for %${spec} padding`, async () => {
    const bash = new Bash({ executionLimits: { maxWorkUnits: 256 } });
    const script = `printf '%*${spec}' "$WIDTH" 7`;
    await expectExec(bash, script, ["7", "", 0], { env: { WIDTH: "000001" } });
    await expectExec(bash, script, ["", "bash: execution: aggregate work limit exceeded (256)\n", 126], { env: { WIDTH: "100000" } });
  });
}

test("printf yields and charges work for numeric zero padding", async () => {
  const control = oneUnitFuel();
  const script = 'printf "$FMT" -7';
  await expectExec(control.bash, script, ["-07", "", 0], { env: { FMT: "%03d" } });
  for (const [FMT, zeros] of [["%0100000d", 99_998], ["%.100000d", 99_999]]) {
    const probe = oneUnitFuel();
    await expectExec(probe.bash, script, ["-" + "0".repeat(zeros) + "7", "", 0], { env: { FMT } });
    assert.ok(probe.yields > control.yields, FMT);
    await expectExec(new Bash({ executionLimits: { maxWorkUnits: 256 } }), script,
      ["", "bash: execution: aggregate work limit exceeded (256)\n", 126], { env: { FMT } });
  }
});

test("printf resumes operand escape and quoting scans under one-unit fuel", async () => {
  const script = 'printf "$FMT" "$VALUE" end';
  const hex = "\\xf0\\x9f\\x98\\x80".repeat(1_024);
  for (const [FMT, VALUE, expected] of [
    ["%b|%s", hex + "\\xc3\\x28\\cignored", "😀".repeat(1_024) + "Ã("],
    ["%q|%s", "a".repeat(16_384) + "\t", "$'" + "a".repeat(16_384) + "\\t'|end"],
  ]) {
    const control = oneUnitFuel();
    await expectExec(control.bash, script, [VALUE[0], "", 0], { env: { FMT: "%c%.0s", VALUE } });
    const probe = oneUnitFuel();
    await expectExec(probe.bash, script, [expected, "", 0], { env: { FMT, VALUE } });
    assert.ok(probe.yields > control.yields, FMT);
  }
});

test("printf resumes long flags, precision digits, and modifiers under one-unit fuel", async () => {
  const directive = "%" + "-".repeat(8_192) + "." + "0".repeat(8_192) + "1" + "l".repeat(8_192) + "s";
  const script = 'printf "$FMT" "$VALUE" x';
  const control = oneUnitFuel();
  await expectExec(control.bash, script, ["", "", 0], { env: { FMT: "%b" + directive, VALUE: "\\c" } });
  const probe = oneUnitFuel();
  await expectExec(probe.bash, script, ["\\cx", "", 0], { env: { FMT: "%s" + directive, VALUE: "\\c" } });
  assert.ok(probe.yields > control.yields, "the same format needs extra fuel when its directive is reached");
});

test("printf resumes dynamic sizes, numeric values, and time rendering", async () => {
  const zeros = "0".repeat(16_384);
  const value = zeros + "7";
  const control = oneUnitFuel();
  const script = 'printf "$FMT" "$VALUE"';
  await expectExec(control.bash, script, ["0", "", 0], { env: { FMT: "%c", VALUE: value } });
  for (const [FMT, expected] of [["%d", "7"], ["%.1f", "7.0"]]) {
    const probe = oneUnitFuel();
    await expectExec(probe.bash, script, [expected, "", 0], { env: { FMT, VALUE: value } });
    assert.ok(probe.yields > control.yields, FMT);
  }
  await expectExec(control.bash, 'printf "%*.*s" "$WIDTH" "$PRECISION" abc',
    ["    ab", "", 0], { env: { WIDTH: zeros + "6", PRECISION: zeros + "2" } });
  const literal = "x".repeat(8_192);
  await expectExec(control.bash, script, [literal + " +0500|end", "", 0], {
    env: { FMT: "%(" + literal + " %z)T|end", VALUE: value, TZ: "Etc/GMT-" + zeros + "5" },
  });
});

const cat = oracle("cases", "cat", "case");
const catResults = oracle("snapshots", "cat", "snap").steps;
for (const [i, { script }] of cat.steps.entries()) {
  test(`cat oracle: ${script}`, async () => {
    const { stdout, stderr, exitCode } = catResults[i];
    await expectExec(new Bash({ cwd: cat.cwd, files: cat.files }), script, [stdout, stderr, exitCode]);
  });
}

test("cat continues after errors and reads fd 0", async () => {
  const bash = new Bash({ cwd: cat.cwd, files: cat.files });
  await expectExec(bash, "cat B absent b", ["upper\nlower\n", "cat: absent: No such file or directory\n", 1]);
  await expectExec(bash, "cat", ["", "", 0]);
  await expectExec(bash, "cat", ["café\n", "", 0], { stdin: "café\n" });
  await expectExec(bash, "printf ok | cat", ["ok", "", 0]);
});

function oneUnitFuel(options, stdout) {
  let yields = 0;
  let yieldedOutput = 0;
  const bash = new Bash({
    ...options,
    [Symbol.for("@sentropic/bash.internal")]: { onEngine(engine) {
      const run = engine.Fiber.prototype.run;
      const takeStdout = engine.Fiber.prototype.takeStdout;
      let paused = false;
      engine.Fiber.prototype.run = function () {
        const step = run.call(this, 1n);
        paused = step.tag === "out-of-fuel";
        if (paused) yields++;
        return step;
      };
      engine.Fiber.prototype.takeStdout = function (max) {
        const bytes = takeStdout.call(this, max);
        if (paused) yieldedOutput += bytes.length;
        if (stdout && bytes.length > 0) stdout.push(Buffer.from(bytes));
        return bytes;
      };
    } },
  });
  return { bash, get yields() { return yields; }, get yieldedOutput() { return yieldedOutput; } };
}

test("cat resumes a partial VFS read across one-unit fuel slices", async () => {
  const content = "A".repeat(65_535) + "café\n" + "Z".repeat(4096) + "!";
  const probe = oneUnitFuel({ files: { "/input/large": content } });
  await expectExec(probe.bash, "cat /input/large", [content, "", 0]);
  assert.ok(probe.yields > 1, "the production kernel yielded repeatedly");
});

function mountedRam(files, beforeRead = async () => {}, onRead = () => {}) {
  const ram = new InMemoryFs(files);
  return {
    stat: ram.stat.bind(ram),
    lstat: ram.lstat.bind(ram),
    readdirWithFileTypes: ram.readdirWithFileTypes.bind(ram),
    async readFileBuffer(path) {
      await beforeRead(path);
      const bytes = await ram.readFileBuffer(path);
      onRead(bytes.length);
      return bytes;
    },
  };
}

test("cat reads delayed chunks from a RAM root supplied through fs", async () => {
  const large = "a".repeat(255) + "é";
  const reads = [];
  const fs = mountedRam({ ...cat.files, "/input/empty": "", "/input/large": large }, async (path) => {
    await new Promise((resolve) => setImmediate(resolve));
    reads.push(path);
  });
  const bash = new Bash({ cwd: cat.cwd, fs });
  await expectExec(bash, "cat 'source note'", [cat.files["/input/source note"], "", 0]);
  await expectExec(bash, "cat empty large", [large, "", 0]);
  await expectExec(bash, "cat absent B", ["upper\n", "cat: absent: No such file or directory\n", 1]);
  await expectExec(bash, "cat large large", [large + large, "", 0]);
  assert.deepEqual(reads, ["/input/source note", "/input/empty", "/input/large",
    "/input/B", "/input/large", "/input/large"]);
});

for (const command of ["cat", "grep -n MATCH"]) {
  test(`${command} fetches mounted RAM bytes linearly`, async () => {
    for (const size of [1024, 4096]) {
      const content = "x\n".repeat((size - 6) / 2) + "MATCH\n";
      let fetched = 0;
      const fs = mountedRam({ "/input/file": content }, undefined, (bytes) => { fetched += bytes; });
      const bash = new Bash({ cwd: "/input", fs });
      const stdout = command === "cat" ? content : `${(size - 6) / 2 + 1}:MATCH\n`;
      await expectExec(bash, `${command} file`, [stdout, "", 0]);
      assert.equal(fetched, size, `${size}-byte file`);
    }
  });
}

test("aborting a mounted read releases its snapshot before the next exec", async () => {
  const content = "x".repeat(513);
  const abort = new AbortController();
  let reads = 0;
  const fs = mountedRam({ "/input/file": content }, () => { reads++; });
  const bash = new Bash({ cwd: "/input", fs,
    [Symbol.for("@sentropic/bash.internal")]: { onHostCall(req) {
      if (req.tag === "fs-batch" && req.val.ops.some((op) => op.tag === "read-file" && op.val.offset === 256n)) {
        abort.abort();
      }
    } },
  });
  await expectExec(bash, "cat file", [content.slice(0, 256), "bash: execution aborted\n", 124], { signal: abort.signal });
  assert.equal(reads, 1);
  await expectExec(bash, "cat file", [content, "", 0]);
  assert.equal(reads, 2);
});

test("a mounted read checks its snapshot budget before fetching the file", async () => {
  let reads = 0;
  const fs = mountedRam({ "/input/large": "x".repeat(65537), "/input/small": "ok" }, () => { reads++; });
  const bash = new Bash({ cwd: "/input", fs, executionLimits: { maxLiveBytes: 65536 } });
  await expectExec(bash, "cat large", ["", "bash: maxLiveBytes exceeded\n", 126]);
  assert.equal(reads, 0);
  await expectExec(bash, "cat small", ["ok", "", 0]);
  assert.equal(reads, 1);
});

for (const mounted of [false, true]) {
  test(`ls lists, prints file operands and reports missing paths on a ${mounted ? "mounted" : "local"} root`, async () => {
    const { cwd, files, steps } = oracle("cases", "pwd-ls", "case");
    const bash = new Bash({ cwd, ...(mounted ? { fs: mountedRam(files) } : { files }) });
    const { steps: expected } = oracle("snapshots", "pwd-ls", "snap");
    for (const [i, { script }] of steps.entries()) {
      const { stdout, stderr, exitCode } = expected[i];
      await expectExec(bash, script, [stdout, stderr, exitCode]);
    }
    const extra = { "/input/sort/\uE000": "", "/input/sort/𐀀": "", "/input/empty/.hidden": "" };
    const nested = new Bash({ cwd, ...(mounted ? { fs: mountedRam(extra) } : { files: extra }) });
    await expectExec(nested, "ls ./sort", ["𐀀\n\uE000\n", "", 0]);
    await expectExec(nested, "ls empty", ["", "", 0]);
  });
}

test("ls rejects traversal overflow on local and mounted roots", async () => {
  const files = { "/input/a": "", "/input/b": "" };
  for (const source of [{ files }, { fs: mountedRam(files) }, { fs: new InMemoryFs(files) }]) {
    for (const limit of ["maxTraversalEntries", "maxTraversalWork"]) {
      const bash = new Bash({ cwd: "/input", executionLimits: { [limit]: 1 }, ...source });
      await expectExec(bash, "ls", ["", `bash: ${limit} exceeded\n`, 126]);
    }
    const bash = new Bash({ cwd: "/input", executionLimits: { maxTraversalEntries: 2 }, ...source });
    await expectExec(bash, "ls", ["a\nb\n", "", 0]);
  }
});

test("ls bounds the volume scan for a sparse directory on both roots", async () => {
  const files = { "/input/only": "" };
  for (let i = 0; i < 128; i++) files[`/else/f${i}`] = "";
  const jco = await import("../packages/bash-jco/dist/js/index.js");
  for (const [Shell, source] of [
    [Bash, { files }],
    [Bash, { fs: new InMemoryFs(files) }],
    [jco.Bash, { fs: new jco.InMemoryFs(files) }],
  ]) {
    const options = { cwd: "/input", ...source };
    const limited = new Shell({ ...options, executionLimits: { maxTraversalWork: 4 } });
    await expectExec(limited, "ls", ["", "bash: maxTraversalWork exceeded\n", 126]);
    if (source.fs) assert.deepEqual(await source.fs.readdir("/input"), ["only"]);
    const higher = new Shell({ ...options, executionLimits: { maxTraversalWork: 512 } });
    await expectExec(higher, "ls", ["only\n", "", 0]);
  }
});

test("local ls resumes a 1024-file listing under one-unit fuel", async () => {
  const names = Array.from({ length: 1022 }, (_, i) => String(i).padStart(4, "0"));
  names.push("𐀀", "\uE000");
  const files = Object.fromEntries(names.map((name) => [`/input/${name}`, ""]));
  const probe = oneUnitFuel({ cwd: "/input", files });
  const expected = names.join("\n") + "\n";
  await expectExec(probe.bash, "ls", [expected, "", 0]);
  assert.ok(probe.yieldedOutput > 0 && probe.yieldedOutput < Buffer.byteLength(expected),
    "stdout made progress before the listing completed");
  assert.ok(probe.yields > 1, `expected repeated fuel yields, got ${probe.yields}`);
});

test("kernel-mounted ls charges visited keys to the remaining execution work", async () => {
  const jco = await import("../packages/bash-jco/dist/js/index.js");
  for (const { Bash: Shell, InMemoryFs: Volume } of [{ Bash, InMemoryFs }, jco]) {
    const files = { "/input/only": "" };
    for (let i = 0; i < 144; i++) files[`/else/f${i}`] = "";
    const executionLimits = { maxWorkUnits: 256 };
    // Keep the scan workload independent of how many command stubs the registry seeds.
    const options = { cwd: "/input", executionLimits, commands: ["ls"] };
    const shell = new Shell({ ...options, fs: new Volume(files) });
    const failure = "bash: execution: aggregate work limit exceeded (256)\n";
    await expectExec(shell, "ls", ["only\n", "", 0]);
    await expectExec(shell, "ls; ls", ["only\n", failure, 126]);
    for (let i = 144; i < 1024; i++) files[`/else/f${i}`] = "";
    await expectExec(new Shell({ ...options, fs: new Volume(files) }), "ls", ["", failure, 126]);
  }
});

test("kernel-mounted ls stops at the entry cap before later traversal work", async () => {
  const files = Object.fromEntries(Array.from({ length: 64 }, (_, i) => [`/input/f${i}`, ""]));
  const jco = await import("../packages/bash-jco/dist/js/index.js");
  for (const { Bash: Shell, InMemoryFs: Volume } of [{ Bash, InMemoryFs }, jco]) {
    const fs = new Volume(files);
    const options = { cwd: "/input", fs, executionLimits: { maxTraversalEntries: 1, maxTraversalWork: 32 } };
    await expectExec(new Shell(options), "ls", ["", "bash: maxTraversalEntries exceeded\n", 126]);
    assert.equal((await fs.readdir("/input")).length, 64);
  }
});

test("mounted ls orders and prints a 1024-file listing across fuel slices", async () => {
  const names = Array.from({ length: 1022 }, (_, i) => String(i).padStart(4, "0"));
  names.push("𐀀", "\uE000");
  const files = Object.fromEntries(names.map((name) => [`/input/${name}`, ""]));
  const expected = names.join("\n") + "\n";
  for (const fs of [new InMemoryFs(files), mountedRam(files)]) {
    const probe = oneUnitFuel({ cwd: "/input", fs });
    await expectExec(probe.bash, "ls", [expected, "", 0]);
    assert.ok(probe.yields > 64, "fuel pauses span ordering as well as output");
    assert.ok(probe.yieldedOutput > 0 && probe.yieldedOutput < Buffer.byteLength(expected));
  }
});

test("grep -n matches the numbered-pipe, grep-file and stdin oracles", async () => {
  for (const name of ["numbered-pipe", "grep-file", "stdin"]) {
    const { cwd, files, steps } = oracle("cases", name, "case");
    const { steps: expected } = oracle("snapshots", name, "snap");
    const bash = new Bash({ cwd, fs: mountedRam(files) });
    for (const [i, { script, stdin }] of steps.entries()) {
      const { stdout, stderr, exitCode } = expected[i];
      await expectExec(bash, script, [stdout, stderr, exitCode], { stdin });
    }
  }
});

test("grep yields while processing short lines and emitting a long line", async () => {
  const many = oneUnitFuel();
  await expectExec(many.bash, "grep -n z", ["", "", 1], { stdin: "\n".repeat(256) });
  assert.ok(many.yields > 8, "many lines in one input chunk yield");
  const long = oneUnitFuel();
  const line = "x".repeat(32_768);
  await expectExec(long.bash, "grep -n x", [`1:${line}\n`, "", 0], { stdin: line });
  assert.ok(long.yieldedOutput > 0 && long.yieldedOutput < line.length + 3);
});

test("grep resumes matching a single long line under one-unit fuel", async () => {
  const line = "a".repeat(255) + "é" + "b".repeat(65_280) + "z";
  const options = { stdin: line };
  const early = oneUnitFuel();
  await expectExec(early.bash, "grep -n '^a'", [`1:${line}\n`, "", 0], options);
  const late = oneUnitFuel();
  await expectExec(late.bash, "grep -n '^a*éb*z$'", [`1:${line}\n`, "", 0], options);
  assert.ok(late.yields > early.yields + 8, "the spanning match adds fuel pauses");
  await expectExec(late.bash, "grep -n '^a*éb*y$'", ["", "", 1], options);
});

test("grep checks the output cap before streaming a matched line", async () => {
  const bash = new Bash({ executionLimits: { maxOutputSize: 1024 } });
  await expectExec(bash, "grep -n x", [
    "", "bash: pipeline: total output size exceeded (>1024 bytes), increase executionLimits.maxOutputSize\n", 126,
  ], { stdin: "x".repeat(2048) });
});

test("cat charges repeated file reads for the resolved path length", async () => {
  const cwd = "/" + "d".repeat(4096);
  const file = "x".repeat(8192);
  const bash = new Bash({ cwd, files: { [`${cwd}/file`]: file }, executionLimits: { maxWorkUnits: 256 } });
  const { stdout, stderr, exitCode } = await bash.exec("cat file", { rawScript: true });
  assert.equal(exitCode, 126);
  assert.equal(stderr, "bash: execution: aggregate work limit exceeded (256)\n");
  assert.ok(stdout.length > 0 && stdout.length < file.length);
  assert.equal(stdout, file.slice(0, stdout.length));
});

test("local scratch redirection matches the scratch and empty-file oracles", async () => {
  for (const name of ["scratch", "empty-redirect"]) {
    const { cwd, files, steps } = oracle("cases", name, "case");
    const expected = oracle("snapshots", name, "snap");
    const bash = new Bash({ cwd, files });
    await bash.fs.mkdir("/scratch");
    for (const [i, { script }] of steps.entries()) {
      const { stdout, stderr, exitCode } = expected.steps[i];
      await expectExec(bash, script, [stdout, stderr, exitCode]);
    }
    for (const [path, entry] of Object.entries(expected.fs)) {
      assert.equal((await bash.fs.stat(path)).mode, entry.mode);
      assert.deepEqual(await bash.fs.readFileBuffer(path), Uint8Array.from(Buffer.from(entry.content.base64, "base64")));
    }
  }
});

test("local redirection resumes under one-unit fuel and scopes the sink to one stage", async () => {
  const content = "a".repeat(32_768);
  const probe = oneUnitFuel({ files: { "/input": content } });
  await expectExec(probe.bash, "cat absent /input > /note | cat; printf after", [
    "after", "cat: absent: No such file or directory\n", 0,
  ]);
  assert.equal(await probe.bash.fs.readFile("/note"), content);
  assert.ok(probe.yields > 16, "reading and flushing the file both spend fuel");
});

test("the redirect target fold yields under one-unit fuel", async () => {
  const control = oneUnitFuel();
  await expectExec(control.bash, "echo ok > /note", ["", "", 0]);
  const fragmented = oneUnitFuel();
  await expectExec(fragmented.bash, "echo ok > /n" + "''".repeat(256) + '"o"te', ["", "", 0]);
  assert.equal(await fragmented.bash.fs.readFile("/note"), "ok\n");
  assert.ok(fragmented.yields > control.yields + 8);
});

test("the redirect target cap admits its boundary and refuses one byte above", async () => {
  const bash = new Bash();
  const target = "/" + "a".repeat(1023);
  await expectExec(bash, `echo ok > ${target}`, ["", "", 0]);
  assert.equal(await bash.fs.readFile(target), "ok\n");
  const result = await bash.exec(`echo too-long > ${target}x`, { rawScript: true });
  assert.equal(result.exitCode, 126);
  assert.equal(result.stdout, "");
  assert.equal(await bash.fs.exists(target + "x"), false);
});

test("a short relative redirect works in a cwd longer than the folded word cap", async () => {
  const cwd = "/deep".repeat(230);
  const bash = new Bash({ cwd });
  await expectExec(bash, "printf note > note", ["", "", 0]);
  assert.equal(await bash.fs.readFile(`${cwd}/note`), "note");
});
