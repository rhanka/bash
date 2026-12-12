// The corpus case model: one JSON object per line of `proto/bc/corpus/hand/<stage>.jsonl`; a case is a
// script, optional standard input, fixture, environment and limits (3.7), `expect` the recorded result.
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const STAGES = ["A", "B", "C", "D", "P"];
export const CLASSES = ["ok", "err", "unsupported"];
const KEYS = ["id", "stage", "class", "title", "script", "stdin", "stdinKind", "args", "files", "host", "cwd", "env", "limits", "expect"];
const isObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const isMap = (v) => isObj(v) && Object.values(v).every((x) => typeof x === "string");

/** Throws a ValidationError naming the file and the line of the first malformed case. */
export function validateCase(c, file, at) {
  const bad = (m) => {
    throw new Error(`${file}:${at}: ${m}`);
  };
  if (!isObj(c)) bad("a case must be an object");
  for (const k of Object.keys(c)) if (!KEYS.includes(k)) bad(`unknown key "${k}"`);
  if (typeof c.id !== "string" || !/^[a-p]\/[a-z0-9][A-Za-z0-9-]*$/.test(c.id)) bad(`invalid id ${JSON.stringify(c.id)}`);
  if (!STAGES.includes(c.stage)) bad(`stage must be one of ${STAGES.join(",")}`);
  if (c.id.split("/")[0] !== c.stage.toLowerCase()) bad("the id prefix must be the stage");
  if (!CLASSES.includes(c.class)) bad(`class must be one of ${CLASSES.join(",")}`);
  if (typeof c.script !== "string" || c.script === "") bad("script must be a non-empty string");
  for (const k of ["title", "stdin", "cwd", "expect"]) if (c[k] !== undefined && typeof c[k] !== "string" && k !== "expect") bad(`${k} must be a string`);
  if (c.stdinKind !== undefined && !["text", "bytes"].includes(c.stdinKind)) bad('stdinKind must be "text" or "bytes"');
  if (c.args !== undefined && !(Array.isArray(c.args) && c.args.every((a) => typeof a === "string"))) bad("args must be strings");
  for (const k of ["files", "env"]) if (c[k] !== undefined && !isMap(c[k])) bad(`${k} must map names to strings`);
  if (c.limits !== undefined && !isObj(c.limits)) bad("limits must be an object");
  if (c.host !== undefined && typeof c.host !== "boolean") bad("host must be a boolean");
  if (c.expect !== undefined && !isObj(c.expect)) bad("expect must be an object");
  return c;
}

/** Loads one JSONL set; returns its cases and the file they came from. */
export function loadSet(file) {
  const cases = [];
  readFileSync(file, "utf8").split("\n").forEach((line, i) => {
    if (line.trim() === "") return;
    let c;
    try {
      c = JSON.parse(line);
    } catch (e) {
      throw new Error(`${file}:${i + 1}: ${e.message}`);
    }
    cases.push(validateCase(c, file, i + 1));
  });
  return cases;
}

/** Every `*.jsonl` of a directory, sorted by name. */
export function loadDir(dir) {
  if (!existsSync(dir)) return [];
  return readdirSync(dir).filter((f) => f.endsWith(".jsonl")).sort().flatMap((f) => loadSet(join(dir, f)));
}

/** Rewrites a set with one line per case, in the order given: the recorder's output form. */
export function writeSet(file, cases) {
  writeFileSync(file, cases.map((c) => JSON.stringify(c)).join("\n") + "\n");
}

/** The fields of a case that the engine needs, without its recorded expectation. */
export function inputOf(c) {
  const { expect, ...input } = c;
  return input;
}
