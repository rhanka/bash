// Fail early on the branch-scope rule also exercised by l1b-exec.test.mjs.
// A merged tree may already have removed the branch declaration.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";

const { exceptionIdPattern, forbiddenPathDefaults } = JSON.parse(readFileSync("harness.profile.json", "utf8"));
// A PR checkout includes main's changes in its synthetic merge. Compare
// the topic to its merge base instead. A push covers every commit since before.
const { BASE_SHA: base, PR_HEAD_SHA: head } = process.env;
const range = head ? `${base}...${head}` : `${base}..HEAD`;
const protectedPaths = base && !/^0+$/.test(base)
  ? execFileSync("git", ["diff", "--name-only", "--no-renames", "-z", range, "--", ...forbiddenPathDefaults],
      { encoding: "utf8" }).split("\0").filter(Boolean)
  : [];
for (const file of protectedPaths) console.log("Protected path", file);

if (existsSync("BRANCH.md")) {
  const pattern = new RegExp(exceptionIdPattern);
  const branch = readFileSync("BRANCH.md", "utf8");
  let declared = false;
  for (const [, id] of branch.matchAll(/^\s*- (?:\*\*)?(BR\S+-EX\d+)\b/gm)) {
    if (!pattern.test(id)) throw new Error(`Invalid scope exception ${id}`);
    declared = true;
    console.log("Branch scope exception", id);
  }
  if (protectedPaths.length && !declared) throw new Error("Protected paths changed without a scope exception in BRANCH.md");
}
