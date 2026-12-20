// Pass-through command wrapper over ctx.exec (browser-safe, zero deps).
import { err } from "./opts.js";

const SAFE_WORD = /^[A-Za-z0-9_@%+=:,./-]+$/;

export function shellQuote(word) {
  return SAFE_WORD.test(word) ? word : `'${word.replaceAll("'", "'\\''")}'`;
}

export function formatArgv(argv) {
  return argv.map(shellQuote).join(" ");
}

function exportedEnvOf(ctx) {
  if (ctx.exportedEnv !== undefined) return ctx.exportedEnv;
  const env = Object.create(null);
  if (ctx.env) {
    for (const [k, v] of ctx.env) env[k] = v;
  }
  return env;
}

export async function runWrapped(name, argv, ctx) {
  if (typeof ctx?.exec !== "function") {
    return err(name, "exec capability unavailable", 126);
  }
  const options = {
    cwd: ctx.cwd,
    env: exportedEnvOf(ctx),
    replaceEnv: true,
    stdin: ctx.stdin,
    stdinKind: "bytes",
  };
  if (ctx.signal) options.signal = ctx.signal;
  const r = await ctx.exec(formatArgv(argv), options);
  const res = { stdout: r.stdout ?? "", stderr: r.stderr ?? "", exitCode: r.exitCode ?? 0 };
  if (r.stdoutKind === "bytes") res.stdoutKind = "bytes";
  return res;
}
