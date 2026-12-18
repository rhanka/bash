// Fail early on the branch-scope rule also exercised by l1b-exec.test.mjs.
// A merged tree may already have removed the branch declaration.
import { existsSync, readFileSync } from "node:fs";

if (existsSync("BRANCH.md")) {
  const { exceptionIdPattern } = JSON.parse(readFileSync("harness.profile.json", "utf8"));
  const pattern = new RegExp(exceptionIdPattern);
  const branch = readFileSync("BRANCH.md", "utf8");
  for (const [, id] of branch.matchAll(/^\s*- (?:\*\*)?(BR\S+-EX\d+)\b/gm)) {
    if (!pattern.test(id)) throw new Error(`Invalid scope exception ${id}`);
    console.log("Branch scope exception", id);
  }
}
