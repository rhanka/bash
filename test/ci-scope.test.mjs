import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { repoRoot, scratch } from "./helpers.mjs";

test("scope checks isolate a PR from protected changes on main and keep the full push range", (t) => {
  const cwd = scratch("ci-scope");
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", [
    "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", ...args,
  ], { cwd, encoding: "utf8" }).trim();
  const commit = (file) => {
    writeFileSync(join(cwd, file), "No exceptions\n");
    git("add", file);
    git("commit", "-qm", "Add " + file);
    return git("rev-parse", "HEAD");
  };
  const scope = (base, head = "") => spawnSync(process.execPath, [join(repoRoot, "tools/ci-scope.mjs")], {
    cwd, encoding: "utf8", env: { ...process.env, BASE_SHA: base, PR_HEAD_SHA: head },
  });

  git("init", "-q", "-b", "main");
  copyFileSync(join(repoRoot, "harness.profile.json"), join(cwd, "harness.profile.json"));
  const fork = commit("README.md");
  git("switch", "-qc", "topic");
  const topic = commit("BRANCH.md");
  git("switch", "-q", "main");
  const tip = commit("Makefile");
  git("merge", "-q", "--no-edit", "topic");

  // HEAD is the synthetic merge. Neither a stale event base nor today's
  // main tip should charge the topic for main's Makefile.
  for (const base of [fork, tip]) {
    const pr = scope(base, topic);
    assert.equal(pr.status, 0, pr.stdout + pr.stderr);
    assert.equal(pr.stdout, "");
  }
  const push = scope(fork);
  assert.equal(push.status, 1);
  assert.match(push.stdout, /Protected path Makefile/);
  assert.match(push.stderr, /without a scope exception/);

  git("switch", "-q", "topic");
  const protectedHead = commit("LICENSE");
  git("switch", "-q", "main");
  git("merge", "-q", "--no-edit", "topic");
  const pr = scope(tip, protectedHead);
  assert.equal(pr.status, 1);
  assert.equal(pr.stdout.trim(), "Protected path LICENSE");
  assert.match(pr.stderr, /without a scope exception/);
});

test("the scope step receives both PR tips and the push predecessor", () => {
  const workflow = readFileSync(join(repoRoot, ".github/workflows/check.yml"), "utf8");
  assert.match(workflow, /BASE_SHA: \$\{\{ github\.event\.pull_request\.base\.sha \|\| github\.event\.before \}\}/);
  assert.match(workflow, /PR_HEAD_SHA: \$\{\{ github\.event\.pull_request\.head\.sha \}\}/);
});
