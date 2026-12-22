import { readFileSync, readdirSync } from "node:fs";

// Frozen from the L2 assertions. Each new registration owns a separate JSON fragment.
const BASE_NAMES = `awk base64 basename bash cat chmod clear column comm cp cut date diff dirname echo egrep env
expand expr fgrep find fold grep head hostname join ln ls mkdir mktemp mv nl paste printenv
printf pwd readlink rev rm rmdir sed seq sh sleep sort stat tac tail tee time timeout touch tr
unexpand uniq wc which whoami xargs yes`.split(/\s+/);
const BASE_FLAGS = {
  awk: ["-F", "-v"],
  base64: ["-d", "-w"],
  basename: ["-a", "-s"],
  bash: ["-c"],
  cat: ["-A", "-b", "-e", "-n", "-s", "-t", "-v"],
  chmod: ["-R", "-v"],
  column: ["-t", "-s", "-o", "-c", "-n"],
  comm: ["-1", "-2", "-3"],
  cp: ["-r", "-R", "-n", "-p", "-v"],
  cut: ["-d", "-f", "-c", "-s"],
  date: ["-d", "-u", "-I", "-R"],
  diff: ["--normal", "-u", "--unified", "-c", "--context", "-q", "--brief", "-s", "--report-identical-files", "-i", "--ignore-case", "--help", "--version"],
  echo: ["-n", "-e", "-E"],
  env: ["-i", "-u"],
  expand: ["-t", "-i"],
  find: ["-name", "-iname", "-type", "-empty", "-maxdepth", "-mindepth", "-print", "-print0", "-printf", "-delete"],
  fold: ["-w", "-s", "-b"],
  grep: ["-E", "-F", "-P", "-i", "-v", "-w", "-x", "-c", "-l", "-L", "-n", "-h", "-o", "-q", "-r", "-m", "-A", "-B", "-C", "-e", "-f", "-R", "--recursive", "--include", "--exclude", "--exclude-dir"],
  head: ["-n", "-c", "-q", "-v"],
  join: ["-1", "-2", "-t", "-a", "-v", "-e", "-o", "-i"],
  ln: ["-s", "-f", "-n", "-v"],
  ls: ["-a", "-d", "-l", "-r", "-t", "-S", "-R", "-A", "-1", "-F", "-h"],
  mkdir: ["-p", "-v"],
  mktemp: ["-d", "-u", "-q", "-p", "-t"],
  mv: ["-f", "-n", "-v"],
  nl: ["-b", "-n", "-w", "-s", "-v", "-i"],
  paste: ["-d", "-s"],
  printf: ["-v"],
  readlink: ["-f", "-e"],
  rm: ["-r", "-f", "-v"],
  rmdir: ["-p", "-v"],
  sed: ["-n", "-e", "-i", "-E", "-r"],
  seq: ["-w", "-s"],
  sh: ["-c"],
  sort: ["-r", "-n", "-u", "-f", "-h", "-V", "-d", "-M", "-b", "-s", "-c", "-o", "-k", "-t"],
  stat: ["-c", "-L"],
  tail: ["-n", "-c", "-q", "-v"],
  tee: ["-a"],
  time: ["-p"],
  timeout: ["-k", "-s", "--preserve-status", "--foreground"],
  touch: ["-a", "-c", "-d", "-m"],
  tr: ["-c", "-C", "-d", "-s"],
  unexpand: ["-t", "-a"],
  uniq: ["-c", "-d", "-u", "-i"],
  wc: ["-l", "-w", "-c", "-m"],
  which: ["-a", "-s"],
  xargs: ["-I", "-d", "-n", "-0", "-t", "-r"],
};

export const BASE_HIT_COUNT = 181;
const UNALIAS_TAIL = "cmd:flag:unalias:-a";

export function registryExpectations(fragments) {
  const records = new Map(BASE_NAMES.map((name) => [
    name, { kind: "Standard", flags: BASE_FLAGS[name] ?? [] },
  ]));
  for (const fragment of fragments) {
    if (!Array.isArray(fragment)) throw new Error("Registry fragment must be an array");
    for (const { name, kind, flags } of fragment) {
      if (typeof name !== "string" || !/^[!-~]+$/.test(name) || name.includes(":")) {
        throw new Error("Invalid command name in registry fragment");
      }
      if (records.has(name)) throw new Error("Duplicate command: " + name);
      if (kind !== "Standard" && kind !== "Network") throw new Error("Unknown command kind: " + kind);
      if (!Array.isArray(flags) || flags.some((flag) => typeof flag !== "string")) {
        throw new Error("Invalid flags for command: " + name);
      }
      records.set(name, { kind, flags });
    }
  }
  const standardNames = [];
  const flagTail = [];
  for (const name of [...records.keys()].sort()) {
    const { kind, flags } = records.get(name);
    if (kind === "Standard") standardNames.push(name);
    for (const flag of flags) flagTail.push("cmd:flag:" + name + ":" + flag);
  }
  flagTail.push(UNALIAS_TAIL);
  if (new Set(flagTail).size !== flagTail.length) throw new Error("Duplicate registry coverage flag");
  return { standardNames, flagTail };
}

const dir = new URL("./", import.meta.url);
const fragments = readdirSync(dir).filter((file) => file.endsWith(".json")).sort();
export const { standardNames, flagTail } = registryExpectations(
  fragments.map((file) => JSON.parse(readFileSync(new URL(file, dir), "utf8"))),
);
