import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { spawnSync } from "node:child_process";
import { repoRoot, scratch } from "./helpers.mjs";
import { pins, readJson, sha256, sha256File, splitPin, verifiedSplitBin } from "../tools/lib.mjs";

const script = join(repoRoot, "tools", "fetch-tools.mjs");

function fixture(hashOverride, { symlink = false, url, extract } = {}) {
  const dir = scratch("fetch");
  const src = join(dir, "src", "toolpkg");
  mkdirSync(src, { recursive: true });
  writeFileSync(join(src, "tool"), "#!/bin/sh\n");
  if (symlink) symlinkSync("/etc/passwd", join(src, "link"));
  const archive = join(dir, "toolpkg.tar.gz");
  const t = spawnSync("tar", ["-czf", archive, "-C", join(dir, "src"), "toolpkg"]);
  assert.equal(t.status, 0);
  const pin = { name: "faketool", version: "1.0.0", url: url ?? pathToFileURL(archive).href, sha256: hashOverride ?? sha256File(archive), bin: "tool", ...(extract && { extract }) };
  const pinsFile = join(dir, "pins.json");
  writeFileSync(pinsFile, JSON.stringify({ tools: [pin] }));
  const tools = join(dir, "tools");
  return { dir, pinsFile, tools, marker: join(tools, "faketool-1.0.0", ".verified") };
}

const run = (f, ...args) =>
  spawnSync("node", [script, "--skip-npm", ...args], {
    encoding: "utf8",
    env: { ...process.env, SENTROPIC_PINS: f.pinsFile, SENTROPIC_TOOLS_DIR: f.tools },
  });

test("an altered pin hash fails and leaves no marker", () => {
  const f = fixture("f".repeat(64));
  const r = run(f);
  assert.notEqual(r.status, 0);
  assert.match(r.stdout, /hash mismatch/);
  assert.equal(existsSync(f.marker), false);
});

test("--offline with a missing tool fails", () => {
  const f = fixture();
  const r = run(f, "--offline");
  assert.notEqual(r.status, 0);
  assert.equal(existsSync(f.marker), false);
});

test("a matching hash is verified, and then --offline succeeds", () => {
  const f = fixture();
  assert.equal(run(f).status, 0);
  assert.equal(existsSync(f.marker), true);
  assert.equal(run(f, "--offline").status, 0);
});

test("an archive holding a symbolic link is refused and leaves no marker", () => {
  const f = fixture(undefined, { symlink: true });
  const r = run(f);
  assert.notEqual(r.status, 0);
  assert.match(r.stdout, /symbolic links/);
  assert.equal(existsSync(f.marker), false);
});

test("a tampered cached binary is not trusted by --offline", () => {
  const f = fixture();
  assert.equal(run(f).status, 0);
  writeFileSync(join(f.tools, "faketool-1.0.0", "tool"), "#!/bin/sh\necho tampered\n");
  const r = run(f, "--offline");
  assert.notEqual(r.status, 0);
  assert.match(r.stdout, /does not match the hash recorded/);
});

test("a committed pin that is not https is refused outside the test hook", () => {
  const f = fixture(undefined, { url: "http://example.invalid/x.tar.gz" });
  // SENTROPIC_PINS is the test hook; without it the pins file is the repository one, so exercise the
  // https rule through the per-pin check: an http URL is refused even with the hook.
  const r = run(f);
  assert.notEqual(r.status, 0);
  assert.match(r.stdout, /url is not https/);
});

test("an extract list keeps only the named members of the archive", () => {
  // The symbolic link is outside the extract list, so it is never written and the pin verifies.
  const f = fixture(undefined, { symlink: true, extract: ["toolpkg/tool"] });
  const r = run(f);
  assert.equal(r.status, 0, r.stdout);
  assert.equal(existsSync(join(f.tools, "faketool-1.0.0", "link")), false);
  assert.equal(run(f, "--offline").status, 0);
});

test("an extract list with an option-like or parent member is refused", () => {
  for (const member of ["--to-command=sh", "toolpkg/../x"]) {
    const r = run(fixture(undefined, { extract: [member] }));
    assert.notEqual(r.status, 0);
    assert.match(r.stdout, /invalid extract list/);
  }
});

test("extraction does not depend on the archive file under dl", () => {
  // The `dl` path is occupied by a directory, so the cache copy cannot be written there. Extraction reads
  // the verified buffer from stdin, so the pin still verifies and the tool is still installed.
  const f = fixture();
  mkdirSync(join(f.tools, "dl", "faketool-1.0.0.tar.gz"), { recursive: true });
  const r = run(f);
  assert.equal(r.status, 0, r.stdout);
  assert.equal(readFileSync(join(f.tools, "faketool-1.0.0", "tool"), "utf8"), "#!/bin/sh\n");
});

test("--skip-binaryen tolerates a directory holding no binaryen tool", () => {
  // The pin set is the pinned Binaryen entry alone: with the flag the run does not look at it, so a
  // tools directory without that tool still succeeds. Without the flag it fails for the missing tool.
  const dir = scratch("fetch-skip");
  const pinsFile = join(dir, "pins.json");
  const binaryen = readJson(join(repoRoot, "tools", "pins.json")).tools.find((p) => p.name === "binaryen");
  writeFileSync(pinsFile, JSON.stringify({ tools: [binaryen] }));
  const tools = join(dir, "tools");
  const skip = (flag) =>
    spawnSync("node", [script, "--skip-npm", "--offline", ...(flag ? ["--skip-binaryen"] : [])], {
      encoding: "utf8",
      env: { ...process.env, SENTROPIC_PINS: pinsFile, SENTROPIC_TOOLS_DIR: tools },
    });
  assert.notEqual(skip(false).status, 0);
  assert.equal(skip(true).status, 0);
});

const splitFlag = "--with-wasm-split";

test("the splitter inherits the committed Binaryen archive without changing the pins", () => {
  const list = pins();
  const before = structuredClone(list);
  const opt = before.find((p) => p.name === "binaryen");
  const split = splitPin(list);
  assert.deepEqual(list, before);
  assert.deepEqual(split, {
    ...opt, name: "binaryen-split", bin: "bin/wasm-split", extract: ["binaryen-version_132/bin/wasm-split"],
  });
  assert.equal(split.sha256, "195ddc94f9bc89f45abdabb0b9eea86023d727ba90eac8b35b80f2544fc30572");
  assert.deepEqual(splitPin(), split);
});

test("split derivation requires one exact optimizer pin and no sibling", () => {
  const opt = pins().find((p) => p.name === "binaryen");
  for (const list of [
    [], [opt, opt], [opt, splitPin()], [{ ...opt, version: "133" }], [{ ...opt, bin: "wasm-opt" }],
    [{ ...opt, extract: undefined }], [{ ...opt, extract: ["other/bin/wasm-opt"] }],
    [{ ...opt, extract: [...opt.extract, "extra"] }],
  ]) {
    assert.throws(() => splitPin(list), /unexpected Binaryen split pin/);
  }
});

function binaryenFixture({ missingSplit = false, wrongHash = false } = {}) {
  const dir = scratch("fetch-binaryen");
  const pkg = "binaryen-version_132";
  const bin = join(dir, pkg, "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "wasm-opt"), "optimizer");
  if (!missingSplit) writeFileSync(join(bin, "wasm-split"), "splitter");
  const archive = join(dir, "binaryen.tar.gz");
  const tar = spawnSync("tar", ["-czf", archive, "-C", dir, pkg]);
  assert.equal(tar.status, 0, String(tar.stderr));
  const pin = {
    name: "binaryen", version: "132", bin: "bin/wasm-opt", extract: [pkg + "/bin/wasm-opt"],
    url: pathToFileURL(archive).href, sha256: wrongHash ? "0".repeat(64) : sha256File(archive),
  };
  const pinsFile = join(dir, "pins.json");
  writeFileSync(pinsFile, JSON.stringify({ tools: [pin] }));
  const root = join(dir, "root");
  mkdirSync(join(root, "tools"), { recursive: true });
  const httpsPin = { ...pin, url: "https://example.invalid/binaryen.tar.gz" };
  writeFileSync(join(root, "tools", "pins.json"), JSON.stringify({ tools: [httpsPin] }));
  const tools = join(dir, "tools");
  const opt = join(tools, "binaryen-132");
  const split = join(tools, "binaryen-split-132");
  return { pinsFile, root, tools, opt, split, digest: pin.sha256 };
}

test("conflicting flags and unexpected pins fail before acquisition", () => {
  const f = binaryenFixture();
  const conflict = run(f, splitFlag, "--skip-binaryen");
  assert.equal(conflict.status, 1);
  assert.equal(conflict.stdout, "conflicting Binaryen flags\n");
  const other = fixture();
  const bad = run(other, splitFlag);
  assert.equal(bad.status, 1);
  assert.equal(bad.stdout, "unexpected Binaryen split pin\n");
  assert.equal(existsSync(f.tools), false);
  assert.equal(existsSync(other.tools), false);
  writeFileSync(other.pinsFile, "{}");
  const missing = run(other, splitFlag);
  assert.equal(missing.status, 1);
  assert.equal(missing.stdout, "unexpected Binaryen split pin\n");
});

test("the optimizer and splitter verify independently across offline runs and tampering", () => {
  const f = binaryenFixture();
  const initial = run(f);
  assert.equal(initial.status, 0, initial.stdout);
  assert.equal(initial.stdout, "tool binaryen 132 verified\n");
  assert.equal(existsSync(join(f.opt, "bin", "wasm-split")), false);
  assert.equal(existsSync(f.split), false);
  assert.equal(run(f, "--offline").status, 0);
  const miss = run(f, "--offline", splitFlag);
  assert.equal(miss.status, 1);
  assert.match(miss.stdout, /binaryen-split 132 ERROR offline and not verified: missing .verified/);

  const installed = run(f, splitFlag);
  assert.equal(installed.status, 0, installed.stdout);
  assert.equal(run(f, "--offline", splitFlag).status, 0);
  assert.equal(existsSync(join(f.split, "bin", "wasm-opt")), false);
  for (const [dir, content] of [[f.opt, "optimizer"], [f.split, "splitter"]]) {
    assert.equal(readFileSync(join(dir, ".verified"), "utf8"), `${f.digest}\nbin ${sha256(content)}\n`);
  }
  const exe = join(f.split, "bin", "wasm-split");
  assert.equal(verifiedSplitBin(f.tools, f.root), exe);
  writeFileSync(exe, "altered");
  assert.throws(() => verifiedSplitBin(f.tools, f.root), /does not match the hash recorded/);
  const altered = run(f, "--offline", splitFlag);
  assert.equal(altered.status, 1);
  assert.match(altered.stdout, /binaryen-split 132 ERROR offline .*does not match the hash recorded/);
  assert.equal(run(f, "--offline").status, 0);
});

test("a missing splitter or incorrect archive digest leaves no split marker", () => {
  for (const [options, error] of [
    [{ missingSplit: true }, /binaryen-split 132 ERROR extraction failed/],
    [{ wrongHash: true }, /binaryen-split 132 ERROR hash mismatch/],
  ]) {
    const f = binaryenFixture(options);
    const r = run(f, splitFlag);
    assert.equal(r.status, 1);
    assert.match(r.stdout, error);
    assert.equal(existsSync(join(f.split, ".verified")), false);
    assert.throws(() => verifiedSplitBin(f.tools, f.root), /missing .verified/);
  }
});

const splitCI = process.env.GITHUB_ACTIONS === "true" && process.platform === "linux" && process.arch === "x64";
test("the pinned Linux x64 splitter supports the required CLI", { skip: !splitCI }, () => {
  const env = { ...process.env, SENTROPIC_TOOLS_DIR: scratch("fetch-split-ci") };
  delete env.SENTROPIC_PINS;
  const check = (cmd, args) => {
    const r = spawnSync(cmd, args, { cwd: repoRoot, env, encoding: "utf8" });
    assert.ifError(r.error);
    const output = r.stdout + r.stderr;
    assert.equal(r.status, 0, output);
    return output;
  };
  check(process.execPath, [script, "--skip-npm", splitFlag]);
  check(process.execPath, [script, "--skip-npm", "--offline", splitFlag]);
  const exe = verifiedSplitBin(env.SENTROPIC_TOOLS_DIR);
  assert.match(check(exe, ["--version"]), /\b132\b/);
  const help = check(exe, ["--help"]);
  for (const flag of ["--multi-split", "--manifest", "--out-prefix", "--placeholdermap", "--no-placeholders", "--symbolmap", "--output"]) {
    assert.ok(help.includes(flag), `missing ${flag}`);
  }
});
